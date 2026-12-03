//! Stream decoding. Lenient: a truncated or damaged stream yields what could be decoded, because
//! a half-recovered paragraph is still evidence.

use crate::obj::{Dict, Obj, Stream};

#[derive(Debug, Clone, PartialEq)]
pub enum Decoded {
    /// Fully decoded bytes.
    Data(Vec<u8>),
    /// Image data left in its own format (DCT = JPEG, JPX = JPEG 2000, ...), with the filter name.
    Image(Vec<u8>, String),
    /// Decoding failed partway; this is what came out.
    Partial(Vec<u8>, String),
}

impl Decoded {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Decoded::Data(d) | Decoded::Image(d, _) | Decoded::Partial(d, _) => d,
        }
    }
}

fn filters(d: &Dict) -> Vec<(Vec<u8>, Option<Dict>)> {
    let parms = |i: usize| -> Option<Dict> {
        match d.get("DecodeParms").or_else(|| d.get("DP")) {
            Some(Obj::Dict(p)) => Some(p.clone()),
            Some(Obj::Array(a)) => a.get(i).and_then(|o| o.as_dict()).cloned(),
            _ => None,
        }
    };
    match d.get("Filter").or_else(|| d.get("F")) {
        Some(Obj::Name(n)) => vec![(n.clone(), parms(0))],
        Some(Obj::Array(a)) => a.iter().enumerate().filter_map(|(i, o)| o.as_name().map(|n| (n.to_vec(), parms(i)))).collect(),
        _ => Vec::new(),
    }
}

pub fn decode(s: &Stream) -> Decoded {
    let mut data = s.raw.clone();
    for (name, parms) in filters(&s.dict) {
        let r = match name.as_slice() {
            b"FlateDecode" | b"Fl" => inflate(&data),
            b"ASCIIHexDecode" | b"AHx" => Ok(ascii_hex(&data)),
            b"ASCII85Decode" | b"A85" => Ok(ascii85(&data)),
            b"LZWDecode" | b"LZW" => lzw(&data, parms.as_ref()),
            b"RunLengthDecode" | b"RL" => Ok(run_length(&data)),
            b"DCTDecode" | b"DCT" | b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode" | b"CCF" => {
                return Decoded::Image(data, String::from_utf8_lossy(&name).into_owned());
            }
            b"Crypt" => continue,
            other => return Decoded::Partial(data, format!("unknown filter {}", String::from_utf8_lossy(other))),
        };
        data = match r {
            Ok(d) => d,
            Err((d, why)) => return Decoded::Partial(d, why),
        };
        if let Some(p) = &parms
            && matches!(name.as_slice(), b"FlateDecode" | b"Fl" | b"LZWDecode" | b"LZW") {
                data = predictor(data, p);
            }
    }
    Decoded::Data(data)
}

type R = Result<Vec<u8>, (Vec<u8>, String)>;

fn inflate(data: &[u8]) -> R {
    let (out, err) = inflate_with(data, true);
    match err {
        None => Ok(out),
        Some(e) => {
            // Some writers emit raw deflate without the zlib header.
            let (raw, err2) = inflate_with(data, false);
            if err2.is_none() && !raw.is_empty() {
                return Ok(raw);
            }
            let best = if raw.len() > out.len() { raw } else { out };
            if best.is_empty() { Err((best, format!("damaged deflate data ({e})"))) } else { Err((best, "deflate data is cut short or damaged partway".into())) }
        }
    }
}

/// Decompress as far as the data allows, keeping everything produced before any error.
fn inflate_with(data: &[u8], zlib: bool) -> (Vec<u8>, Option<String>) {
    let mut z = flate2::Decompress::new(zlib);
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 4 + 64);
    loop {
        if out.capacity() - out.len() < 4096 {
            out.reserve(out.len().max(4096));
        }
        let before_in = z.total_in();
        let before_out = z.total_out();
        let input = &data[(z.total_in() as usize).min(data.len())..];
        match z.decompress_vec(input, &mut out, flate2::FlushDecompress::None) {
            Ok(flate2::Status::StreamEnd) => return (out, None),
            Ok(_) => {
                if z.total_in() == before_in && z.total_out() == before_out {
                    return (out, if z.total_in() as usize >= data.len() { Some("data ends early".into()) } else { Some("decoder stalled".into()) });
                }
            }
            Err(e) => return (out, Some(e.to_string())),
        }
    }
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut nib = Vec::new();
    for &c in data {
        if c == b'>' {
            break;
        }
        if let Some(v) = (c as char).to_digit(16) {
            nib.push(v as u8);
        }
    }
    if nib.len() % 2 == 1 {
        nib.push(0);
    }
    nib.chunks(2).map(|p| p[0] << 4 | p[1]).collect()
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut n = 0;
    let body = data.strip_prefix(b"<~").unwrap_or(data);
    for &c in body {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                group[n] = (c - b'!') as u32;
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64) as u32;
                    out.extend_from_slice(&v.to_be_bytes());
                    n = 0;
                }
            }
            _ => {}
        }
    }
    if n > 1 {
        for g in group.iter_mut().skip(n) {
            *g = 84;
        }
        let v = group.iter().fold(0u64, |a, &d| a * 85 + d as u64) as u32;
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn lzw(data: &[u8], parms: Option<&Dict>) -> R {
    let early = parms.and_then(|p| p.int("EarlyChange")).unwrap_or(1) != 0;
    let mut dec = if early { weezl::decode::Decoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8) } else { weezl::decode::Decoder::new(weezl::BitOrder::Msb, 8) };
    let mut out = Vec::new();
    let r = dec.into_stream(&mut out).decode_all(data);
    match r.status {
        Ok(_) => Ok(out),
        Err(e) => Err((out, format!("damaged LZW data ({e})"))),
    }
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let n = data[i] as usize;
        i += 1;
        if n == 128 {
            break;
        } else if n < 128 {
            let end = (i + n + 1).min(data.len());
            out.extend_from_slice(&data[i..end]);
            i = end;
        } else if i < data.len() {
            out.extend(std::iter::repeat_n(data[i], 257 - n));
            i += 1;
        }
    }
    out
}

fn predictor(data: Vec<u8>, p: &Dict) -> Vec<u8> {
    let pred = p.int("Predictor").unwrap_or(1);
    if pred < 2 {
        return data;
    }
    let colors = p.int("Colors").unwrap_or(1).max(1) as usize;
    let bpc = p.int("BitsPerComponent").unwrap_or(8).max(1) as usize;
    let cols = p.int("Columns").unwrap_or(1).max(1) as usize;
    let bpp = (colors * bpc).div_ceil(8);
    let row = (colors * bpc * cols).div_ceil(8);
    if pred == 2 {
        // TIFF predictor, 8-bit only.
        let mut out = data;
        if bpc == 8 {
            for r in out.chunks_mut(row) {
                for i in bpp..r.len() {
                    r[i] = r[i].wrapping_add(r[i - bpp]);
                }
            }
        }
        return out;
    }
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        if chunk.is_empty() {
            break;
        }
        let ft = chunk[0];
        let mut cur: Vec<u8> = chunk[1..].to_vec();
        cur.resize(row, 0);
        for i in 0..row {
            let a = if i >= bpp { cur[i - bpp] } else { 0 };
            let b = prev[i];
            let c = if i >= bpp { prev[i - bpp] } else { 0 };
            cur[i] = match ft {
                1 => cur[i].wrapping_add(a),
                2 => cur[i].wrapping_add(b),
                3 => cur[i].wrapping_add(((a as u16 + b as u16) / 2) as u8),
                4 => {
                    let pa = (b as i16 - c as i16).abs();
                    let pb = (a as i16 - c as i16).abs();
                    let pc = (a as i16 + b as i16 - 2 * c as i16).abs();
                    let pr = if pa <= pb && pa <= pc { a } else if pb <= pc { b } else { c };
                    cur[i].wrapping_add(pr)
                }
                _ => cur[i],
            };
        }
        out.extend_from_slice(&cur);
        prev = cur;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn stream(dict: &str, raw: Vec<u8>) -> Stream {
        let Obj::Dict(dict) = crate::obj::Lexer::new(dict.as_bytes(), 0).object().unwrap() else { panic!() };
        Stream { dict, raw, at: 0 }
    }

    #[test]
    fn flate_then_hex_chain() {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b"secret text").unwrap();
        let comp = z.finish().unwrap();
        let hex: String = comp.iter().map(|b| format!("{b:02x}")).collect::<String>() + ">";
        let s = stream("<< /Filter [/ASCIIHexDecode /FlateDecode] >>", hex.into_bytes());
        assert_eq!(decode(&s), Decoded::Data(b"secret text".to_vec()));
    }

    #[test]
    fn truncated_flate_keeps_what_it_can() {
        let mut seed = 7u64;
        let text: Vec<u8> = (0..20000)
            .map(|_| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                b"abcdefghij klmnopqrstuvwxyz,."[(seed >> 59) as usize % 29]
            })
            .collect();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&text).unwrap();
        let comp = z.finish().unwrap();
        let s = stream("<< /Filter /FlateDecode >>", comp[..comp.len() / 2].to_vec());
        match decode(&s) {
            Decoded::Partial(d, why) => assert!(d.len() > 100 && text.starts_with(&d), "{} {why}", d.len()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ascii85_round() {
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo80~>"), b"Hello World!");
    }

    #[test]
    fn png_up_predictor() {
        // Two rows of 3 bytes, filter 2 (Up) on the second.
        let raw = vec![0, 1, 2, 3, 2, 1, 1, 1];
        let Obj::Dict(p) = crate::obj::Lexer::new(b"<< /Predictor 12 /Columns 3 >>", 0).object().unwrap() else { panic!() };
        assert_eq!(predictor(raw, &p), vec![1, 2, 3, 2, 3, 4]);
    }
}
