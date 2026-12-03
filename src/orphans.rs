//! Objects still in the file that the document no longer uses: replaced page content, removed
//! images, deleted pages and annotations. Viewers never show them; the bytes are still there.

use crate::content::Interp;
use crate::doc::{Entry, Pdf};
use crate::filters::Decoded;
use crate::layout;
use crate::obj::{Dict, Obj};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// Listed in the current cross-reference, but nothing in the document refers to it.
    Unreferenced,
    /// Not listed in any revision's cross-reference at all.
    Unlisted,
}

#[derive(Clone, Debug, Serialize)]
pub struct Orphan {
    pub num: u32,
    pub why: Why,
    pub what: String,
    pub bytes: usize,
    /// Text recovered from it, if it draws text.
    pub text: Vec<String>,
    /// For images: the encoded data and its format, for extraction.
    #[serde(skip)]
    pub image: Option<(Vec<u8>, String, i64, i64, i64)>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

pub fn find(pdf: &Pdf) -> Vec<Orphan> {
    let r = pdf.last();
    let reach = pdf.reachable(r);
    let fin = &pdf.revs[r].map;
    let mut listed: HashSet<Entry> = HashSet::new();
    for rev in &pdf.revs {
        listed.extend(rev.map.values().copied());
    }
    // Resources to read orphaned content with: the first page's, which usually share font names.
    let res = pdf.pages(r).first().and_then(|(_, d)| pdf.dict_get(r, d, "Resources")).and_then(|x| x.as_dict().cloned()).unwrap_or_default();
    // A linearized file's hint tables are found by byte offset (/H), never by reference.
    let mut hints: HashSet<usize> = HashSet::new();
    if let Some(first) = pdf.bodies.iter().find(|b| b.packed.is_none())
        && let Some(lin) = pdf.raw_at(first.start)
            && let Some(d) = lin.obj.as_dict().filter(|d| d.has("Linearized")) {
                for h in d.get("H").and_then(Obj::as_array).unwrap_or(&[]).iter().step_by(2).filter_map(Obj::as_int) {
                    hints.insert(h as usize);
                }
            }
    let mut out = Vec::new();
    let mut done = HashSet::new();
    for b in &pdf.bodies {
        let entry = match b.packed {
            Some((stm, idx)) => Entry::In(stm, idx),
            None => Entry::At(b.start, b.generation),
        };
        if b.num == 0 || hints.contains(&b.start) || !done.insert(entry) {
            continue;
        }
        let why = if fin.get(&b.num) == Some(&entry) {
            if reach.contains(&b.num) {
                continue;
            }
            Why::Unreferenced
        } else if !listed.contains(&entry) && !listed.iter().any(|e| matches!(e, Entry::At(o, _) if *o == b.start)) {
            Why::Unlisted
        } else {
            continue; // an earlier version of something: covered by the revision history
        };
        let obj = match b.packed {
            Some((_, idx)) => {
                let host = pdf.raw_at(pdf.bodies[b.host].start);
                host.and_then(|h| h.obj.as_stream().map(crate::doc::parse_objstm)).and_then(|m| m.get(idx as usize).map(|x| x.1.clone()))
            }
            None => pdf.raw_at(b.start).map(|i| i.obj),
        };
        let Some(obj) = obj else { continue };
        if let Some(o) = describe(pdf, r, b.num, obj, why, &res) {
            out.push(o);
        }
    }
    out
}

fn describe(pdf: &Pdf, r: usize, num: u32, obj: Obj, why: Why, res: &Dict) -> Option<Orphan> {
    let mut o = Orphan { num, why, what: String::new(), bytes: 0, text: Vec::new(), image: None, raw: Vec::new() };
    match &obj {
        Obj::Stream(s) => {
            let d = &s.dict;
            o.bytes = s.raw.len();
            if d.is_type("XRef") || d.is_type("ObjStm") {
                return None;
            }
            let dec = pdf.decode(s);
            if d.name("Subtype") == Some(b"Image") {
                let (w, h) = (d.int("Width").unwrap_or(0), d.int("Height").unwrap_or(0));
                o.what = format!("an image, {w}×{h}");
                let (bytes, fmt) = match &dec {
                    Decoded::Image(b, f) => (b.clone(), f.clone()),
                    Decoded::Data(b) | Decoded::Partial(b, _) => (b.clone(), "raw".to_string()),
                };
                let comps = match d.get("ColorSpace") {
                    Some(Obj::Name(n)) if n == b"DeviceGray" => 1,
                    Some(Obj::Name(n)) if n == b"DeviceCMYK" => 4,
                    _ => 3,
                };
                o.image = Some((bytes, fmt, w, h, comps));
            } else if d.is_type("Metadata") || d.name("Subtype") == Some(b"XML") {
                let x = crate::meta::parse_xmp(dec.bytes());
                let tool = x.fields.get("xmp:CreatorTool").cloned().unwrap_or_default();
                o.what = format!("old XMP metadata{}", if tool.is_empty() { String::new() } else { format!(" ({tool})") });
                o.text = x.fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
            } else if d.has("Length1") || d.has("Length2") || matches!(d.name("Subtype"), Some(b"Type1C") | Some(b"CIDFontType0C") | Some(b"OpenType")) {
                o.what = "an embedded font program".into();
            } else if d.has("N") && d.has("Alternate") {
                o.what = "a colour profile".into();
            } else {
                let data = dec.bytes();
                let looks_content = data.windows(2).any(|w| w == b"Tj" || w == b"TJ") || (data.windows(2).any(|w| w == b"BT") && data.windows(2).any(|w| w == b"ET"));
                if looks_content || d.name("Subtype") == Some(b"Form") {
                    let fres = pdf.dict_get(r, d, "Resources").and_then(|x| x.as_dict().cloned()).unwrap_or_else(|| res.clone());
                    let page = Interp::new(pdf, r).run_stream(data, &fres);
                    o.text = layout::page_text(&page, &|_| true);
                    o.what = if d.name("Subtype") == Some(b"Form") { "a drawing (form XObject)".into() } else { "page content".into() };
                    if o.text.is_empty() && !looks_content {
                        o.what = "a drawing with no text".into();
                    }
                } else {
                    o.what = format!("a data stream ({} bytes decoded)", data.len());
                    o.raw = data.to_vec();
                }
            }
        }
        Obj::Dict(d) => {
            o.bytes = obj.to_string().len();
            if d.has("Linearized") {
                return None;
            }
            if d.is_type("Page") {
                o.what = "a page".into();
                let p = crate::hidden::scan_page(pdf, r, 0, d);
                o.text = p.all_lines;
            } else if d.is_type("Annot") || d.has("Subtype") && d.has("Rect") {
                let sub = String::from_utf8_lossy(d.name("Subtype").unwrap_or(b"?")).into_owned();
                o.what = format!("a {sub} annotation");
                for k in ["T", "Contents"] {
                    if let Some(s) = d.get(k).and_then(|v| pdf.resolve(r, v)).and_then(|v| v.as_str().map(crate::text::pdf_string))
                        && !s.is_empty() {
                            o.text.push(format!("{}: {s}", if k == "T" { "author" } else { "text" }));
                        }
                }
            } else if d.is_type("Font") {
                o.what = format!("a font ({})", String::from_utf8_lossy(d.name("BaseFont").unwrap_or(b"?")));
            } else if d.has("Producer") || d.has("CreationDate") || d.has("ModDate") || d.has("Author") {
                o.what = "an old document-info dictionary".into();
                for (k, v) in &d.0 {
                    if let Some(s) = v.as_str() {
                        o.text.push(format!("{}: {}", String::from_utf8_lossy(k), crate::text::pdf_string(s)));
                    }
                }
            } else {
                let t = d.name("Type").map(|t| String::from_utf8_lossy(t).into_owned());
                o.what = match t {
                    Some(t) => format!("a {t} dictionary"),
                    None => "a dictionary".into(),
                };
            }
        }
        other => {
            o.bytes = other.to_string().len();
            if matches!(other, Obj::Int(_) | Obj::Real(_) | Obj::Null) {
                return None; // stray lengths and the like
            }
            o.what = match other {
                Obj::Str(s) => {
                    o.text.push(crate::text::pdf_string(s));
                    "a string".into()
                }
                Obj::Array(_) => "an array".into(),
                _ => "a value".into(),
            };
        }
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaced_content_is_found_and_read() {
        let p = Pdf::parse(std::fs::read(format!("{}/tests/fixtures/orphan.pdf", env!("CARGO_MANIFEST_DIR"))).unwrap());
        let o = find(&p);
        assert_eq!(o.len(), 1, "{o:#?}");
        assert_eq!(o[0].why, Why::Unreferenced);
        assert!(o[0].text.iter().any(|l| l.contains("Preliminary figure: 12,400 cases")), "{:?}", o[0].text);
    }

    #[test]
    fn clean_files_have_no_orphans() {
        for f in ["blackbox.pdf", "objstm.pdf", "linearized.pdf", "hidden.pdf"] {
            let p = Pdf::parse(std::fs::read(format!("{}/tests/fixtures/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap());
            let o = find(&p);
            assert!(o.is_empty(), "{f}: {o:#?}");
        }
    }
}
