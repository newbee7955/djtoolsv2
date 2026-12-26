//! RFC 6184 FU-A and RFC 7798 FU. Our sender emits only single NALs and
//! ordered fragments, never aggregation packets or interleaved access units.
use super::*;
const MTU: usize = 1160;
pub fn packetize(codec: Codec, data: &[u8]) -> Result<Vec<Vec<u8>>> {
    ensure!(!data.is_empty() && data.len() <= MAX_FRAME);
    let mut out = Vec::new();
    for n in nals(data) {
        ensure!(n.len() >= 2 && out.len() < 4096);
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

pub struct Assembler {
    codec: Codec,
    next: Option<u16>,
    timestamp: Option<u32>,
    fragment: Option<u8>,
    data: Vec<u8>,
    parts: u32,
}
impl Assembler {
    pub fn new(codec: Codec) -> Self {
        Self {
            codec,
            next: None,
            timestamp: None,
            fragment: None,
            data: Vec::new(),
            parts: 0,
        }
    }
    pub fn push(&mut self, seq: u16, ts: u32, marker: bool, p: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut interrupted = false;
        if let Some(last) = self.timestamp {
            // Remember both finished and damaged timestamps. A late packet
            // cannot reopen either, even across the 90 kHz clock wrap.
            let delta = ts.wrapping_sub(last) as i32;
            if delta < 0 || (delta == 0 && self.parts == 0) {
                return Ok(None);
            }
            if delta > 0 && self.parts != 0 {
                // The previous marker was lost. Keep the new frame's first
                // packet while reporting that the decoder needs a keyframe.
                self.discard();
                interrupted = true;
            }
        }
        self.timestamp = Some(ts);
        let result = self.append(seq, marker, p);
        if result.is_err() {
            self.discard();
        } else if interrupted {
            bail!("missing RTP marker");
        }
        result
    }
    fn discard(&mut self) {
        self.next = None;
        self.fragment = None;
        self.parts = 0;
        self.data.clear();
    }
    fn append(&mut self, seq: u16, marker: bool, p: &[u8]) -> Result<Option<Vec<u8>>> {
        self.parts += 1;
        ensure!(
            self.parts <= 4096
                && (2..=MTU).contains(&p.len())
                && self.data.len() + p.len() + 4 <= MAX_FRAME
        );
        ensure!(self.next.is_none_or(|n| n == seq), "RTP discontinuity");
        self.next = Some(seq.wrapping_add(1));
        let (kind, fu, head) = match self.codec {
            Codec::Avc => (p[0] & 31, 28, 1),
            Codec::Hevc => ((p[0] >> 1) & 63, 49, 2),
        };
        if kind == fu {
            ensure!(p.len() > head + 1);
            let f = p[head];
            let t = f & if head == 1 { 31 } else { 63 };
            let (start, end) = (f & 128 != 0, f & 64 != 0);
            ensure!(
                !(start && end)
                    && t < fu
                    && (start && self.fragment.is_none() || !start && self.fragment == Some(t))
            );
            if start {
                self.data.extend([0, 0, 0, 1]);
                if head == 1 {
                    self.data.push((p[0] & 0xe0) | t)
                } else {
                    self.data.extend([(p[0] & 0x81) | (t << 1), p[1]])
                }
            }
            self.data.extend(&p[head + 1..]);
            self.fragment = (!end).then_some(t);
        } else {
            ensure!(self.fragment.is_none() && kind < if head == 1 { 24 } else { 48 });
            self.data.extend([0, 0, 0, 1]);
            self.data.extend(p)
        }
        if marker {
            ensure!(self.fragment.is_none());
            self.parts = 0;
            return Ok(Some(std::mem::take(&mut self.data)));
        }
        Ok(None)
    }
}
