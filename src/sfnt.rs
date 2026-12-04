//! Just enough of TrueType to tell which glyphs an embedded font subset really carries.
//!
//! A subset font keeps only the glyphs the document used when it was written. The outlines of
//! the rest are empty (or gone). If text is later removed but the font is not re-subset, its
//! letters are still in there.

use std::collections::HashMap;

pub struct TrueType {
    /// For each glyph id: does it have an outline?
    pub drawn: Vec<bool>,
    /// (platform, encoding) → code → glyph id.
    pub cmaps: Vec<((u16, u16), HashMap<u32, u16>)>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(o)?, *d.get(o + 1)?, *d.get(o + 2)?, *d.get(o + 3)?]))
}

fn table<'a>(d: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let n = u16_at(d, 4)? as usize;
    for i in 0..n.min(64) {
        let rec = 12 + i * 16;
        if d.get(rec..rec + 4)? == tag {
            let off = u32_at(d, rec + 8)? as usize;
            let len = u32_at(d, rec + 12)? as usize;
            return d.get(off..off.checked_add(len)?.min(d.len()));
        }
    }
    None
}

pub fn parse(d: &[u8]) -> Option<TrueType> {
    let ver = u32_at(d, 0)?;
    if ver != 0x0001_0000 && ver != 0x7472_7565 {
        return None;
    }
    let head = table(d, b"head")?;
    let long = u16_at(head, 50)? == 1;
    let n = u16_at(table(d, b"maxp")?, 4)? as usize;
    let loca = table(d, b"loca")?;
    table(d, b"glyf")?;
    let at = |i: usize| -> Option<u32> { if long { u32_at(loca, i * 4) } else { u16_at(loca, i * 2).map(|v| v as u32 * 2) } };
    let mut drawn = Vec::with_capacity(n);
    for g in 0..n {
        drawn.push(match (at(g), at(g + 1)) {
            (Some(a), Some(b)) => b > a,
            _ => false,
        });
    }
    let mut cmaps = Vec::new();
    if let Some(cm) = table(d, b"cmap") {
        let count = u16_at(cm, 2).unwrap_or(0) as usize;
        for i in 0..count.min(16) {
            let (Some(pid), Some(eid), Some(off)) = (u16_at(cm, 4 + i * 8), u16_at(cm, 6 + i * 8), u32_at(cm, 8 + i * 8)) else { break };
            if let Some(m) = subtable(cm, off as usize) {
                cmaps.push(((pid, eid), m));
            }
        }
    }
    Some(TrueType { drawn, cmaps })
}

fn subtable(cm: &[u8], o: usize) -> Option<HashMap<u32, u16>> {
    let mut m = HashMap::new();
    match u16_at(cm, o)? {
        0 => {
            for c in 0..256usize {
                m.insert(c as u32, *cm.get(o + 6 + c)? as u16);
            }
        }
        4 => {
            let segs = u16_at(cm, o + 6)? as usize / 2;
            let ends = o + 14;
            let starts = ends + segs * 2 + 2;
            let deltas = starts + segs * 2;
            let ranges = deltas + segs * 2;
            for s in 0..segs {
                let (end, start, delta, ro) = (u16_at(cm, ends + s * 2)?, u16_at(cm, starts + s * 2)?, u16_at(cm, deltas + s * 2)?, u16_at(cm, ranges + s * 2)?);
                if end == 0xFFFF && start == 0xFFFF {
                    continue;
                }
                for c in start..=end.min(start.saturating_add(4096)) {
                    let g = if ro == 0 {
                        c.wrapping_add(delta)
                    } else {
                        let at = ranges + s * 2 + ro as usize + (c - start) as usize * 2;
                        match u16_at(cm, at) {
                            Some(0) | None => 0,
                            Some(g) => g.wrapping_add(delta),
                        }
                    };
                    if g != 0 {
                        m.insert(c as u32, g);
                    }
                }
            }
        }
        6 => {
            let first = u16_at(cm, o + 6)? as u32;
            let count = u16_at(cm, o + 8)? as usize;
            for i in 0..count {
                m.insert(first + i as u32, u16_at(cm, o + 10 + i * 2)?);
            }
        }
        12 => {
            let groups = u32_at(cm, o + 12)? as usize;
            for i in 0..groups.min(4096) {
                let g = o + 16 + i * 12;
                let (a, b, gid) = (u32_at(cm, g)?, u32_at(cm, g + 4)?, u32_at(cm, g + 8)?);
                for c in a..=b.min(a + 4096) {
                    m.insert(c, (gid + c - a) as u16);
                }
            }
        }
        _ => return None,
    }
    Some(m)
}
