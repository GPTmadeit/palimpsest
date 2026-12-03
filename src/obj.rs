//! PDF objects and a forgiving parser for them.
//!
//! Forensic input is often damaged or hand-edited, so the parser never trusts a length it can
//! check and never gives up on a whole file because one object is malformed.

use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    Ref(u32, u16),
    Stream(Stream),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(pub Vec<(Vec<u8>, Obj)>);

#[derive(Clone, Debug, PartialEq)]
pub struct Stream {
    pub dict: Dict,
    /// Raw (still encoded) bytes.
    pub raw: Vec<u8>,
    /// Where the raw bytes start in the file.
    pub at: usize,
}

impl Dict {
    pub fn get(&self, key: &str) -> Option<&Obj> {
        self.0.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v)
    }
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    pub fn name(&self, key: &str) -> Option<&[u8]> {
        self.get(key).and_then(Obj::as_name)
    }
    pub fn is_type(&self, t: &str) -> bool {
        self.name("Type") == Some(t.as_bytes())
    }
    pub fn int(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Obj::as_int)
    }
}

impl Obj {
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            Obj::Real(r) => Some(*r as i64),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&[u8]> {
        match self {
            Obj::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Obj]> {
        match self {
            Obj::Array(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }
    pub fn as_stream(&self) -> Option<&Stream> {
        match self {
            Obj::Stream(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_ref(&self) -> Option<(u32, u16)> {
        match self {
            Obj::Ref(n, g) => Some((*n, *g)),
            _ => None,
        }
    }
    /// Every indirect reference inside this object.
    pub fn refs(&self, out: &mut Vec<u32>) {
        match self {
            Obj::Ref(n, _) => out.push(*n),
            Obj::Array(a) => a.iter().for_each(|o| o.refs(out)),
            Obj::Dict(d) => d.0.iter().for_each(|(_, o)| o.refs(out)),
            Obj::Stream(s) => s.dict.0.iter().for_each(|(_, o)| o.refs(out)),
            _ => {}
        }
    }
}

impl fmt::Display for Obj {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Obj::Null => write!(f, "null"),
            Obj::Bool(b) => write!(f, "{b}"),
            Obj::Int(i) => write!(f, "{i}"),
            Obj::Real(r) => write!(f, "{r}"),
            Obj::Name(n) => write!(f, "/{}", String::from_utf8_lossy(n)),
            Obj::Str(s) => write!(f, "({})", crate::text::pdf_string(s)),
            Obj::Array(a) => {
                write!(f, "[")?;
                for (i, o) in a.iter().enumerate() {
                    if i > 0 {
                        write!(f, " ")?;
                    }
                    write!(f, "{o}")?;
                }
                write!(f, "]")
            }
            Obj::Dict(d) => {
                write!(f, "<<")?;
                for (k, v) in &d.0 {
                    write!(f, " /{} {v}", String::from_utf8_lossy(k))?;
                }
                write!(f, " >>")
            }
            Obj::Ref(n, g) => write!(f, "{n} {g} R"),
            Obj::Stream(s) => write!(f, "{} stream({} bytes)", Obj::Dict(s.dict.clone()), s.raw.len()),
        }
    }
}

pub fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}
pub fn is_delim(c: u8) -> bool {
    matches!(c, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}
fn is_regular(c: u8) -> bool {
    !is_ws(c) && !is_delim(c)
}

/// A token in a content stream: an operand object or an operator keyword.
#[derive(Debug, PartialEq)]
pub enum Tok {
    Obj(Obj),
    Op(Vec<u8>),
}

pub struct Lexer<'a> {
    pub b: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(b: &'a [u8], pos: usize) -> Self {
        Lexer { b, pos }
    }

    pub fn skip_ws(&mut self) {
        while self.pos < self.b.len() {
            let c = self.b[self.pos];
            if is_ws(c) {
                self.pos += 1;
            } else if c == b'%' {
                while self.pos < self.b.len() && self.b[self.pos] != b'\n' && self.b[self.pos] != b'\r' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.pos).copied()
    }

    fn keyword(&mut self) -> &'a [u8] {
        let s = self.pos;
        while self.pos < self.b.len() && is_regular(self.b[self.pos]) {
            self.pos += 1;
        }
        &self.b[s..self.pos]
    }

    pub fn starts_with(&self, kw: &[u8]) -> bool {
        self.b[self.pos..].starts_with(kw) && self.b.get(self.pos + kw.len()).is_none_or(|c| !is_regular(*c))
    }

    /// One token. In object context, `n g R` becomes a reference.
    pub fn token(&mut self) -> Option<Tok> {
        self.skip_ws();
        let c = self.peek()?;
        let obj = match c {
            b'/' => {
                self.pos += 1;
                let raw = self.keyword();
                Obj::Name(unescape_name(raw))
            }
            b'(' => Obj::Str(self.literal_string()),
            b'<' if self.b.get(self.pos + 1) == Some(&b'<') => {
                self.pos += 2;
                Obj::Dict(self.dict_body())
            }
            b'<' => Obj::Str(self.hex_string()),
            b'[' => {
                self.pos += 1;
                let mut a = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        None => break,
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => match self.object_or_op() {
                            Some(Tok::Obj(o)) => a.push(o),
                            Some(Tok::Op(op)) if op.is_empty() => self.pos += 1,
                            Some(Tok::Op(_)) => {}
                            None => break,
                        },
                    }
                }
                Obj::Array(a)
            }
            b']' | b'>' | b')' | b'}' | b'{' => {
                self.pos += 1;
                return Some(Tok::Op(vec![c]));
            }
            _ => {
                let kw = self.keyword();
                if kw.is_empty() {
                    self.pos += 1;
                    return Some(Tok::Op(Vec::new()));
                }
                match kw {
                    b"true" => Obj::Bool(true),
                    b"false" => Obj::Bool(false),
                    b"null" => Obj::Null,
                    _ => match parse_number(kw) {
                        Some(n) => n,
                        None => return Some(Tok::Op(kw.to_vec())),
                    },
                }
            }
        };
        Some(Tok::Obj(obj))
    }

    /// Like `token`, but folds `n g R` into a reference.
    fn object_or_op(&mut self) -> Option<Tok> {
        let t = self.token()?;
        if let Tok::Obj(Obj::Int(n)) = t {
            let save = self.pos;
            if let Some(Tok::Obj(Obj::Int(g))) = self.token() {
                self.skip_ws();
                if self.starts_with(b"R") && n >= 0 && (0..=65535).contains(&g) {
                    self.pos += 1;
                    return Some(Tok::Obj(Obj::Ref(n as u32, g as u16)));
                }
            }
            self.pos = save;
            return Some(Tok::Obj(Obj::Int(n)));
        }
        Some(t)
    }

    pub fn object(&mut self) -> Option<Obj> {
        match self.object_or_op()? {
            Tok::Obj(o) => Some(o),
            Tok::Op(_) => None,
        }
    }

    fn dict_body(&mut self) -> Dict {
        let mut d = Dict::default();
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some(b'>') => {
                    self.pos += 1;
                    if self.peek() == Some(b'>') {
                        self.pos += 1;
                    }
                    break;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let key = unescape_name(self.keyword());
                    self.skip_ws();
                    if self.peek() == Some(b'>') {
                        d.0.push((key, Obj::Null));
                        continue;
                    }
                    match self.object_or_op() {
                        Some(Tok::Obj(v)) => d.0.push((key, v)),
                        Some(Tok::Op(op)) if op == b">" => {
                            d.0.push((key, Obj::Null));
                            if self.peek() == Some(b'>') {
                                self.pos += 1;
                            }
                            break;
                        }
                        Some(Tok::Op(_)) => d.0.push((key, Obj::Null)),
                        None => break,
                    }
                }
                Some(_) => {
                    // Junk where a key should be: skip a token.
                    if self.token().is_none() {
                        break;
                    }
                }
            }
        }
        d
    }

    fn literal_string(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(c) = self.peek() {
            self.pos += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + (d - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        _ => out.push(e),
                    }
                }
                _ => out.push(c),
            }
        }
        out
    }

    fn hex_string(&mut self) -> Vec<u8> {
        self.pos += 1;
        let mut nib = Vec::new();
        while let Some(c) = self.peek() {
            self.pos += 1;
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
}

fn parse_number(kw: &[u8]) -> Option<Obj> {
    let s = std::str::from_utf8(kw).ok()?;
    if !s.bytes().all(|c| c.is_ascii_digit() || c == b'.' || c == b'-' || c == b'+') || !s.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if !s.contains('.')
        && let Ok(i) = s.parse::<i64>() {
            return Some(Obj::Int(i));
        }
    // Tolerate things like "--5" or "4.5.1" by keeping the leading sane part.
    let clean: String = {
        let mut out = String::new();
        let mut dot = false;
        for (i, ch) in s.chars().enumerate() {
            match ch {
                '-' | '+' if i == 0 => out.push(ch),
                '-' | '+' => {}
                '.' if !dot => {
                    dot = true;
                    out.push('.');
                }
                '.' => break,
                _ => out.push(ch),
            }
        }
        out
    };
    let clean = if clean.ends_with('.') { format!("{clean}0") } else { clean };
    let clean = if clean.starts_with('.') || clean.starts_with("-.") || clean.starts_with("+.") { clean.replacen('.', "0.", 1) } else { clean };
    clean.parse::<f64>().ok().map(Obj::Real)
}

fn unescape_name(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'#' && i + 2 < raw.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&raw[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        out.push(raw[i]);
        i += 1;
    }
    out
}

/// An indirect object as it physically sits in the file.
#[derive(Clone, Debug)]
pub struct Indirect {
    pub num: u32,
    pub generation: u16,
    pub obj: Obj,
    /// Byte range of `n g obj ... endobj`.
    pub start: usize,
    pub end: usize,
}

/// Parse `n g obj <object> [stream ... endstream] endobj` at `pos`.
/// `length` resolves an indirect /Length if the caller can.
pub fn parse_indirect(b: &[u8], pos: usize, length: &dyn Fn(u32) -> Option<i64>) -> Option<Indirect> {
    let mut lx = Lexer::new(b, pos);
    lx.skip_ws();
    let start = lx.pos;
    let Some(Tok::Obj(Obj::Int(num))) = lx.token() else { return None };
    let Some(Tok::Obj(Obj::Int(generation))) = lx.token() else { return None };
    lx.skip_ws();
    if !lx.starts_with(b"obj") || num < 0 || !(0..=65535).contains(&generation) {
        return None;
    }
    lx.pos += 3;
    let obj = lx.object().unwrap_or(Obj::Null);
    lx.skip_ws();
    let obj = if lx.starts_with(b"stream") {
        let Obj::Dict(dict) = obj else { return None };
        lx.pos += 6;
        if b.get(lx.pos) == Some(&b'\r') {
            lx.pos += 1;
        }
        if b.get(lx.pos) == Some(&b'\n') {
            lx.pos += 1;
        }
        let data_at = lx.pos;
        let declared = match dict.get("Length") {
            Some(Obj::Int(n)) => Some(*n),
            Some(Obj::Ref(n, _)) => length(*n),
            _ => None,
        };
        let fits = |n: i64| -> bool {
            if n < 0 || data_at + n as usize > b.len() {
                return false;
            }
            let mut l = Lexer::new(b, data_at + n as usize);
            l.skip_ws();
            l.b[l.pos..].starts_with(b"endstream")
        };
        let len = match declared {
            Some(n) if fits(n) => n as usize,
            _ => {
                // Find endstream and trim the end-of-line before it.
                let rel = find(&b[data_at..], b"endstream")?;
                let mut e = data_at + rel;
                if e > data_at && b[e - 1] == b'\n' {
                    e -= 1;
                }
                if e > data_at && b[e - 1] == b'\r' {
                    e -= 1;
                }
                e - data_at
            }
        };
        lx.pos = data_at + len;
        lx.skip_ws();
        if lx.starts_with(b"endstream") {
            lx.pos += 9;
        }
        Obj::Stream(Stream { dict, raw: b[data_at..data_at + len].to_vec(), at: data_at })
    } else {
        obj
    };
    lx.skip_ws();
    if lx.starts_with(b"endobj") {
        lx.pos += 6;
    }
    Some(Indirect { num: num as u32, generation: generation as u16, obj, start, end: lx.pos })
}

pub fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

pub fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    hay.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(s: &str) -> Obj {
        Lexer::new(s.as_bytes(), 0).object().unwrap()
    }

    #[test]
    fn parses_the_basics() {
        assert_eq!(one("42"), Obj::Int(42));
        assert_eq!(one("-.5"), Obj::Real(-0.5));
        assert_eq!(one("4."), Obj::Real(4.0));
        assert_eq!(one("/A#20B"), Obj::Name(b"A B".to_vec()));
        assert_eq!(one("(a\\(b\\)c\\101 (x))"), Obj::Str(b"a(b)cA (x)".to_vec()));
        assert_eq!(one("<48 656C6C6F>"), Obj::Str(b"Hello".to_vec()));
        assert_eq!(one("<4>"), Obj::Str(vec![0x40]));
        assert_eq!(one("[1 0 R 2 /X]"), Obj::Array(vec![Obj::Ref(1, 0), Obj::Int(2), Obj::Name(b"X".to_vec())]));
        let d = one("<< /Type /Page /Kids [3 0 R] /N null /Sub << /A 1 >> >>");
        let d = d.as_dict().unwrap();
        assert!(d.is_type("Page"));
        assert_eq!(d.get("Kids").unwrap().as_array().unwrap()[0], Obj::Ref(3, 0));
        assert_eq!(d.get("Sub").unwrap().as_dict().unwrap().int("A"), Some(1));
    }

    #[test]
    fn stream_with_wrong_length_is_recovered() {
        let b = b"7 0 obj\n<< /Length 999 >>\nstream\nhello world\nendstream\nendobj\n";
        let o = parse_indirect(b, 0, &|_| None).unwrap();
        assert_eq!(o.num, 7);
        assert_eq!(o.obj.as_stream().unwrap().raw, b"hello world");
        assert_eq!(o.end, b.len() - 1);
    }

    #[test]
    fn content_tokens() {
        let mut lx = Lexer::new(b"BT /F1 12 Tf [(A) -20 (B)] TJ ET", 0);
        let mut ops = Vec::new();
        while let Some(t) = lx.token() {
            if let Tok::Op(o) = t {
                ops.push(String::from_utf8(o).unwrap());
            }
        }
        assert_eq!(ops, ["BT", "Tf", "TJ", "ET"]);
    }
}
