//! The physical file: every object that is in it, and every revision it has been through.
//!
//! An incremental save appends changed objects plus a new cross-reference section and `%%EOF`.
//! Cutting the file after any earlier `%%EOF` gives back the document exactly as it was before
//! that save. Each cut point is a revision here, after checking that the prefix is a complete
//! file on its own (a linearized file's first-page section is not).

use crate::filters::{self, Decoded};
use crate::obj::{self, Dict, Indirect, Lexer, Obj, Tok};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    Free(u16),
    /// Byte offset and generation.
    At(usize, u16),
    /// Inside object stream `.0` at index `.1`.
    In(u32, u32),
}

#[derive(Clone, Debug)]
pub struct Rev {
    /// The file up to here is this revision.
    pub end: usize,
    #[allow(dead_code)]
    pub xref_at: usize,
    pub xref_stream: bool,
    /// Every object number as of this revision.
    pub map: BTreeMap<u32, Entry>,
    /// Entries that changed in this revision.
    pub own: BTreeMap<u32, Entry>,
    pub trailer: Dict,
}

/// An object physically present in the file, top-level or inside an object stream.
#[derive(Clone, Debug)]
pub struct Body {
    pub num: u32,
    pub generation: u16,
    pub start: usize,
    pub end: usize,
    pub stream: bool,
    /// For objects packed in an object stream: that stream's object number and our index in it.
    pub packed: Option<(u32, u32)>,
    /// The top-level body this lives in (itself unless packed).
    pub host: usize,
}

type Members = Rc<Vec<(u32, Obj)>>;
type Section = (usize, Vec<(u32, Entry)>, Dict, bool);

pub struct Pdf {
    pub data: Vec<u8>,
    pub header_at: usize,
    pub version: String,
    pub bodies: Vec<Body>,
    pub revs: Vec<Rev>,
    /// Structural oddities worth telling the reader about.
    pub notes: Vec<String>,
    /// True when no usable cross-reference was found and objects were found by scanning.
    pub rebuilt: bool,
    /// Decryption, when the file is encrypted and opens with the password given (usually none).
    pub crypt: Option<crate::crypt::Crypt>,
    encrypt_num: Option<u32>,
    cache: RefCell<HashMap<Entry, Rc<Obj>>>,
    objstm: RefCell<HashMap<Entry, Members>>,
}

impl Pdf {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn parse(data: Vec<u8>) -> Pdf {
        Pdf::parse_with_password(data, b"")
    }

    pub fn parse_with_password(data: Vec<u8>, password: &[u8]) -> Pdf {
        let header_at = obj::find(&data[..data.len().min(1024)], b"%PDF-").unwrap_or(0);
        let version = data
            .get(header_at + 5..header_at + 8)
            .map(|v| String::from_utf8_lossy(v).trim().to_string())
            .unwrap_or_default();
        let mut pdf = Pdf {
            data,
            header_at,
            version,
            bodies: Vec::new(),
            revs: Vec::new(),
            notes: Vec::new(),
            rebuilt: false,
            crypt: None,
            encrypt_num: None,
            cache: RefCell::default(),
            objstm: RefCell::default(),
        };
        if header_at > 0 {
            pdf.notes.push(format!("{header_at} bytes come before the PDF header (another file format glued in front?)"));
        }
        pdf.scan_bodies();
        pdf.find_revisions();
        pdf.open_encryption(password);
        pdf.unpack_object_streams();
        pdf
    }

    fn open_encryption(&mut self, password: &[u8]) {
        let Some(t) = self.revs.last().map(|r| r.trailer.clone()) else { return };
        let Some(e) = t.get("Encrypt") else { return };
        self.encrypt_num = e.as_ref().map(|r| r.0);
        let enc = match e {
            Obj::Dict(d) => Some(d.clone()),
            Obj::Ref(n, _) => match self.revs.last().and_then(|r| r.map.get(n)) {
                Some(Entry::At(o, _)) => obj::parse_indirect(&self.data, *o, &|_| None).and_then(|i| i.obj.as_dict().cloned()),
                _ => None,
            },
            _ => None,
        };
        let Some(enc) = enc else {
            self.notes.push("encrypted, but the encryption dictionary can't be read".into());
            return;
        };
        let id0 = t.get("ID").and_then(Obj::as_array).and_then(|a| a.first()).and_then(Obj::as_str).unwrap_or(&[]).to_vec();
        match crate::crypt::open(&enc, &id0, password) {
            crate::crypt::Opened::Ok(c) => {
                self.notes.push(if password.is_empty() { format!("encrypted ({}) but opens without a password: decrypted", c.description) } else { format!("encrypted ({}): decrypted with the password given", c.description) });
                self.crypt = Some(c);
            }
            crate::crypt::Opened::NeedsPassword(how) => self.notes.push(format!("encrypted ({how}) and locked with a password: give it with --password to read the contents")),
            crate::crypt::Opened::Unsupported(why) => self.notes.push(format!("encrypted with an unsupported scheme ({why}): contents can't be read")),
        }
    }

    /// Walk the file object by object, skipping stream data so binary bytes are never mistaken
    /// for object headers.
    fn scan_bodies(&mut self) {
        let b = &self.data;
        let mut i = self.header_at;
        let mut out = Vec::new();
        while let Some(rel) = obj::find(&b[i..], b"obj") {
            let at = i + rel;
            i = at + 3;
            if b.get(at + 3).is_some_and(|c| !obj::is_ws(*c) && !obj::is_delim(*c)) {
                continue;
            }
            // Walk back over "<num> <generation> ".
            let mut s = at;
            let mut fields = 0;
            while fields < 2 {
                while s > 0 && obj::is_ws(b[s - 1]) {
                    s -= 1;
                }
                let e = s;
                while s > 0 && b[s - 1].is_ascii_digit() {
                    s -= 1;
                }
                if s == e {
                    break;
                }
                fields += 1;
            }
            if fields < 2 || (s > 0 && !obj::is_ws(b[s - 1]) && !obj::is_delim(b[s - 1])) {
                continue;
            }
            if let Some(ind) = obj::parse_indirect(b, s, &|_| None) {
                let idx = out.len();
                out.push(Body { num: ind.num, generation: ind.generation, start: ind.start, end: ind.end, stream: matches!(ind.obj, Obj::Stream(_)), packed: None, host: idx });
                i = ind.end.max(i);
            }
        }
        self.bodies = out;
    }

    fn in_stream_data(&self, pos: usize) -> bool {
        self.bodies.iter().any(|b| b.stream && pos > b.start && pos < b.end)
    }

    fn find_revisions(&mut self) {
        let b = &self.data;
        let mut eofs = Vec::new();
        let mut i = 0;
        while let Some(rel) = obj::find(&b[i..], b"%%EOF") {
            let at = i + rel;
            i = at + 5;
            if self.in_stream_data(at) {
                continue;
            }
            let mut end = at + 5;
            if b.get(end) == Some(&b'\r') {
                end += 1;
            }
            if b.get(end) == Some(&b'\n') {
                end += 1;
            }
            eofs.push((at, end));
        }
        let mut seg_start = 0;
        let mut revs: Vec<Rev> = Vec::new();
        for (at, end) in eofs {
            let Some(sx) = obj::rfind(&b[seg_start..at], b"startxref").map(|r| seg_start + r) else { continue };
            let mut lx = Lexer::new(b, sx + 9);
            let Some(Tok::Obj(Obj::Int(off))) = lx.token() else { continue };
            let Some((map, trailer, xs, xref_at)) = self.read_chain(off as usize, end) else { continue };
            // A real revision is complete on its own: nothing it points to lies beyond its end.
            let complete = map.values().all(|e| match e {
                Entry::At(o, _) => *o < end,
                _ => true,
            });
            if !complete {
                continue;
            }
            let own = match revs.last() {
                Some(prev) => map.iter().filter(|(k, v)| prev.map.get(k) != Some(v)).map(|(k, v)| (*k, *v)).collect(),
                None => map.clone(),
            };
            revs.push(Rev { end, xref_at, xref_stream: xs, map, own, trailer });
            seg_start = end;
        }
        let tail_from = revs.last().map(|r| r.end).unwrap_or(0);
        if revs.is_empty() || self.bodies.iter().any(|bd| bd.start >= tail_from) {
            // No usable cross-reference, or objects appended after the last one: rebuild from a scan.
            let mut map = BTreeMap::new();
            for bd in &self.bodies {
                map.insert(bd.num, Entry::At(bd.start, bd.generation));
            }
            if !revs.is_empty() {
                let n = self.bodies.iter().filter(|bd| bd.start >= tail_from).count();
                self.notes.push(format!("{n} objects were appended after the last %%EOF without a cross-reference (an unfinished save, or data added by hand)"));
            } else {
                self.notes.push("no readable cross-reference table: objects were found by scanning the file".into());
            }
            self.rebuilt = true;
            let trailer = self.scan_trailer(&map);
            let own = match revs.last() {
                Some(prev) => map.iter().filter(|(k, v)| prev.map.get(k) != Some(v)).map(|(k, v)| (*k, *v)).collect(),
                None => map.clone(),
            };
            revs.push(Rev { end: self.data.len(), xref_at: 0, xref_stream: false, map, own, trailer });
        }
        let last_end = revs.last().map(|r| r.end).unwrap_or(0);
        let trailing = self.data.len().saturating_sub(last_end);
        if trailing > 0 && self.data[last_end..].iter().any(|c| !obj::is_ws(*c)) {
            let tail = &self.data[last_end..];
            let printable = tail.iter().take(200).filter(|c| c.is_ascii_graphic() || **c == b' ' || **c == b'\n').count();
            let preview = if printable * 10 >= tail.len().min(200) * 9 {
                format!(": \"{}\"", String::from_utf8_lossy(&tail[..tail.len().min(80)]).split_whitespace().collect::<Vec<_>>().join(" "))
            } else {
                String::new()
            };
            self.notes.push(format!("{trailing} bytes follow the end of the PDF (appended data){preview}"));
        }
        self.revs = revs;
    }

    /// Follow a cross-reference chain from `off`, newest first.
    fn read_chain(&self, off: usize, limit: usize) -> Option<(BTreeMap<u32, Entry>, Dict, bool, usize)> {
        let mut map = BTreeMap::new();
        let mut first_trailer = None;
        let mut seen = HashSet::new();
        let mut next = Some(off);
        let mut is_stream = false;
        let mut first_at = off;
        while let Some(o) = next {
            if !seen.insert(o) || o >= limit {
                if o >= limit {
                    return None;
                }
                break;
            }
            let (at, entries, trailer, xs) = self.read_section(o)?;
            if first_trailer.is_none() {
                is_stream = xs;
                first_at = at;
            }
            for (k, v) in entries {
                map.entry(k).or_insert(v);
            }
            // Hybrid files: an xref stream supplements the table.
            if let Some(xo) = trailer.int("XRefStm")
                && let Some((_, e2, _, _)) = self.read_section(xo as usize) {
                    for (k, v) in e2 {
                        map.entry(k).or_insert(v);
                    }
                }
            next = trailer.int("Prev").map(|p| p as usize);
            if first_trailer.is_none() {
                first_trailer = Some(trailer);
            }
        }
        Some((map, first_trailer?, is_stream, first_at))
    }

    /// One cross-reference section: a classic table or an xref stream. Tolerates an offset that
    /// is a few bytes out, which some writers produce.
    fn read_section(&self, off: usize) -> Option<Section> {
        let b = &self.data;
        for delta in [0i64, -1, 1, -2, 2, -4, 4, -8, 8, -16, 16, -32, 32] {
            let o = off as i64 + delta;
            if o < 0 || o as usize >= b.len() {
                continue;
            }
            let o = o as usize;
            let mut lx = Lexer::new(b, o);
            lx.skip_ws();
            if lx.starts_with(b"xref") {
                lx.pos += 4;
                return self.read_table(lx).map(|(e, t)| (o, e, t, false));
            }
            if let Some(ind) = obj::parse_indirect(b, o, &|_| None)
                && let Obj::Stream(s) = &ind.obj
                    && s.dict.is_type("XRef") {
                        return Some((o, xref_stream_entries(s), s.dict.clone(), true));
                    }
        }
        None
    }

    fn read_table(&self, mut lx: Lexer) -> Option<(Vec<(u32, Entry)>, Dict)> {
        let mut entries = Vec::new();
        loop {
            lx.skip_ws();
            if lx.starts_with(b"trailer") {
                lx.pos += 7;
                let t = lx.object()?.as_dict()?.clone();
                return Some((entries, t));
            }
            let Some(Tok::Obj(Obj::Int(start))) = lx.token() else { return None };
            let Some(Tok::Obj(Obj::Int(count))) = lx.token() else { return None };
            for k in 0..count.max(0) {
                let (Some(Tok::Obj(Obj::Int(a))), Some(Tok::Obj(Obj::Int(g))), Some(Tok::Op(kind))) = (lx.token(), lx.token(), lx.token()) else { return None };
                let num = (start + k) as u32;
                let e = if kind == b"n" { Entry::At(a as usize, g as u16) } else { Entry::Free(g as u16) };
                entries.push((num, e));
            }
        }
    }

    /// Without a cross-reference: the last trailer dictionary in the file, or the last catalog.
    fn scan_trailer(&self, map: &BTreeMap<u32, Entry>) -> Dict {
        if let Some(at) = obj::rfind(&self.data, b"trailer")
            && let Some(Obj::Dict(d)) = Lexer::new(&self.data, at + 7).object()
                && d.has("Root") {
                    return d;
                }
        let mut d = Dict::default();
        for (num, e) in map.iter().rev() {
            if let Entry::At(o, g) = e
                && let Some(ind) = obj::parse_indirect(&self.data, *o, &|_| None)
                    && ind.obj.as_dict().is_some_and(|d| d.is_type("Catalog")) {
                        d.0.push((b"Root".to_vec(), Obj::Ref(*num, *g)));
                        break;
                    }
        }
        d
    }

    /// Record the objects packed inside every object stream as bodies of their own.
    fn unpack_object_streams(&mut self) {
        let mut extra = Vec::new();
        for (hi, bd) in self.bodies.iter().enumerate() {
            if !bd.stream {
                continue;
            }
            let Some(ind) = self.raw_at(bd.start) else { continue };
            let Obj::Stream(s) = &ind.obj else { continue };
            if !s.dict.is_type("ObjStm") {
                continue;
            }
            for (idx, (num, _)) in parse_objstm(s).iter().enumerate() {
                extra.push(Body { num: *num, generation: 0, start: bd.start, end: bd.end, stream: false, packed: Some((bd.num, idx as u32)), host: hi });
            }
        }
        self.bodies.extend(extra);
    }

    /// Parse the indirect object at a byte offset, resolving an indirect /Length through the
    /// newest revision.
    pub fn raw_at(&self, off: usize) -> Option<Indirect> {
        let len = |n: u32| -> Option<i64> {
            let rev = self.revs.last()?;
            match rev.map.get(&n)? {
                Entry::At(o, _) => match obj::parse_indirect(&self.data, *o, &|_| None)?.obj {
                    Obj::Int(i) => Some(i),
                    _ => None,
                },
                _ => None,
            }
        };
        let mut ind = obj::parse_indirect(&self.data, off, &len)?;
        if let Some(c) = &self.crypt
            && Some(ind.num) != self.encrypt_num {
                c.decrypt(ind.num, ind.generation, &mut ind.obj);
            }
        Some(ind)
    }

    /// Bytes after the end of the last revision.
    pub fn appended(&self) -> &[u8] {
        let end = self.revs.last().map(|r| r.end).unwrap_or(self.data.len()).min(self.data.len());
        &self.data[end..]
    }

    pub fn last(&self) -> usize {
        self.revs.len().saturating_sub(1)
    }

    /// Object `num` as of revision `rev`.
    pub fn get(&self, rev: usize, num: u32) -> Option<Rc<Obj>> {
        let e = *self.revs.get(rev)?.map.get(&num)?;
        self.entry(rev, e)
    }

    pub fn entry(&self, rev: usize, e: Entry) -> Option<Rc<Obj>> {
        if let Some(o) = self.cache.borrow().get(&e) {
            return Some(o.clone());
        }
        let o = match e {
            Entry::Free(_) => return None,
            Entry::At(off, _) => Rc::new(self.raw_at(off)?.obj),
            Entry::In(stm, idx) => {
                let se = *self.revs.get(rev)?.map.get(&stm)?;
                let members = self.objstm_members(rev, se)?;
                Rc::new(members.get(idx as usize)?.1.clone())
            }
        };
        self.cache.borrow_mut().insert(e, o.clone());
        Some(o)
    }

    fn objstm_members(&self, rev: usize, se: Entry) -> Option<Members> {
        if let Some(m) = self.objstm.borrow().get(&se) {
            return Some(m.clone());
        }
        let s = self.entry(rev, se)?;
        let m = Rc::new(parse_objstm(s.as_stream()?));
        self.objstm.borrow_mut().insert(se, m.clone());
        Some(m)
    }

    /// Follow references until a direct object.
    pub fn resolve(&self, rev: usize, o: &Obj) -> Option<Rc<Obj>> {
        let mut cur = Rc::new(o.clone());
        for _ in 0..32 {
            match &*cur {
                Obj::Ref(n, _) => cur = self.get(rev, *n)?,
                _ => return Some(cur),
            }
        }
        None
    }

    pub fn dict_get(&self, rev: usize, d: &Dict, key: &str) -> Option<Rc<Obj>> {
        self.resolve(rev, d.get(key)?)
    }

    pub fn decode(&self, s: &obj::Stream) -> Decoded {
        filters::decode(s)
    }

    pub fn catalog(&self, rev: usize) -> Option<Rc<Obj>> {
        let t = &self.revs.get(rev)?.trailer;
        self.dict_get(rev, t, "Root")
    }

    pub fn info(&self, rev: usize) -> Option<Rc<Obj>> {
        let t = &self.revs.get(rev)?.trailer;
        self.dict_get(rev, t, "Info")
    }

    pub fn encrypted(&self) -> bool {
        self.revs.last().is_some_and(|r| r.trailer.has("Encrypt"))
    }

    /// Encrypted and not decrypted.
    pub fn locked(&self) -> bool {
        self.encrypted() && self.crypt.is_none()
    }

    /// Page objects in order, as of `rev`: (object number, page dict with inherited attributes).
    pub fn pages(&self, rev: usize) -> Vec<(u32, Dict)> {
        let mut out = Vec::new();
        let Some(cat) = self.catalog(rev) else { return out };
        let Some(root) = cat.as_dict().and_then(|c| c.get("Pages")).cloned() else { return out };
        let mut seen = HashSet::new();
        self.walk_pages(rev, &root, &Dict::default(), &mut out, &mut seen, 0);
        out
    }

    fn walk_pages(&self, rev: usize, node: &Obj, inherit: &Dict, out: &mut Vec<(u32, Dict)>, seen: &mut HashSet<u32>, depth: usize) {
        if depth > 64 {
            return;
        }
        let num = node.as_ref().map(|r| r.0).unwrap_or(0);
        if num != 0 && !seen.insert(num) {
            return;
        }
        let Some(o) = self.resolve(rev, node) else { return };
        let Some(d) = o.as_dict() else { return };
        let mut inh = inherit.clone();
        for k in ["Resources", "MediaBox", "CropBox", "Rotate"] {
            if let Some(v) = d.get(k) {
                inh.0.retain(|(kk, _)| kk != k.as_bytes());
                inh.0.push((k.as_bytes().to_vec(), v.clone()));
            }
        }
        match d.get("Kids").and_then(|k| self.resolve(rev, k)) {
            Some(kids) if !d.is_type("Page") => {
                if let Some(a) = kids.as_array() {
                    for k in a {
                        self.walk_pages(rev, k, &inh, out, seen, depth + 1);
                    }
                }
            }
            _ => {
                let mut page = d.clone();
                for (k, v) in &inh.0 {
                    if !page.0.iter().any(|(kk, _)| kk == k) {
                        page.0.push((k.clone(), v.clone()));
                    }
                }
                out.push((num, page));
            }
        }
    }

    /// Object numbers reachable from the trailer of `rev`.
    pub fn reachable(&self, rev: usize) -> HashSet<u32> {
        let mut seen = HashSet::new();
        let Some(r) = self.revs.get(rev) else { return seen };
        let mut stack = Vec::new();
        Obj::Dict(r.trailer.clone()).refs(&mut stack);
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            if let Some(o) = self.get(rev, n) {
                o.refs(&mut stack);
            }
        }
        seen
    }

    /// The bytes of revision `rev` as a standalone file.
    pub fn revision_bytes(&self, rev: usize) -> &[u8] {
        &self.data[..self.revs[rev].end.min(self.data.len())]
    }
}

fn xref_stream_entries(s: &obj::Stream) -> Vec<(u32, Entry)> {
    let data = match filters::decode(s) {
        Decoded::Data(d) | Decoded::Partial(d, _) => d,
        Decoded::Image(..) => return Vec::new(),
    };
    let w: Vec<usize> = s.dict.get("W").and_then(|w| w.as_array()).map(|a| a.iter().filter_map(|x| x.as_int()).map(|x| x.max(0) as usize).collect()).unwrap_or_default();
    if w.len() < 3 || w.iter().sum::<usize>() == 0 {
        return Vec::new();
    }
    let size = s.dict.int("Size").unwrap_or(0);
    let index: Vec<i64> = s.dict.get("Index").and_then(|i| i.as_array()).map(|a| a.iter().filter_map(|x| x.as_int()).collect()).unwrap_or_else(|| vec![0, size]);
    let rw = w[0] + w[1] + w[2];
    let field = |row: &[u8], from: usize, n: usize| -> u64 { row[from..from + n].iter().fold(0u64, |a, &b| a << 8 | b as u64) };
    let mut rows = data.chunks_exact(rw);
    let mut out = Vec::new();
    for pair in index.chunks(2) {
        let [start, count] = pair else { break };
        for k in 0..*count {
            let Some(row) = rows.next() else { return out };
            let t = if w[0] == 0 { 1 } else { field(row, 0, w[0]) };
            let a = field(row, w[0], w[1]);
            let c = field(row, w[0] + w[1], w[2]);
            let num = (start + k) as u32;
            let e = match t {
                0 => Entry::Free(c as u16),
                1 => Entry::At(a as usize, c as u16),
                2 => Entry::In(a as u32, c as u32),
                _ => continue,
            };
            out.push((num, e));
        }
    }
    out
}

/// Members of an object stream, in order.
pub fn parse_objstm(s: &obj::Stream) -> Vec<(u32, Obj)> {
    let data = match filters::decode(s) {
        Decoded::Data(d) | Decoded::Partial(d, _) => d,
        Decoded::Image(..) => return Vec::new(),
    };
    let n = s.dict.int("N").unwrap_or(0).max(0) as usize;
    let first = s.dict.int("First").unwrap_or(0).max(0) as usize;
    let mut lx = Lexer::new(&data, 0);
    let mut heads = Vec::new();
    for _ in 0..n {
        let (Some(Tok::Obj(Obj::Int(num))), Some(Tok::Obj(Obj::Int(off)))) = (lx.token(), lx.token()) else { break };
        heads.push((num as u32, off.max(0) as usize));
    }
    heads
        .into_iter()
        .map(|(num, off)| {
            let mut l = Lexer::new(&data, (first + off).min(data.len()));
            (num, l.object().unwrap_or(Obj::Null))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Pdf {
        Pdf::parse(std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap())
    }

    #[test]
    fn incremental_saves_are_revisions() {
        let p = fixture("incremental.pdf");
        assert_eq!(p.revs.len(), 3, "{:?}", p.notes);
        assert_eq!(p.pages(0).len(), 2);
        assert_eq!(p.pages(2).len(), 1);
        // Every revision is a complete file of its own.
        for r in 0..p.revs.len() {
            let sub = Pdf::parse(p.revision_bytes(r).to_vec());
            assert_eq!(sub.revs.len(), r + 1);
        }
    }

    #[test]
    fn linearized_is_one_revision() {
        let p = fixture("linearized.pdf");
        assert_eq!(p.revs.len(), 1, "{:?}", p.notes);
        assert_eq!(p.pages(0).len(), 1);
    }

    #[test]
    fn object_streams_resolve() {
        let p = fixture("objstm.pdf");
        assert_eq!(p.revs.len(), 1);
        assert!(p.revs[0].xref_stream);
        assert_eq!(p.pages(0).len(), 1);
        assert!(p.bodies.iter().any(|b| b.packed.is_some()));
    }

    #[test]
    fn encrypted_files_open_without_a_password() {
        for f in ["enc-40.pdf", "enc-128useaesn.pdf", "enc-128useaesy.pdf", "enc-256.pdf"] {
            let p = fixture(f);
            assert!(p.crypt.is_some(), "{f}: {:?}", p.notes);
            let r = p.last();
            let (_, page) = &p.pages(r)[0];
            let s = crate::hidden::scan_page(&p, r, 1, page);
            assert!(s.all_lines.iter().any(|l| l.contains("Source for the leak:")), "{f}: {:?}", s.all_lines);
            assert_eq!(crate::meta::info_map(&p, r).get("Author").map(String::as_str), Some("Legal Dept"), "{f}");
        }
        let locked = fixture("enc-locked.pdf");
        assert!(locked.locked());
        let opened = Pdf::parse_with_password(std::fs::read(format!("{}/tests/fixtures/enc-locked.pdf", env!("CARGO_MANIFEST_DIR"))).unwrap(), b"userpw");
        assert!(opened.crypt.is_some());
    }

    #[test]
    fn broken_xref_falls_back_to_scanning() {
        let mut d = std::fs::read(format!("{}/tests/fixtures/orphan.pdf", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let at = obj::rfind(&d, b"startxref").unwrap();
        d[at + 10] = b'9'; // corrupt the offset
        d[at + 11] = b'9';
        let p = Pdf::parse(d);
        assert_eq!(p.pages(p.last()).len(), 1);
    }
}
