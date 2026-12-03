//! The standard security handler: decrypting files protected with an empty (or given) user
//! password. Most "protected" PDFs open without a password and only restrict printing or
//! copying; their contents are still encrypted on disk.

use crate::obj::{Dict, Obj};
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit, generic_array::GenericArray};
use md5::{Digest as _, Md5};
use sha2::{Sha256, Sha384, Sha512};

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Method {
    Identity,
    Rc4,
    Aes128,
    Aes256,
}

#[derive(Clone, Debug)]
pub struct Crypt {
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    pub encrypt_metadata: bool,
    pub description: String,
}

pub enum Opened {
    Ok(Crypt),
    /// A user password is needed.
    NeedsPassword(String),
    Unsupported(String),
}

fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: Vec<u8> = (0..=255).collect();
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[(s[i as usize].wrapping_add(s[j as usize])) as usize]
        })
        .collect()
}


fn aes_cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8], unpad: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut prev: [u8; 16] = iv.try_into().unwrap_or([0; 16]);
    let blocks = data.as_chunks::<16>().0.iter();
    macro_rules! run {
        ($c:expr) => {
            for b in blocks {
                let mut blk = GenericArray::clone_from_slice(b);
                $c.decrypt_block(&mut blk);
                for k in 0..16 {
                    out.push(blk[k] ^ prev[k]);
                }
                prev.copy_from_slice(b);
            }
        };
    }
    match key.len() {
        16 => run!(aes::Aes128::new(GenericArray::from_slice(key))),
        32 => run!(aes::Aes256::new(GenericArray::from_slice(key))),
        _ => return Vec::new(),
    }
    if unpad
        && let Some(&p) = out.last()
            && (1..=16).contains(&p) && out.len() >= p as usize && out[out.len() - p as usize..].iter().all(|&x| x == p) {
                out.truncate(out.len() - p as usize);
            }
    out
}

fn aes128_cbc_encrypt_nopad(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let c = aes::Aes128::new(GenericArray::from_slice(key));
    let mut prev: [u8; 16] = iv.try_into().unwrap_or([0; 16]);
    let mut out = Vec::with_capacity(data.len());
    for b in data.as_chunks::<16>().0 {
        let mut blk = GenericArray::clone_from_slice(b);
        for k in 0..16 {
            blk[k] ^= prev[k];
        }
        c.encrypt_block(&mut blk);
        prev.copy_from_slice(&blk);
        out.extend_from_slice(&blk);
    }
    out
}

/// ISO 32000-2 algorithm 2.B (revision 6 password hash).
fn hash_r6(pw: &[u8], salt: &[u8], udata: &[u8]) -> Vec<u8> {
    let mut k: Vec<u8> = Sha256::new().chain_update(pw).chain_update(salt).chain_update(udata).finalize().to_vec();
    let mut i = 0u32;
    loop {
        let mut k1 = Vec::with_capacity(64 * (pw.len() + k.len() + udata.len()));
        for _ in 0..64 {
            k1.extend_from_slice(pw);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let e = aes128_cbc_encrypt_nopad(&k[..16], &k[16..32], &k1);
        let m: u32 = e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3;
        k = match m {
            0 => Sha256::digest(&e).to_vec(),
            1 => Sha384::digest(&e).to_vec(),
            _ => Sha512::digest(&e).to_vec(),
        };
        i += 1;
        if i >= 64 && (*e.last().unwrap() as u32) <= i - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

fn method_of(enc: &Dict, filter_key: &str, v: i64) -> Method {
    if v < 4 {
        return Method::Rc4;
    }
    let name = enc.name(filter_key).unwrap_or(b"Identity");
    if name == b"Identity" {
        return Method::Identity;
    }
    let cf = enc.get("CF").and_then(Obj::as_dict).and_then(|cf| cf.get(std::str::from_utf8(name).unwrap_or(""))).and_then(Obj::as_dict);
    match cf.and_then(|c| c.name("CFM")) {
        Some(b"AESV2") => Method::Aes128,
        Some(b"AESV3") => Method::Aes256,
        Some(b"V2") => Method::Rc4,
        Some(b"None") | None => if v >= 5 { Method::Aes256 } else { Method::Identity },
        _ => Method::Rc4,
    }
}

/// Open with the given user password (usually empty).
pub fn open(enc: &Dict, id0: &[u8], password: &[u8]) -> Opened {
    if enc.name("Filter") != Some(b"Standard") {
        return Opened::Unsupported(format!("{} security handler", String::from_utf8_lossy(enc.name("Filter").unwrap_or(b"unknown"))));
    }
    let v = enc.int("V").unwrap_or(0);
    let r = enc.int("R").unwrap_or(2);
    let o = enc.get("O").and_then(Obj::as_str).unwrap_or(&[]).to_vec();
    let u = enc.get("U").and_then(Obj::as_str).unwrap_or(&[]).to_vec();
    let p = enc.int("P").unwrap_or(-1) as i32;
    let encrypt_metadata = !matches!(enc.get("EncryptMetadata"), Some(Obj::Bool(false)));
    let strings = method_of(enc, "StrF", v);
    let streams = method_of(enc, "StmF", v);
    let label = match streams {
        Method::Aes256 => "AES-256".to_string(),
        Method::Aes128 => "AES-128".to_string(),
        Method::Rc4 => format!("RC4 {}-bit", if r == 2 { 40 } else { enc.int("Length").unwrap_or(40) }),
        Method::Identity => "no stream encryption".to_string(),
    };
    if r >= 5 {
        if u.len() < 48 {
            return Opened::Unsupported("malformed AES-256 encryption dictionary".into());
        }
        let pw = &password[..password.len().min(127)];
        let (check, key_salt) = (&u[32..40], &u[40..48]);
        let ok = if r == 5 { Sha256::new().chain_update(pw).chain_update(check).finalize().to_vec() == u[..32] } else { hash_r6(pw, check, &[]) == u[..32] };
        if !ok {
            return Opened::NeedsPassword(label);
        }
        let ik = if r == 5 { Sha256::new().chain_update(pw).chain_update(key_salt).finalize().to_vec() } else { hash_r6(pw, key_salt, &[]) };
        let ue = enc.get("UE").and_then(Obj::as_str).unwrap_or(&[]);
        if ue.len() < 32 {
            return Opened::Unsupported("AES-256 file key missing".into());
        }
        let key = aes_cbc_decrypt(&ik, &[0; 16], &ue[..32], false);
        return Opened::Ok(Crypt { key, strings, streams, encrypt_metadata, description: format!("{label}, revision {r}") });
    }
    // Revisions 2-4: algorithm 2.
    let n = if r == 2 { 5 } else { (enc.int("Length").unwrap_or(40) / 8).clamp(5, 16) as usize };
    let mut padded = password[..password.len().min(32)].to_vec();
    padded.extend_from_slice(&PAD[..32 - padded.len()]);
    let mut h = Md5::new();
    h.update(&padded);
    h.update(&o[..o.len().min(32)]);
    h.update(p.to_le_bytes());
    h.update(id0);
    if r >= 4 && !encrypt_metadata {
        h.update([0xFF; 4]);
    }
    let mut key = h.finalize().to_vec();
    if r >= 3 {
        for _ in 0..50 {
            key = Md5::digest(&key[..n]).to_vec();
        }
    }
    key.truncate(n);
    // Check the user password (algorithms 4 and 5).
    let ok = if r == 2 {
        rc4(&key, &PAD) == u[..u.len().min(32)]
    } else {
        let mut x = rc4(&key, &Md5::new().chain_update(PAD).chain_update(id0).finalize());
        for i in 1..=19u8 {
            let k: Vec<u8> = key.iter().map(|b| b ^ i).collect();
            x = rc4(&k, &x);
        }
        u.len() >= 16 && x[..16] == u[..16]
    };
    if !ok {
        return Opened::NeedsPassword(label);
    }
    Opened::Ok(Crypt { key, strings, streams, encrypt_metadata, description: format!("{label}, revision {r}") })
}

impl Crypt {
    fn object_key(&self, num: u32, generation: u16, aes: bool) -> Vec<u8> {
        let mut h = Md5::new();
        h.update(&self.key);
        h.update(&num.to_le_bytes()[..3]);
        h.update(generation.to_le_bytes());
        if aes {
            h.update(b"sAlT");
        }
        let k = h.finalize();
        k[..(self.key.len() + 5).min(16)].to_vec()
    }

    fn apply(&self, m: Method, num: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        match m {
            Method::Identity => data.to_vec(),
            Method::Rc4 => rc4(&self.object_key(num, generation, false), data),
            Method::Aes128 if data.len() >= 16 => aes_cbc_decrypt(&self.object_key(num, generation, true), &data[..16], &data[16..], true),
            Method::Aes256 if data.len() >= 16 => aes_cbc_decrypt(&self.key, &data[..16], &data[16..], true),
            _ => Vec::new(),
        }
    }

    /// Decrypt every string and the stream data of an indirect object in place.
    pub fn decrypt(&self, num: u32, generation: u16, o: &mut Obj) {
        match o {
            Obj::Str(s) => *s = self.apply(self.strings, num, generation, s),
            Obj::Array(a) => a.iter_mut().for_each(|x| self.decrypt(num, generation, x)),
            Obj::Dict(d) => d.0.iter_mut().for_each(|(_, x)| self.decrypt(num, generation, x)),
            Obj::Stream(s) => {
                s.dict.0.iter_mut().for_each(|(_, x)| self.decrypt(num, generation, x));
                if s.dict.is_type("XRef") {
                    return;
                }
                if !self.encrypt_metadata && s.dict.is_type("Metadata") {
                    return;
                }
                let has_crypt_filter = matches!(s.dict.get("Filter"), Some(Obj::Name(n)) if n == b"Crypt") || s.dict.get("Filter").and_then(Obj::as_array).is_some_and(|a| a.first().and_then(Obj::as_name) == Some(b"Crypt"));
                if has_crypt_filter {
                    return; // a per-stream filter we treat as Identity
                }
                s.raw = self.apply(self.streams, num, generation, &s.raw);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rc4_known_vector() {
        assert_eq!(rc4(b"Key", b"Plaintext"), [0xBB, 0xF3, 0x16, 0xE8, 0xD9, 0x40, 0xAF, 0x0A, 0xD3]);
    }
}
