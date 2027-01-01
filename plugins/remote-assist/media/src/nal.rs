//! Annex B, restricted to the progressive 8-bit 4:2:0 formats negotiated here.
use super::*;
pub fn nals(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut remaining = data;
    let mut first = true;
    std::iter::from_fn(move || loop {
        if remaining.is_empty() {
            return None;
        }
        let found = remaining.windows(3).position(|p| p == [0, 0, 1]);
        let n = found.unwrap_or(remaining.len());
        let unit = &remaining[..n];
        remaining = if found.is_some() {
            &remaining[n + 3..]
        } else {
            &[]
        };
        if !std::mem::take(&mut first) && !unit.is_empty() {
            let unit = unit.strip_suffix(&[0]).unwrap_or(unit);
            if !unit.is_empty() {
                return Some(unit);
            }
        }
    })
}

pub fn keyframe(codec: Codec, data: &[u8]) -> bool {
    nals(data).any(|n| match codec {
        Codec::Avc => n[0] & 31 == 5,
        Codec::Hevc => matches!((n[0] >> 1) & 63, 16..=21),
    })
}

struct Bits {
    rbsp: Vec<u8>,
    pos: usize,
}
struct Sps {
    id: u32,
    vps: Option<u32>,
    size: (u32, u32),
}
impl Bits {
    fn new(n: &[u8]) -> Result<Self> {
        ensure!(!n.is_empty() && n.len() <= 4096);
        let mut rbsp = Vec::with_capacity(n.len());
        let mut zeros = 0;
        for &v in n {
            if zeros == 2 && v == 3 {
                zeros = 0;
                continue;
            }
            zeros = if v == 0 { zeros + 1 } else { 0 };
            rbsp.push(v);
        }
        Ok(Self { rbsp, pos: 0 })
    }
    fn take(&mut self, bits: usize) -> Result<u32> {
        ensure!(
            bits <= 32 && self.pos + bits <= self.rbsp.len() * 8,
            "truncated parameter set"
        );
        let mut n = 0;
        for i in self.pos..self.pos + bits {
            n = n * 2 + u32::from((self.rbsp[i / 8] >> (7 - i % 8)) & 1);
        }
        self.pos += bits;
        Ok(n)
    }
    fn ue(&mut self) -> Result<u32> {
        let mut n = 0;
        while self.take(1)? == 0 {
            n += 1;
            ensure!(n <= 24);
        }
        Ok((1 << n) - 1 + self.take(n)?)
    }
    fn se(&mut self) -> Result<i32> {
        let k = self.ue()?;
        ensure!(k <= i32::MAX as u32);
        Ok(if k & 1 == 1 {
            ((k + 1) / 2) as i32
        } else {
            -((k / 2) as i32)
        })
    }
    fn skip_scaling_list(&mut self, size: usize) -> Result<()> {
        let mut last = 8i32;
        let mut next = 8i32;
        for _ in 0..size {
            if next != 0 {
                let delta = self.se()?;
                ensure!((-128..=127).contains(&delta), "invalid scaling delta");
                next = (last + delta + 256) % 256;
            }
            last = if next == 0 { last } else { next };
        }
        Ok(())
    }
    fn crop(&mut self, w: u32, h: u32) -> Result<(u32, u32)> {
        ensure!(w <= 3840 && h <= 3840);
        let (mut x, mut y) = (0, 0);
        if self.take(1)? != 0 {
            x = 2 * (self.ue()? + self.ue()?);
            y = 2 * (self.ue()? + self.ue()?);
        }
        ensure!(
            x < w && y < h && x < 128 && y < 128 && valid_size(w - x, h - y),
            "unsupported video dimensions"
        );
        Ok((w - x, h - y))
    }
    fn avc(&mut self) -> Result<Sps> {
        let profile = self.take(8)?;
        self.take(16)?;
        let id = self.ue()?;
        ensure!(id <= 31);
        match profile {
            66 | 77 | 88 => {}
            100 => {
                ensure!(self.ue()? == 1 && self.ue()? == 0 && self.ue()? == 0);
                self.take(1)?;
                if self.take(1)? != 0 {
                    for i in 0..8 {
                        if self.take(1)? != 0 {
                            self.skip_scaling_list(if i < 6 { 16 } else { 64 })?;
                        }
                    }
                }
            }
            _ => bail!("unsupported H.264 profile"),
        }
        self.ue()?;
        match self.ue()? {
            0 => {
                self.ue()?;
            }
            1 => {
                self.take(1)?;
                self.ue()?;
                self.ue()?;
                let count = self.ue()?;
                ensure!(count <= 255);
                for _ in 0..count {
                    self.ue()?;
                }
            }
            2 => {}
            _ => bail!("invalid picture order"),
        }
        ensure!(self.ue()? <= 16);
        self.take(1)?;
        let (w, h) = ((1 + self.ue()?) * 16, (1 + self.ue()?) * 16);
        ensure!(self.take(1)? == 1, "interlaced video");
        self.take(1)?;
        Ok(Sps {
            id,
            vps: None,
            size: self.crop(w, h)?,
        })
    }
    fn hevc(&mut self) -> Result<Sps> {
        let vps = self.take(4)?;
        ensure!(self.take(3)? == 0, "layered HEVC");
        self.take(1)?;
        for _ in 0..3 {
            self.take(32)?;
        }
        let id = self.ue()?;
        ensure!(id <= 15);
        ensure!(self.ue()? == 1);
        let (w, h) = (self.ue()?, self.ue()?);
        let size = self.crop(w, h)?;
        ensure!(self.ue()? == 0 && self.ue()? == 0, "10-bit video");
        Ok(Sps {
            id,
            vps: Some(vps),
            size,
        })
    }
}
pub fn has_picture(codec: Codec, data: &[u8]) -> bool {
    nals(data).any(|n| match codec {
        Codec::Avc => matches!(n[0] & 31, 1..=5),
        Codec::Hevc => matches!((n[0] >> 1) & 63, 0..=31),
    })
}

pub fn parameter_sets(codec: Codec, data: &[u8]) -> Option<Vec<u8>> {
    if !matches!(inspect(codec, data), Ok(Some(_))) {
        return None;
    }
    let (mut vps, mut sps, mut pps) = (None, None, None);
    for n in nals(data) {
        if n[0] & 128 != 0 || n.len() < 2 {
            continue;
        }
        let kind = match codec {
            Codec::Avc => n[0] & 31,
            Codec::Hevc => (n[0] >> 1) & 63,
        };
        match (codec, kind) {
            (Codec::Hevc, 32) => vps = Some(n),
            (Codec::Avc, 7) | (Codec::Hevc, 33) => sps = Some(n),
            (Codec::Avc, 8) | (Codec::Hevc, 34) => pps = Some(n),
            _ => {}
        }
    }
    let mut out = Vec::new();
    match codec {
        Codec::Avc => {
            for unit in [sps?, pps?] {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(unit);
            }
        }
        Codec::Hevc => {
            for unit in [vps?, sps?, pps?] {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(unit);
            }
        }
    }
    Some(out)
}

pub fn attach_headers(codec: Codec, headers: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(headers.len() + data.len());
    out.extend_from_slice(headers);
    for n in nals(data) {
        let is_param = match codec {
            Codec::Avc => matches!(n[0] & 31, 7 | 8),
            Codec::Hevc => matches!((n[0] >> 1) & 63, 32..=34),
        };
        if !is_param {
            out.extend_from_slice(&[0, 0, 0, 1]);
            out.extend_from_slice(n);
        }
    }
    out
}

pub fn inspect(codec: Codec, data: &[u8]) -> Result<Option<(u32, u32)>> {
    parameters(codec, data, false)
}

/// The first frame after loss must initialize a fresh decoder without
/// relying on any parameter set from a missing or previous picture.
pub fn recovery_frame(codec: Codec, data: &[u8]) -> bool {
    matches!(parameters(codec, data, true), Ok(Some(_)))
}

fn parameters(codec: Codec, data: &[u8], recover: bool) -> Result<Option<(u32, u32)>> {
    ensure!(data.len() <= MAX_FRAME);
    let mut size = None;
    let (mut vps, mut sps, mut pps) = (None, None, None);
    let mut key = false;
    for n in nals(data) {
        ensure!(n[0] & 128 == 0);
        let kind = match codec {
            Codec::Avc => n[0] & 31,
            Codec::Hevc => (n[0] >> 1) & 63,
        };
        let needed = matches!(
            (codec, kind),
            (Codec::Avc, 7 | 8 | 5) | (Codec::Hevc, 32 | 33 | 34 | 16..=21)
        );
        if !needed {
            continue;
        }
        ensure!(n.len() >= 2);
        let payload = match codec {
            Codec::Avc => &n[1..],
            Codec::Hevc => &n[2..],
        };
        let parsed = match (codec, kind) {
            (Codec::Avc, 7) => Bits::new(payload)?.avc()?,
            (Codec::Hevc, 33) => Bits::new(payload)?.hevc()?,
            (Codec::Hevc, 32) if recover => {
                let mut bits = Bits::new(payload)?;
                vps = Some(bits.take(4)?);
                bits.take(12)?;
                ensure!(bits.take(16)? == 0xffff);
                continue;
            }
            (Codec::Avc, 8) | (Codec::Hevc, 34) if recover => {
                // Even the shortest PPS needs more than two payload bytes
                // for its mandatory fields and RBSP stop bit.
                ensure!(payload.len() >= 3);
                let mut bits = Bits::new(payload)?;
                let id = bits.ue()?;
                ensure!(id <= if codec == Codec::Avc { 255 } else { 63 });
                ensure!(Some(bits.ue()?) == sps);
                bits.take(2)?;
                pps = Some(id);
                continue;
            }
            (Codec::Avc, 5) | (Codec::Hevc, 16..=21) if recover => {
                // Only the slice header is needed, not the encoded picture.
                let mut bits = Bits::new(&payload[..payload.len().min(64)])?;
                if codec == Codec::Avc {
                    let first_mb = bits.ue()?;
                    ensure!(key || first_mb == 0);
                    bits.ue()?;
                } else {
                    let first_slice = bits.take(1)?;
                    ensure!(key || first_slice == 1);
                    bits.take(1)?;
                }
                ensure!(Some(bits.ue()?) == pps);
                key = true;
                continue;
            }
            _ => continue,
        };
        ensure!(
            size.is_none() || size == Some(parsed.size),
            "multiple sizes"
        );
        if recover {
            ensure!(parsed.vps == vps);
            sps = Some(parsed.id);
            pps = None;
        }
        size = Some(parsed.size);
    }
    ensure!(!recover || key);
    Ok(size)
}
