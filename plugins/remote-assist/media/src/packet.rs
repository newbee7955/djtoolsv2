//! RFC 6184 FU-A and RFC 7798 FU. Our sender emits only single NALs and
//! ordered fragments, never aggregation packets or interleaved access units.
//! Keeps a bounded reorder window so NACK retransmissions can complete a frame.
use super::*;
use std::collections::{BTreeMap, VecDeque};

const MTU: usize = 1160;
const MAX_PENDING_FRAMES: usize = 3;
const MAX_SEQ_DELTA: i32 = 16_384;

pub fn packetize(codec: Codec, data: &[u8]) -> Result<Vec<Vec<u8>>> {
    ensure!(!data.is_empty() && data.len() <= MAX_FRAME);
    let mut out = Vec::new();
    for n in nals(data) {
        if n.len() < 2 {
            continue;
        }
        ensure!(out.len() < 4096);
        if n.len() <= MTU {
            out.push(n.to_vec());
            continue;
        }
        let (prefix, kind, body) = match codec {
            Codec::Avc => (vec![(n[0] & 0xe0) | 28], n[0] & 31, &n[1..]),
            Codec::Hevc => (
                vec![(n[0] & 0x81) | (49 << 1), n[1]],
                (n[0] >> 1) & 63,
                &n[2..],
            ),
        };
        let parts = body.chunks(MTU - prefix.len() - 1);
        let count = parts.len();
        for (i, part) in parts.enumerate() {
            ensure!(out.len() < 4096);
            let mut p = Vec::with_capacity(MTU);
            p.extend_from_slice(&prefix);
            p.push(
                kind | if i == 0 {
                    128
                } else if i + 1 == count {
                    64
                } else {
                    0
                },
            );
            p.extend_from_slice(part);
            out.push(p)
        }
    }
    ensure!(!out.is_empty());
    Ok(out)
}

struct PendingFrame {
    ts: u32,
    anchor: u16,
    packets: BTreeMap<i16, (bool, Vec<u8>)>,
    bytes: usize,
    arrived: Instant,
    end: Option<i16>,
}

impl PendingFrame {
    fn new(ts: u32, seq: u16, marker: bool, payload: &[u8]) -> Self {
        let mut packets = BTreeMap::new();
        packets.insert(0, (marker, payload.to_vec()));
        Self {
            ts,
            anchor: seq,
            packets,
            bytes: payload.len() + 4,
            arrived: Instant::now(),
            end: marker.then_some(0),
        }
    }

    fn insert(&mut self, seq: u16, marker: bool, payload: &[u8]) -> Result<()> {
        let delta = seq.wrapping_sub(self.anchor) as i16;
        ensure!(
            (-MAX_SEQ_DELTA..=MAX_SEQ_DELTA).contains(&(delta as i32)),
            "RTP sequence out of window"
        );
        if self.packets.contains_key(&delta) {
            return Ok(());
        }
        ensure!(
            self.packets.len() < 4096 && self.bytes + payload.len() + 4 <= MAX_FRAME,
            "RTP frame overflow"
        );
        if marker {
            ensure!(self.end.is_none(), "duplicate RTP marker");
            self.end = Some(delta);
        }
        self.bytes += payload.len() + 4;
        self.packets.insert(delta, (marker, payload.to_vec()));
        Ok(())
    }

    fn is_complete(&self, codec: Codec, prev_seq: Option<u16>) -> bool {
        let Some(end_off) = self.end else {
            return false;
        };
        let Some(&min_off) = self.packets.keys().next() else {
            return false;
        };
        if let Some(prev) = prev_seq {
            let start_off = prev.wrapping_add(1).wrapping_sub(self.anchor) as i16;
            if min_off != start_off || end_off < start_off {
                return false;
            }
            return self.packets.len() as i32 == (end_off as i32 - start_off as i32 + 1);
        }
        if end_off < min_off {
            return false;
        }
        if self.packets.len() as i32 != (end_off as i32 - min_off as i32 + 1) {
            return false;
        }
        if let Some((_, first)) = self.packets.get(&min_off) {
            let (kind, fu, head) = match codec {
                Codec::Avc => (first[0] & 31, 28, 1),
                Codec::Hevc => ((first[0] >> 1) & 63, 49, 2),
            };
            if kind == fu {
                return first.len() > head + 1 && first[head] & 128 != 0;
            }
        }
        true
    }

    fn assemble(self, codec: Codec) -> Result<(u16, Vec<u8>)> {
        let end_off = self.end.context("missing RTP marker")?;
        let mut data = Vec::with_capacity(self.bytes);
        let mut fragment: Option<u8> = None;
        let (kind_fu, head) = match codec {
            Codec::Avc => (28, 1),
            Codec::Hevc => (49, 2),
        };
        for (offset, (marker, p)) in self.packets {
            let kind = match codec {
                Codec::Avc => p[0] & 31,
                Codec::Hevc => (p[0] >> 1) & 63,
            };
            if kind == kind_fu {
                ensure!(p.len() > head + 1);
                let f = p[head];
                let t = f & if head == 1 { 31 } else { 63 };
                let (start, end) = (f & 128 != 0, f & 64 != 0);
                ensure!(
                    !(start && end)
                        && t < kind_fu
                        && (start && fragment.is_none() || !start && fragment == Some(t))
                );
                if start {
                    data.extend([0, 0, 0, 1]);
                    if head == 1 {
                        data.push((p[0] & 0xe0) | t)
                    } else {
                        data.extend([(p[0] & 0x81) | (t << 1), p[1]])
                    }
                }
                data.extend(&p[head + 1..]);
                fragment = (!end).then_some(t);
            } else {
                ensure!(fragment.is_none() && kind < if head == 1 { 24 } else { 48 });
                data.extend([0, 0, 0, 1]);
                data.extend(&p);
            }
            if marker {
                ensure!(offset == end_off && fragment.is_none());
                return Ok((self.anchor.wrapping_add(end_off as u16), data));
            }
        }
        bail!("incomplete RTP access unit")
    }
}

pub struct Assembler {
    codec: Codec,
    last_completed_ts: Option<u32>,
    last_completed_seq: Option<u16>,
    pending: VecDeque<PendingFrame>,
}

impl Assembler {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            last_completed_ts: None,
            last_completed_seq: None,
            pending: VecDeque::new(),
        }
    }

    pub fn push(&mut self, seq: u16, ts: u32, marker: bool, p: &[u8]) -> Result<Option<Vec<u8>>> {
        ensure!((2..=MTU).contains(&p.len()), "invalid RTP payload size");
        if let Some(last) = self.last_completed_ts {
            let delta = ts.wrapping_sub(last) as i32;
            if delta <= 0 {
                return Ok(None);
            }
        }
        let mut lost = false;
        if let Some(idx) = self.pending.iter().position(|f| f.ts == ts) {
            if let Err(e) = self.pending[idx].insert(seq, marker, p) {
                let dropped = self.pending.remove(idx).unwrap();
                self.last_completed_ts = Some(dropped.ts);
                self.last_completed_seq = None;
                return Err(e);
            }
        } else {
            let insert_at = self
                .pending
                .iter()
                .position(|f| (ts.wrapping_sub(f.ts) as i32) < 0)
                .unwrap_or(self.pending.len());
            self.pending
                .insert(insert_at, PendingFrame::new(ts, seq, marker, p));
            while self.pending.len() > MAX_PENDING_FRAMES {
                if let Some(dropped) = self.pending.pop_front() {
                    self.last_completed_ts = Some(dropped.ts);
                    self.last_completed_seq = None;
                    lost = true;
                }
            }
        }
        match self.drain_ready() {
            Ok(Some(frame)) => Ok(Some(frame)),
            Ok(None) if lost => bail!("RTP packet loss"),
            other => other,
        }
    }

    pub fn drain_ready(&mut self) -> Result<Option<Vec<u8>>> {
        let Some(front) = self.pending.front() else {
            return Ok(None);
        };
        if !front.is_complete(self.codec, self.last_completed_seq) {
            return Ok(None);
        }
        let frame = self.pending.pop_front().unwrap();
        let ts = frame.ts;
        let result = frame.assemble(self.codec);
        self.last_completed_ts = Some(ts);
        match result {
            Ok((end_seq, bytes)) => {
                self.last_completed_seq = Some(end_seq);
                Ok(Some(bytes))
            }
            Err(e) => {
                self.last_completed_seq = None;
                Err(e)
            }
        }
    }

    pub fn expire(&mut self, max_wait: Duration) -> bool {
        let mut expired = false;
        while let Some(front) = self.pending.front() {
            let too_old = front.arrived.elapsed() >= max_wait;
            let too_far_behind = self.pending.len() >= 2
                && !front.is_complete(self.codec, self.last_completed_seq)
                && self.pending.back().is_some_and(|b| b.end.is_some())
                && self.pending.len() >= MAX_PENDING_FRAMES;
            if too_old || too_far_behind {
                let dropped = self.pending.pop_front().unwrap();
                self.last_completed_ts = Some(dropped.ts);
                self.last_completed_seq = None;
                expired = true;
            } else {
                break;
            }
        }
        expired
    }
}
