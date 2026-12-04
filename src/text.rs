//! Fonts: turning the bytes in a text-showing operator into characters and widths.

use crate::doc::Pdf;
use crate::obj::{Dict, Lexer, Obj, Tok};
use std::collections::HashMap;

/// A PDF text string (metadata, annotations): UTF-16 with a BOM, UTF-8 with a BOM, or
/// PDFDocEncoding.
pub fn pdf_string(b: &[u8]) -> String {
    if b.starts_with(&[0xFE, 0xFF]) {
        let u: Vec<u16> = b[2..].chunks(2).map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
        return String::from_utf16_lossy(&u);
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        let u: Vec<u16> = b[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)])).collect();
        return String::from_utf16_lossy(&u);
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter().map(|&c| pdfdoc(c)).collect()
}

fn pdfdoc(c: u8) -> char {
    match c {
        0x18 => '˘',
        0x19 => 'ˇ',
        0x1A => 'ˆ',
        0x1B => '˙',
        0x1C => '˝',
        0x1D => '˛',
        0x1E => '˚',
        0x1F => '˜',
        0x80 => '•',
        0x81 => '†',
        0x82 => '‡',
        0x83 => '…',
        0x84 => '—',
        0x85 => '–',
        0x86 => 'ƒ',
        0x87 => '⁄',
        0x88 => '‹',
        0x89 => '›',
        0x8A => '−',
        0x8B => '‰',
        0x8C => '„',
        0x8D => '“',
        0x8E => '”',
        0x8F => '‘',
        0x90 => '’',
        0x91 => '‚',
        0x92 => '™',
        0x93 => 'ﬁ',
        0x94 => 'ﬂ',
        0x95 => 'Ł',
        0x96 => 'Œ',
        0x97 => 'Š',
        0x98 => 'Ÿ',
        0x99 => 'Ž',
        0x9A => 'ı',
        0x9B => 'ł',
        0x9C => 'œ',
        0x9D => 'š',
        0x9E => 'ž',
        0xA0 => '€',
        _ => c as char,
    }
}

fn winansi(c: u8) -> Option<char> {
    Some(match c {
        0x80 => '€',
        0x82 => '‚',
        0x83 => 'ƒ',
        0x84 => '„',
        0x85 => '…',
        0x86 => '†',
        0x87 => '‡',
        0x88 => 'ˆ',
        0x89 => '‰',
        0x8A => 'Š',
        0x8B => '‹',
        0x8C => 'Œ',
        0x8E => 'Ž',
        0x91 => '‘',
        0x92 => '’',
        0x93 => '“',
        0x94 => '”',
        0x95 => '•',
        0x96 => '–',
        0x97 => '—',
        0x98 => '˜',
        0x99 => '™',
        0x9A => 'š',
        0x9B => '›',
        0x9C => 'œ',
        0x9E => 'ž',
        0x9F => 'Ÿ',
        0x81 | 0x8D | 0x8F | 0x90 | 0x9D => return None,
        0..=0x1F => return None,
        _ => c as char,
    })
}

const MAC_HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

fn macroman(c: u8) -> Option<char> {
    if c < 0x20 {
        return None;
    }
    if c < 0x80 {
        return Some(c as char);
    }
    MAC_HIGH.chars().nth((c - 0x80) as usize)
}

fn standard(c: u8) -> Option<char> {
    match c {
        0x27 => Some('’'),
        0x60 => Some('‘'),
        0x20..=0x7E => Some(c as char),
        0xA1 => Some('¡'),
        0xA2 => Some('¢'),
        0xA3 => Some('£'),
        0xA5 => Some('¥'),
        0xA7 => Some('§'),
        0xA9 => Some('\''),
        0xAA => Some('“'),
        0xAB => Some('«'),
        0xAE => Some('ﬁ'),
        0xAF => Some('ﬂ'),
        0xB1 => Some('–'),
        0xB2 => Some('†'),
        0xB3 => Some('‡'),
        0xB7 => Some('•'),
        0xBA => Some('”'),
        0xBB => Some('»'),
        0xBC => Some('…'),
        0xD0 => Some('—'),
        0xE1 => Some('Æ'),
        0xF1 => Some('æ'),
        0xF5 => Some('ı'),
        0xF8 => Some('ł'),
        0xF9 => Some('ø'),
        0xFA => Some('œ'),
        0xFB => Some('ß'),
        _ => None,
    }
}

/// Unicode for an Adobe glyph name: the common names, uniXXXX / uXXXX[XX], ligatures with `_`,
/// and suffixed variants like `a.sc`.
pub fn glyph_name(name: &str) -> Option<String> {
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    if base.contains('_') {
        let parts: Option<Vec<String>> = base.split('_').map(glyph_name).collect();
        return parts.map(|p| p.concat());
    }
    if let Some(h) = base.strip_prefix("uni")
        && h.len() >= 4 && h.len() % 4 == 0 {
            let mut s = String::new();
            for k in (0..h.len()).step_by(4) {
                s.push(char::from_u32(u32::from_str_radix(&h[k..k + 4], 16).ok()?)?);
            }
            return Some(s);
        }
    if let Some(h) = base.strip_prefix('u')
        && (4..=6).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit()) {
            return char::from_u32(u32::from_str_radix(h, 16).ok()?).map(String::from);
        }
    if base.len() == 1 && base.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(base.to_string());
    }
    const NAMES: &[(&str, &str)] = &[
        ("space", " "), ("exclam", "!"), ("quotedbl", "\""), ("numbersign", "#"), ("dollar", "$"), ("percent", "%"), ("ampersand", "&"),
        ("quotesingle", "'"), ("quoteright", "’"), ("quoteleft", "‘"), ("parenleft", "("), ("parenright", ")"), ("asterisk", "*"),
        ("plus", "+"), ("comma", ","), ("hyphen", "-"), ("period", "."), ("slash", "/"), ("zero", "0"), ("one", "1"), ("two", "2"),
        ("three", "3"), ("four", "4"), ("five", "5"), ("six", "6"), ("seven", "7"), ("eight", "8"), ("nine", "9"), ("colon", ":"),
        ("semicolon", ";"), ("less", "<"), ("equal", "="), ("greater", ">"), ("question", "?"), ("at", "@"), ("bracketleft", "["),
        ("backslash", "\\"), ("bracketright", "]"), ("asciicircum", "^"), ("underscore", "_"), ("grave", "`"), ("braceleft", "{"),
        ("bar", "|"), ("braceright", "}"), ("asciitilde", "~"), ("quotedblleft", "“"), ("quotedblright", "”"), ("quotesinglbase", "‚"),
        ("quotedblbase", "„"), ("endash", "–"), ("emdash", "—"), ("bullet", "•"), ("ellipsis", "…"), ("dagger", "†"), ("daggerdbl", "‡"),
        ("fi", "ﬁ"), ("fl", "ﬂ"), ("ff", "ff"), ("ffi", "ffi"), ("ffl", "ffl"), ("section", "§"), ("paragraph", "¶"), ("copyright", "©"),
        ("registered", "®"), ("trademark", "™"), ("degree", "°"), ("plusminus", "±"), ("multiply", "×"), ("divide", "÷"), ("minus", "−"),
        ("Euro", "€"), ("sterling", "£"), ("yen", "¥"), ("cent", "¢"), ("currency", "¤"), ("guillemotleft", "«"), ("guillemotright", "»"),
        ("guilsinglleft", "‹"), ("guilsinglright", "›"), ("exclamdown", "¡"), ("questiondown", "¿"), ("germandbls", "ß"), ("AE", "Æ"),
        ("ae", "æ"), ("OE", "Œ"), ("oe", "œ"), ("Oslash", "Ø"), ("oslash", "ø"), ("dotlessi", "ı"), ("Lslash", "Ł"), ("lslash", "ł"),
        ("Eth", "Ð"), ("eth", "ð"), ("Thorn", "Þ"), ("thorn", "þ"), ("nbspace", "\u{a0}"), ("periodcentered", "·"), ("middot", "·"),
        ("onehalf", "½"), ("onequarter", "¼"), ("threequarters", "¾"), ("mu", "µ"), ("ordfeminine", "ª"), ("ordmasculine", "º"),
        ("perthousand", "‰"), ("florin", "ƒ"), ("fraction", "⁄"), ("brokenbar", "¦"), ("logicalnot", "¬"), ("macron", "¯"),
        ("dieresis", "¨"), ("acute", "´"), ("cedilla", "¸"), ("circumflex", "ˆ"), ("tilde", "˜"), ("caron", "ˇ"), ("ring", "˚"),
        ("twosuperior", "²"), ("threesuperior", "³"), ("onesuperior", "¹"), ("uni00A0", "\u{a0}"), ("arrowright", "→"), ("arrowleft", "←"),
        ("checkmark", "✓"), ("square", "■"), ("H22073", "□"), ("H18533", "●"), ("lozenge", "◊"), ("notequal", "≠"), ("lessequal", "≤"),
        ("greaterequal", "≥"), ("infinity", "∞"), ("summation", "∑"), ("product", "∏"), ("radical", "√"), ("integral", "∫"),
        ("approxequal", "≈"), ("partialdiff", "∂"), ("Delta", "∆"), ("Omega", "Ω"), ("pi", "π"),
    ];
    if let Some((_, v)) = NAMES.iter().find(|(k, _)| *k == base) {
        return Some((*v).to_string());
    }
    // Accented letters: Aacute, egrave, ...
    const ACCENTS: &[(&str, char)] = &[("acute", '\u{301}'), ("grave", '\u{300}'), ("circumflex", '\u{302}'), ("dieresis", '\u{308}'), ("tilde", '\u{303}'), ("ring", '\u{30A}'), ("cedilla", '\u{327}'), ("caron", '\u{30C}'), ("macron", '\u{304}'), ("breve", '\u{306}'), ("ogonek", '\u{328}'), ("dotaccent", '\u{307}'), ("hungarumlaut", '\u{30B}')];
    for (suffix, mark) in ACCENTS {
        if let Some(letter) = base.strip_suffix(suffix)
            && letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()) {
                let s: String = [letter.chars().next()?, *mark].iter().collect();
                return Some(compose(&s));
            }
    }
    None
}

/// Compose a letter + combining mark into one character where Latin-1/Latin Extended-A has one.
fn compose(s: &str) -> String {
    const TABLE: &[(&str, char)] = &[
        ("A\u{301}", 'Á'), ("A\u{300}", 'À'), ("A\u{302}", 'Â'), ("A\u{308}", 'Ä'), ("A\u{303}", 'Ã'), ("A\u{30A}", 'Å'),
        ("a\u{301}", 'á'), ("a\u{300}", 'à'), ("a\u{302}", 'â'), ("a\u{308}", 'ä'), ("a\u{303}", 'ã'), ("a\u{30A}", 'å'),
        ("C\u{327}", 'Ç'), ("c\u{327}", 'ç'), ("C\u{30C}", 'Č'), ("c\u{30C}", 'č'),
        ("E\u{301}", 'É'), ("E\u{300}", 'È'), ("E\u{302}", 'Ê'), ("E\u{308}", 'Ë'), ("e\u{301}", 'é'), ("e\u{300}", 'è'), ("e\u{302}", 'ê'), ("e\u{308}", 'ë'),
        ("I\u{301}", 'Í'), ("I\u{300}", 'Ì'), ("I\u{302}", 'Î'), ("I\u{308}", 'Ï'), ("i\u{301}", 'í'), ("i\u{300}", 'ì'), ("i\u{302}", 'î'), ("i\u{308}", 'ï'),
        ("N\u{303}", 'Ñ'), ("n\u{303}", 'ñ'),
        ("O\u{301}", 'Ó'), ("O\u{300}", 'Ò'), ("O\u{302}", 'Ô'), ("O\u{308}", 'Ö'), ("O\u{303}", 'Õ'), ("o\u{301}", 'ó'), ("o\u{300}", 'ò'), ("o\u{302}", 'ô'), ("o\u{308}", 'ö'), ("o\u{303}", 'õ'),
        ("U\u{301}", 'Ú'), ("U\u{300}", 'Ù'), ("U\u{302}", 'Û'), ("U\u{308}", 'Ü'), ("u\u{301}", 'ú'), ("u\u{300}", 'ù'), ("u\u{302}", 'û'), ("u\u{308}", 'ü'),
        ("Y\u{301}", 'Ý'), ("y\u{301}", 'ý'), ("y\u{308}", 'ÿ'), ("Y\u{308}", 'Ÿ'),
        ("S\u{30C}", 'Š'), ("s\u{30C}", 'š'), ("Z\u{30C}", 'Ž'), ("z\u{30C}", 'ž'), ("R\u{30C}", 'Ř'), ("r\u{30C}", 'ř'), ("E\u{30C}", 'Ě'), ("e\u{30C}", 'ě'),
    ];
    TABLE.iter().find(|(k, _)| *k == s).map(|(_, c)| c.to_string()).unwrap_or_else(|| s.to_string())
}

/// Widths (per 1000) of the standard fonts for codes 32..=126, used when a file leaves them out.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];
const TIMES: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444, 921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500, 333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
];

#[derive(Clone, Debug, Default)]
pub struct Font {
    pub name: String,
    /// Codes are two bytes (Type0 fonts with a two-byte CMap).
    two_byte: bool,
    /// Code space ranges from an embedded CMap: (bytes, lo, hi).
    spaces: Vec<(usize, u32, u32)>,
    to_unicode: HashMap<u32, String>,
    simple: Vec<Option<String>>,
    widths: HashMap<u32, f64>,
    default_width: f64,
    std_widths: Option<&'static [u16; 95]>,
    pub type3: Option<[f64; 6]>,
    /// The embedded TrueType program, when there is one: which glyphs have outlines.
    program: Option<Program>,
    /// A Type 1 subset's /CharSet: the characters its glyph names stand for.
    charset: Option<std::collections::HashSet<String>>,
}

#[derive(Clone, Debug)]
enum GidMap {
    /// Code = CID = glyph id.
    Identity,
    Table(Vec<u16>),
    /// A simple font's code through the program's own cmap; `true` for a (3,0) symbol cmap.
    Cmap(std::collections::HashMap<u32, u16>, bool),
    /// Through the program's Unicode cmap.
    Unicode(std::collections::HashMap<u32, u16>),
}

#[derive(Clone, Debug)]
struct Program {
    drawn: Vec<bool>,
    map: GidMap,
}

pub struct Glyph {
    pub text: String,
    /// Advance in text space units per unit font size (i.e. width / 1000 for normal fonts).
    pub advance: f64,
    /// Single-byte code 32, which word spacing applies to.
    pub word_space: bool,
}

impl Font {
    /// For text whose font can't be found (orphaned content): read bytes as Latin text.
    pub fn fallback(name: &str) -> Font {
        Font { name: name.to_string(), default_width: 500.0, std_widths: Some(&HELVETICA), simple: (0..=255u8).map(|c| winansi(c).map(String::from)).collect(), ..Default::default() }
    }

    pub fn load(pdf: &Pdf, rev: usize, d: &Dict) -> Font {
        let mut f = Font::load_inner(pdf, rev, d);
        if f.program.is_some() && !f.codes().iter().any(|&c| f.drawn(c) == Some(true)) {
            // The program's glyph map doesn't fit how the document uses it: don't trust it.
            f.program = None;
        }
        f
    }

    fn load_inner(pdf: &Pdf, rev: usize, d: &Dict) -> Font {
        let sub = d.name("Subtype").unwrap_or(b"");
        let base = d.name("BaseFont").map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let mut f = Font { name: base.clone(), default_width: 500.0, ..Default::default() };
        if let Some(tu) = pdf.dict_get(rev, d, "ToUnicode")
            && let Some(s) = tu.as_stream() {
                let data = pdf.decode(s);
                f.parse_cmap(data.bytes(), true);
            }
        if sub == b"Type0" {
            f.two_byte = true;
            if let Some(enc) = pdf.dict_get(rev, d, "Encoding")
                && let Some(s) = enc.as_stream() {
                    let data = pdf.decode(s);
                    f.parse_cmap(data.bytes(), false);
                }
            let desc = pdf.dict_get(rev, d, "DescendantFonts").and_then(|a| a.as_array().and_then(|a| a.first().cloned())).and_then(|o| pdf.resolve(rev, &o));
            if let Some(desc) = desc.as_ref().and_then(|o| o.as_dict()) {
                f.default_width = desc.get("DW").and_then(Obj::as_f64).unwrap_or(1000.0);
                if let Some(w) = pdf.dict_get(rev, desc, "W")
                    && let Some(a) = w.as_array() {
                        f.parse_cid_widths(pdf, rev, a);
                    }
                let identity = matches!(d.name("Encoding"), Some(b"Identity-H") | Some(b"Identity-V"));
                if identity
                    && let Some(tt) = truetype(pdf, rev, desc) {
                        let map = match pdf.dict_get(rev, desc, "CIDToGIDMap") {
                            Some(m) if m.as_stream().is_some() => {
                                let b = pdf.decode(m.as_stream().unwrap());
                                GidMap::Table(b.bytes().chunks(2).map(|c| if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { 0 }).collect())
                            }
                            _ => GidMap::Identity,
                        };
                        f.program = Some(Program { drawn: tt.drawn, map });
                    }
            }
            return f;
        }
        if sub == b"Type3" {
            let m: Vec<f64> = d.get("FontMatrix").and_then(Obj::as_array).map(|a| a.iter().filter_map(Obj::as_f64).collect()).unwrap_or_default();
            if m.len() == 6 {
                f.type3 = Some([m[0], m[1], m[2], m[3], m[4], m[5]]);
            }
        }
        // Simple font: one byte per code, whatever the ToUnicode map's code space claims.
        f.two_byte = false;
        f.spaces.clear();
        let lower = base.to_ascii_lowercase();
        let symbolic = lower.contains("symbol") || lower.contains("dingbat");
        let mut table: Vec<Option<String>> = (0..=255u8).map(|c| winansi(c).map(String::from)).collect();
        let enc = pdf.dict_get(rev, d, "Encoding");
        let base_enc = enc.as_ref().and_then(|e| match &**e {
            Obj::Name(n) => Some(n.clone()),
            Obj::Dict(ed) => ed.name("BaseEncoding").map(|n| n.to_vec()),
            _ => None,
        });
        match base_enc.as_deref() {
            Some(b"MacRomanEncoding") => table = (0..=255u8).map(|c| macroman(c).map(String::from)).collect(),
            Some(b"StandardEncoding") => table = (0..=255u8).map(|c| standard(c).map(String::from)).collect(),
            Some(b"WinAnsiEncoding") => {}
            _ if symbolic => table = vec![None; 256],
            _ if sub == b"Type1" && enc.is_none() => table = (0..=255u8).map(|c| standard(c).map(String::from)).collect(),
            _ => {}
        }
        if let Some(diffs) = enc.as_ref().and_then(|e| e.as_dict()).and_then(|ed| ed.get("Differences")).and_then(|x| pdf.resolve(rev, x))
            && let Some(a) = diffs.as_array() {
                let mut code = 0usize;
                for item in a {
                    match item {
                        Obj::Int(i) => code = (*i).clamp(0, 255) as usize,
                        Obj::Name(n) => {
                            if code < 256 {
                                table[code] = glyph_name(&String::from_utf8_lossy(n));
                            }
                            code += 1;
                        }
                        _ => {}
                    }
                }
            }
        f.simple = table;
        let first = d.int("FirstChar").unwrap_or(0);
        if let Some(w) = pdf.dict_get(rev, d, "Widths")
            && let Some(a) = w.as_array() {
                for (i, x) in a.iter().enumerate() {
                    if let Some(v) = pdf.resolve(rev, x).and_then(|o| o.as_f64()) {
                        f.widths.insert((first + i as i64) as u32, v);
                    }
                }
            }
        if let Some(fd) = pdf.dict_get(rev, d, "FontDescriptor")
            && let Some(mw) = fd.as_dict().and_then(|x| x.get("MissingWidth")).and_then(Obj::as_f64)
                && mw > 0.0 {
                    f.default_width = mw;
                }
        if sub == b"TrueType"
            && let Some(tt) = truetype(pdf, rev, d) {
                let pick = |p: u16, e: u16| tt.cmaps.iter().find(|(k, _)| *k == (p, e)).map(|(_, m)| m.clone());
                // The order PDF readers use: Unicode first, then the symbol table, then Mac.
                let map = if let Some(m) = pick(3, 1) {
                    Some(GidMap::Unicode(m))
                } else if let Some(m) = pick(3, 0) {
                    Some(GidMap::Cmap(m, true))
                } else {
                    pick(1, 0).map(|m| GidMap::Cmap(m, false))
                };
                if let Some(map) = map {
                    f.program = Some(Program { drawn: tt.drawn, map });
                }
            }
        if let Some(fd) = pdf.dict_get(rev, d, "FontDescriptor")
            && let Some(cs) = fd.as_dict().and_then(|x| x.get("CharSet")).and_then(|x| pdf.resolve(rev, x))
            && let Obj::Str(b) = &*cs {
                let names = String::from_utf8_lossy(b);
                f.charset = Some(names.split('/').filter_map(|n| glyph_name(n.trim())).collect());
            }
        if f.widths.is_empty() {
            let core = lower.split('+').next_back().unwrap_or(&lower).to_string();
            if core.contains("courier") {
                f.default_width = 600.0;
            } else if core.contains("times") {
                f.std_widths = Some(&TIMES);
            } else if core.contains("bold") {
                f.std_widths = Some(&HELVETICA_BOLD);
            } else {
                f.std_widths = Some(&HELVETICA);
            }
        }
        f
    }

    /// The font's name carries a subset tag (ABCDEF+Name): only the glyphs used were embedded.
    pub fn is_subset(&self) -> bool {
        let b = self.name.as_bytes();
        b.len() > 7 && b[6] == b'+' && b[..6].iter().all(u8::is_ascii_uppercase)
    }

    /// The name without the subset tag.
    pub fn family(&self) -> String {
        if self.is_subset() { self.name[7..].to_string() } else { self.name.clone() }
    }

    fn unicode_of(&self, code: u32) -> Option<String> {
        self.to_unicode.get(&code).cloned().or_else(|| if code < 256 && !self.two_byte { self.simple.get(code as usize).cloned().flatten() } else { None }).filter(|t| !t.is_empty() && t != "\u{FFFD}")
    }

    /// Does the embedded program have an outline for this code? None when it can't tell.
    fn drawn(&self, code: u32) -> Option<bool> {
        let p = self.program.as_ref()?;
        let gid = match &p.map {
            GidMap::Identity => Some(code as u16),
            GidMap::Table(t) => t.get(code as usize).copied(),
            GidMap::Cmap(m, sym) => {
                if *sym {
                    m.get(&code).or_else(|| m.get(&(0xF000 | code))).or_else(|| m.get(&(0xF100 | code))).or_else(|| m.get(&(0xF200 | code))).copied()
                } else {
                    // A Mac Roman cmap: go through the character, not the code (the PDF's own
                    // encoding is usually WinAnsi, where the same code is another letter).
                    match self.unicode_of(code) {
                        Some(t) if code >= 128 => (0..=255u8).find(|&b| macroman(b).map(String::from).as_deref() == Some(t.as_str())).and_then(|b| m.get(&(b as u32))).copied(),
                        _ => m.get(&code).copied(),
                    }
                }
            }
            GidMap::Unicode(m) => {
                let t = self.unicode_of(code)?;
                let mut cs = t.chars();
                let (Some(c), None) = (cs.next(), cs.next()) else { return None };
                m.get(&(c as u32)).copied()
            }
        };
        Some(match gid {
            Some(0) | None => false,
            Some(g) => p.drawn.get(g as usize).copied().unwrap_or(false),
        })
    }

    fn width_of(&self, code: u32) -> f64 {
        let w = self.widths.get(&code).copied().or_else(|| {
            let t = self.std_widths?;
            (32..=126).contains(&code).then(|| t[(code - 32) as usize] as f64)
        });
        let w = w.unwrap_or(self.default_width);
        match self.type3 {
            Some(m) => w * m[0] * 1000.0,
            None => w,
        }
    }

    fn codes(&self) -> Vec<u32> {
        let mut c: std::collections::BTreeSet<u32> = self.to_unicode.keys().copied().collect();
        c.extend(self.widths.keys().copied());
        if !self.two_byte {
            c.extend((0..256u32).filter(|&i| self.simple.get(i as usize).is_some_and(|x| x.is_some())));
        }
        c.into_iter().collect()
    }

    /// Whether `carried` comes from the embedded program or its declared character set, rather
    /// than from tables that may list more than was embedded.
    pub fn carried_is_proven(&self) -> bool {
        self.program.is_some() || self.charset.is_some()
    }

    /// The characters this font can draw, as far as the file shows, with their advance widths
    /// (in thousandths of the font size). For a subset font: what the document used when the
    /// font was embedded.
    pub fn carried(&self) -> Vec<(String, f64)> {
        let mut out: Vec<(String, f64)> = Vec::new();
        for code in self.codes() {
            let Some(t) = self.unicode_of(code) else { continue };
            if self.widths.is_empty() && !(32..=126).contains(&code) && !self.two_byte {
                // A standard font with no width table: only ASCII widths are known.
                continue;
            }
            let w = self.width_of(code);
            if !self.two_byte && self.widths.get(&code) == Some(&0.0) && t != " " {
                // A zero width in a simple font's table: a code the subset left out.
                continue;
            }
            let ok = match self.drawn(code) {
                Some(d) => d || t == " ",
                None if self.charset.is_some() => self.charset.as_ref().is_some_and(|c| c.contains(&t)) || t == " ",
                None => {
                    let listed = if self.two_byte { self.widths.contains_key(&code) || self.to_unicode.contains_key(&code) } else { true };
                    let wide = self.widths.get(&code).is_none_or(|w| *w > 0.0);
                    if self.is_subset() { self.to_unicode.contains_key(&code) && listed && wide } else { listed && wide }
                }
            };
            if ok && !out.iter().any(|(x, _)| *x == t) {
                out.push((t, w));
            }
        }
        out
    }

    fn parse_cid_widths(&mut self, pdf: &Pdf, rev: usize, a: &[Obj]) {
        let mut i = 0;
        while i < a.len() {
            let Some(c0) = a[i].as_int() else { break };
            match a.get(i + 1).and_then(|o| pdf.resolve(rev, o)) {
                Some(arr) if arr.as_array().is_some() => {
                    for (k, w) in arr.as_array().unwrap().iter().enumerate() {
                        if let Some(w) = w.as_f64() {
                            self.widths.insert(c0 as u32 + k as u32, w);
                        }
                    }
                    i += 2;
                }
                Some(c1) => {
                    let (Some(c1), Some(w)) = (c1.as_int(), a.get(i + 2).and_then(Obj::as_f64)) else { break };
                    for c in c0..=c1.min(c0 + 65535) {
                        self.widths.insert(c as u32, w);
                    }
                    i += 3;
                }
                None => break,
            }
        }
    }

    /// bfchar/bfrange (ToUnicode) or codespacerange (encoding CMaps).
    fn parse_cmap(&mut self, data: &[u8], unicode: bool) {
        let mut lx = Lexer::new(data, 0);
        let mut ops: Vec<Obj> = Vec::new();
        let code = |b: &[u8]| -> u32 { b.iter().fold(0u32, |a, &x| a << 8 | x as u32) };
        let utf16 = |b: &[u8]| -> String {
            let u: Vec<u16> = b.chunks(2).map(|c| if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { c[0] as u16 }).collect();
            String::from_utf16_lossy(&u)
        };
        let mut mode = "";
        while let Some(t) = lx.token() {
            match t {
                Tok::Op(op) => {
                    match op.as_slice() {
                        b"begincodespacerange" => mode = "space",
                        b"beginbfchar" => mode = "char",
                        b"beginbfrange" => mode = "range",
                        b"endcodespacerange" => {
                            for p in ops.chunks(2) {
                                if let [Obj::Str(lo), Obj::Str(hi)] = p {
                                    self.spaces.push((lo.len(), code(lo), code(hi)));
                                }
                            }
                            mode = "";
                        }
                        b"endbfchar" if unicode => {
                            for p in ops.chunks(2) {
                                if let [Obj::Str(src), dst] = p {
                                    let s = match dst {
                                        Obj::Str(d) => utf16(d),
                                        Obj::Name(n) => glyph_name(&String::from_utf8_lossy(n)).unwrap_or_default(),
                                        _ => continue,
                                    };
                                    self.note_width(src.len());
                                    self.to_unicode.insert(code(src), s);
                                }
                            }
                            mode = "";
                        }
                        b"endbfrange" if unicode => {
                            for p in ops.chunks(3) {
                                if let [Obj::Str(lo), Obj::Str(hi), dst] = p {
                                    self.note_width(lo.len());
                                    let (lo, hi) = (code(lo), code(hi));
                                    if hi < lo || hi - lo > 65535 {
                                        continue;
                                    }
                                    match dst {
                                        Obj::Str(d) => {
                                            let mut u: Vec<u16> = d.chunks(2).map(|c| if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { c[0] as u16 }).collect();
                                            for c in lo..=hi {
                                                self.to_unicode.insert(c, String::from_utf16_lossy(&u));
                                                if let Some(l) = u.last_mut() {
                                                    *l = l.wrapping_add(1);
                                                }
                                            }
                                        }
                                        Obj::Array(a) => {
                                            for (k, d) in a.iter().enumerate() {
                                                if let Obj::Str(d) = d {
                                                    self.to_unicode.insert(lo + k as u32, utf16(d));
                                                }
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            mode = "";
                        }
                        _ => {}
                    }
                    ops.clear();
                }
                Tok::Obj(o) => {
                    if !mode.is_empty() {
                        ops.push(o);
                    }
                }
            }
        }
    }

    fn note_width(&mut self, bytes: usize) {
        if bytes == 2 && self.spaces.is_empty() && self.simple.is_empty() {
            self.two_byte = true;
        }
    }

    fn code_len(&self, b: &[u8]) -> usize {
        if !self.spaces.is_empty() {
            for n in 1..=4usize {
                if b.len() < n {
                    break;
                }
                let c = b[..n].iter().fold(0u32, |a, &x| a << 8 | x as u32);
                if self.spaces.iter().any(|(len, lo, hi)| *len == n && c >= *lo && c <= *hi) {
                    return n;
                }
            }
        }
        if self.two_byte { 2.min(b.len()) } else { 1 }
    }

    pub fn glyphs(&self, b: &[u8]) -> Vec<Glyph> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < b.len() {
            let n = self.code_len(&b[i..]).max(1);
            let code = b[i..(i + n).min(b.len())].iter().fold(0u32, |a, &x| a << 8 | x as u32);
            i += n;
            let text = self
                .to_unicode
                .get(&code)
                .cloned()
                .or_else(|| if n == 1 { self.simple.get(code as usize).cloned().flatten() } else { None })
                .or_else(|| if n == 1 && self.simple.is_empty() && (32..127).contains(&code) { Some((code as u8 as char).to_string()) } else { None })
                .unwrap_or_else(|| if n == 1 && (32..127).contains(&code) && self.to_unicode.is_empty() { (code as u8 as char).to_string() } else { "\u{FFFD}".into() });
            let w = self.widths.get(&code).copied().or_else(|| {
                let t = self.std_widths?;
                (32..=126).contains(&code).then(|| t[(code - 32) as usize] as f64)
            });
            let w = w.unwrap_or(self.default_width);
            let advance = match self.type3 {
                Some(m) => w * m[0],
                None => w / 1000.0,
            };
            out.push(Glyph { text, advance, word_space: n == 1 && code == 32 });
        }
        out
    }
}

/// The TrueType program in a font descriptor (FontFile2) of this font dictionary.
fn truetype(pdf: &Pdf, rev: usize, d: &Dict) -> Option<crate::sfnt::TrueType> {
    let fd = pdf.dict_get(rev, d, "FontDescriptor")?;
    let ff = pdf.dict_get(rev, fd.as_dict()?, "FontFile2")?;
    let data = pdf.decode(ff.as_stream()?);
    crate::sfnt::parse(data.bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(glyph_name("eacute").as_deref(), Some("é"));
        assert_eq!(glyph_name("uni0041").as_deref(), Some("A"));
        assert_eq!(glyph_name("f_i").as_deref(), Some("fi"));
        assert_eq!(glyph_name("a.sc").as_deref(), Some("a"));
        assert_eq!(glyph_name("quoteright").as_deref(), Some("’"));
    }

    #[test]
    fn strings() {
        assert_eq!(pdf_string(b"\xfe\xff\x00H\x00i"), "Hi");
        assert_eq!(pdf_string(b"caf\xe9"), "café");
    }

    #[test]
    fn tounicode_ranges() {
        let mut f = Font::default();
        f.parse_cmap(b"1 begincodespacerange <0000> <FFFF> endcodespacerange 2 beginbfchar <0003> <0020> <0011> <0041> endbfchar 1 beginbfrange <0020> <0022> <0061> endbfrange", true);
        let g = f.glyphs(&[0, 0x11, 0, 3, 0, 0x21]);
        let s: String = g.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(s, "A b");
    }
}
