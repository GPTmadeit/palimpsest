//! Minimal PNG writer for raw image data pulled out of a PDF.

use std::io::Write;

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
}

/// 8-bit gray (1), RGB (3) or CMYK (4, converted to RGB) samples to PNG.
pub fn encode(raw: &[u8], w: usize, h: usize, comps: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || raw.len() < w * h * comps {
        return None;
    }
    let (out_comps, color_type) = match comps {
        1 => (1, 0u8),
        3 | 4 => (3, 2u8),
        _ => return None,
    };
    let mut rows = Vec::with_capacity(h * (w * out_comps + 1));
    for y in 0..h {
        rows.push(0);
        let row = &raw[y * w * comps..(y + 1) * w * comps];
        if comps == 4 {
            for p in row.chunks(4) {
                let k = 255 - p[3] as u32;
                rows.extend([(255 - p[0] as u32) * k / 255, (255 - p[1] as u32) * k / 255, (255 - p[2] as u32) * k / 255].map(|v| v as u8));
            }
        } else {
            rows.extend_from_slice(row);
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&rows).ok()?;
    let idat = z.finish().ok()?;
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn crc_matches_reference() {
        assert_eq!(super::crc32(b"IEND"), 0xAE42_6082);
    }
}
