//! Traces: metadata, editing history, people, software, comments, attachments, scripts, form
//! values, links, and the photos' own EXIF (camera, time, GPS).

use crate::content::rect_of;
use crate::doc::Pdf;
use crate::filters::Decoded;
use crate::obj::{Dict, Obj};
use crate::text::pdf_string;
use chrono::{DateTime, FixedOffset, NaiveDate, TimeZone};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

pub fn info_map(pdf: &Pdf, rev: usize) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if let Some(info) = pdf.info(rev)
        && let Some(d) = info.as_dict() {
            for (k, v) in &d.0 {
                let v = pdf.resolve(rev, v);
                let s = match v.as_deref() {
                    Some(Obj::Null) | None => continue,
                    Some(Obj::Str(s)) => pdf_string(s),
                    Some(Obj::Name(n)) => String::from_utf8_lossy(n).into_owned(),
                    Some(o) => o.to_string(),
                };
                let s = s.trim_end_matches('\0').to_string();
                if !s.is_empty() {
                    m.insert(String::from_utf8_lossy(k).into_owned(), s);
                }
            }
        }
    m
}

/// `D:YYYYMMDDHHmmSSOHH'mm'`, any suffix optional.
pub fn pdf_date(s: &str) -> Option<DateTime<FixedOffset>> {
    let s = s.trim().trim_start_matches("D:");
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() < 4 {
        return None;
    }
    let num = |a: usize, b: usize, d: u32| -> u32 { digits.get(a..b).and_then(|x| x.parse().ok()).unwrap_or(d) };
    let y: i32 = digits[..4].parse().ok()?;
    let date = NaiveDate::from_ymd_opt(y, num(4, 6, 1), num(6, 8, 1))?;
    let t = date.and_hms_opt(num(8, 10, 0), num(10, 12, 0), num(12, 14, 0).min(59))?;
    let rest = &s[digits.len()..];
    let off = match rest.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let r: String = rest[1..].chars().filter(|c| c.is_ascii_digit()).collect();
            let h: i32 = r.get(0..2).and_then(|x| x.parse().ok()).unwrap_or(0);
            let m: i32 = r.get(2..4).and_then(|x| x.parse().ok()).unwrap_or(0);
            let secs = (h * 3600 + m * 60) * if sign == '-' { -1 } else { 1 };
            FixedOffset::east_opt(secs)?
        }
        _ => FixedOffset::east_opt(0)?,
    };
    off.from_local_datetime(&t).single()
}

/// ISO 8601 as used in XMP; a date alone or a time without a zone is taken as UTC.
pub fn iso_date(s: &str) -> Option<DateTime<FixedOffset>> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Some(t);
    }
    for f in ["%Y-%m-%dT%H:%M:%S%.f%:z", "%Y-%m-%dT%H:%M%:z"] {
        if let Ok(t) = DateTime::parse_from_str(s, f) {
            return Some(t);
        }
    }
    let utc = FixedOffset::east_opt(0)?;
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s.trim_end_matches('Z'), f) {
            return utc.from_local_datetime(&t).single();
        }
    }
    let d = NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()?;
    utc.from_local_datetime(&d.and_hms_opt(0, 0, 0)?).single()
}

/// EXIF "YYYY:MM:DD HH:MM:SS" (no zone; shown as written).
fn exif_date(s: &str) -> Option<DateTime<FixedOffset>> {
    let t = chrono::NaiveDateTime::parse_from_str(s.trim().trim_end_matches('\0'), "%Y:%m:%d %H:%M:%S").ok()?;
    FixedOffset::east_opt(0)?.from_local_datetime(&t).single()
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub when: DateTime<FixedOffset>,
    /// The source gave no time zone.
    pub zoneless: bool,
    pub what: String,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Xmp {
    pub fields: BTreeMap<String, String>,
    /// (when, action, software, changed)
    pub history: Vec<(String, String, String, String)>,
    pub raw_len: usize,
}

pub fn xmp(pdf: &Pdf, rev: usize) -> Option<Xmp> {
    let cat = pdf.catalog(rev)?;
    let m = pdf.dict_get(rev, cat.as_dict()?, "Metadata")?;
    let s = m.as_stream()?;
    Some(parse_xmp(pdf.decode(s).bytes()))
}

pub fn parse_xmp(b: &[u8]) -> Xmp {
    let s = String::from_utf8_lossy(b);
    let mut x = Xmp { raw_len: b.len(), ..Default::default() };
    const KEYS: &[&str] = &[
        "xmp:CreateDate", "xmp:ModifyDate", "xmp:MetadataDate", "xmp:CreatorTool", "pdf:Producer", "pdf:Keywords", "pdf:PDFVersion",
        "xmpMM:DocumentID", "xmpMM:InstanceID", "xmpMM:OriginalDocumentID", "xmpMM:VersionID", "xmpMM:RenditionClass", "dc:creator", "dc:title",
        "dc:description", "dc:format", "photoshop:AuthorsPosition", "xmpRights:Marked", "pdfx:Company", "pdfx:SourceModified", "pdfx:Comments",
        "xmpMM:DerivedFrom", "stRef:documentID", "stRef:instanceID", "xmpTPg:NPages", "illustrator:Type", "photoshop:DateCreated", "Iptc4xmpCore:Location",
    ];
    for k in KEYS {
        if let Some(v) = xml_value(&s, k)
            && !v.is_empty() {
                x.fields.insert(k.to_string(), v);
            }
    }
    // History events: each <rdf:li> holding stEvt fields (as elements or attributes).
    let mut rest: &str = &s;
    if let Some(h) = rest.find("xmpMM:History") {
        rest = &rest[h..];
        let end = rest[1..].find("xmpMM:History").map(|e| e + 1).unwrap_or(rest.len());
        let block = &rest[..end];
        for li in block.split("<rdf:li").skip(1) {
            let li = li.split("</rdf:li>").next().unwrap_or(li);
            let g = |k: &str| xml_value(li, k).unwrap_or_default();
            let ev = (g("stEvt:when"), g("stEvt:action"), g("stEvt:softwareAgent"), g("stEvt:changed"));
            if !ev.0.is_empty() || !ev.1.is_empty() {
                x.history.push(ev);
            }
        }
    }
    x
}

/// Value of `<k>v</k>`, `<k><rdf:Alt|Seq|Bag><rdf:li ...>v</rdf:li>...`, or `k="v"`.
fn xml_value(s: &str, k: &str) -> Option<String> {
    let open = format!("<{k}");
    if let Some(i) = s.find(&open) {
        let after = &s[i + open.len()..];
        if after.starts_with('>') || after.starts_with(' ') {
            let gt = after.find('>')?;
            if !after[..gt].ends_with('/') {
                let body = &after[gt + 1..];
                let close = format!("</{k}>");
                let inner = &body[..body.find(&close).unwrap_or(body.len().min(4000))];
                let text = if inner.contains("<rdf:li") {
                    inner.split("<rdf:li").skip(1).filter_map(|li| li.split_once('>').map(|(_, r)| r.split('<').next().unwrap_or("").trim().to_string())).filter(|v| !v.is_empty()).collect::<Vec<_>>().join("; ")
                } else {
                    let t: String = inner.split('<').next().unwrap_or("").trim().to_string();
                    if t.is_empty() && inner.contains('=') {
                        // e.g. <xmpMM:DerivedFrom stRef:documentID="..."/>
                        attr_values(inner)
                    } else {
                        t
                    }
                };
                return Some(unescape_xml(&text));
            }
            return Some(unescape_xml(&attr_values(&after[..gt])));
        }
    }
    let attr = format!("{k}=\"");
    let i = s.find(&attr)?;
    let v = &s[i + attr.len()..];
    Some(unescape_xml(&v[..v.find('"')?]))
}

fn attr_values(s: &str) -> String {
    s.split('"').skip(1).step_by(2).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ")
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[derive(Clone, Debug, Serialize)]
pub struct Signature {
    pub name: String,
    pub when: String,
    pub reason: String,
    pub location: String,
    pub filter: String,
    /// The signature covers the file up to this byte.
    pub covers: usize,
    /// The file is longer than what was signed: changed after signing.
    pub changed_after: bool,
}

pub fn signatures(pdf: &Pdf) -> Vec<Signature> {
    let mut out = Vec::new();
    let r = pdf.last();
    for (_, f) in fields(pdf, r) {
        let Some(v) = pdf.dict_get(r, &f, "V") else { continue };
        let Some(v) = v.as_dict() else { continue };
        let Some(br) = v.get("ByteRange").and_then(Obj::as_array) else { continue };
        let n: Vec<i64> = br.iter().filter_map(Obj::as_int).collect();
        if n.len() != 4 {
            continue;
        }
        let covers = (n[2] + n[3]).max(0) as usize;
        let s = |k: &str| v.get(k).and_then(Obj::as_str).map(pdf_string).unwrap_or_default();
        out.push(Signature {
            name: s("Name"),
            when: s("M"),
            reason: s("Reason"),
            location: s("Location"),
            filter: v.name("SubFilter").or(v.name("Filter")).map(|x| String::from_utf8_lossy(x).into_owned()).unwrap_or_default(),
            covers,
            changed_after: pdf.data.len() > covers + 4 && pdf.data[covers.min(pdf.data.len())..].iter().any(|c| !crate::obj::is_ws(*c)),
        });
    }
    out
}

/// Form fields (terminal nodes) with their full names.
pub fn fields(pdf: &Pdf, rev: usize) -> Vec<(String, Dict)> {
    let mut out = Vec::new();
    let Some(cat) = pdf.catalog(rev) else { return out };
    let Some(af) = cat.as_dict().and_then(|c| pdf.dict_get(rev, c, "AcroForm")) else { return out };
    let Some(list) = af.as_dict().and_then(|a| pdf.dict_get(rev, a, "Fields")) else { return out };
    let mut seen = HashSet::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(pdf: &Pdf, rev: usize, o: &Obj, prefix: &str, inherited: &Dict, out: &mut Vec<(String, Dict)>, seen: &mut HashSet<u32>, depth: usize) {
        if depth > 32 {
            return;
        }
        if let Some((n, _)) = o.as_ref()
            && !seen.insert(n) {
                return;
            }
        let Some(d) = pdf.resolve(rev, o) else { return };
        let Some(d) = d.as_dict() else { return };
        let part = d.get("T").and_then(Obj::as_str).map(pdf_string).unwrap_or_default();
        let name = match (prefix.is_empty(), part.is_empty()) {
            (true, _) => part,
            (false, true) => prefix.to_string(),
            (false, false) => format!("{prefix}.{part}"),
        };
        let mut inh = inherited.clone();
        for k in ["FT", "V", "Ff"] {
            if let Some(v) = d.get(k) {
                inh.0.retain(|(kk, _)| kk != k.as_bytes());
                inh.0.push((k.as_bytes().to_vec(), v.clone()));
            }
        }
        match d.get("Kids").and_then(|k| pdf.resolve(rev, k)) {
            Some(kids) if kids.as_array().is_some_and(|a| a.iter().any(|k| pdf.resolve(rev, k).is_some_and(|kd| kd.as_dict().is_some_and(|kd| kd.has("T"))))) => {
                for k in kids.as_array().unwrap() {
                    walk(pdf, rev, k, &name, &inh, out, seen, depth + 1);
                }
            }
            _ => {
                let mut full = d.clone();
                for (k, v) in &inh.0 {
                    if !full.0.iter().any(|(kk, _)| kk == k) {
                        full.0.push((k.clone(), v.clone()));
                    }
                }
                out.push((name, full));
            }
        }
    }
    for f in list.as_array().unwrap_or(&[]) {
        walk(pdf, rev, f, "", &Dict::default(), &mut out, &mut seen, 0);
    }
    out
}

#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub page: usize,
    pub kind: String,
    pub author: String,
    pub text: String,
    pub when: String,
    pub hidden: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Attachment {
    pub name: String,
    pub size: usize,
    pub description: String,
    pub created: String,
    pub modified: String,
    pub mime: String,
    #[serde(skip)]
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Photo {
    pub object: u32,
    pub page: Option<usize>,
    pub width: i64,
    pub height: i64,
    pub camera: String,
    pub software: String,
    pub taken: String,
    pub gps: Option<(f64, f64)>,
    pub artist: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Traces {
    pub info: BTreeMap<String, String>,
    pub xmp: Option<Xmp>,
    /// XMP and the Info dictionary disagree: (field, info value, xmp value).
    pub disagreements: Vec<(String, String, String)>,
    pub id: Option<(String, String)>,
    pub notes: Vec<Note>,
    pub links: Vec<(usize, String)>,
    pub fields: Vec<(String, String, bool)>,
    pub attachments: Vec<Attachment>,
    pub scripts: Vec<(String, String)>,
    pub photos: Vec<Photo>,
    pub thumbnails: usize,
    pub piece_info: Vec<(String, usize)>,
    pub off_layers: Vec<String>,
    pub signatures: Vec<Signature>,
    pub fonts: Vec<String>,
    pub encrypted: bool,
    pub timeline: Vec<Event>,
}

pub fn traces(pdf: &Pdf) -> Traces {
    let r = pdf.last();
    let mut t = Traces { info: info_map(pdf, r), xmp: xmp(pdf, r), encrypted: pdf.encrypted(), ..Default::default() };
    if let Some(Obj::Array(id)) = pdf.revs[r].trailer.get("ID") {
        let hex = |o: &Obj| o.as_str().map(|s| s.iter().map(|b| format!("{b:02x}")).collect::<String>()).unwrap_or_default();
        if id.len() == 2 {
            t.id = Some((hex(&id[0]), hex(&id[1])));
        }
    }
    if let Some(x) = &t.xmp {
        let pairs = [("Producer", "pdf:Producer"), ("Creator", "xmp:CreatorTool"), ("Title", "dc:title"), ("Author", "dc:creator")];
        for (ik, xk) in pairs {
            if let (Some(a), Some(b)) = (t.info.get(ik), x.fields.get(xk))
                && a.trim() != b.trim() {
                    t.disagreements.push((ik.to_string(), a.clone(), b.clone()));
                }
        }
    }
    t.off_layers = crate::content::off_layers(pdf, r).into_iter().map(|(_, n)| n).collect();
    t.signatures = signatures(pdf);
    let pages = pdf.pages(r);
    let mut fonts = std::collections::BTreeSet::new();
    let mut photo_seen = HashSet::new();
    for (i, (_, d)) in pages.iter().enumerate() {
        if d.has("Thumb") {
            t.thumbnails += 1;
        }
        if let Some(pi) = pdf.dict_get(r, d, "PieceInfo") {
            piece_info(pdf, r, &pi, &mut t.piece_info);
        }
        if let Some(res) = pdf.dict_get(r, d, "Resources").and_then(|x| x.as_dict().cloned()) {
            collect_resources(pdf, r, &res, Some(i + 1), &mut fonts, &mut t.photos, &mut photo_seen, 0);
        }
        if let Some(annots) = pdf.dict_get(r, d, "Annots") {
            for a in annots.as_array().unwrap_or(&[]) {
                let Some(ad) = pdf.resolve(r, a) else { continue };
                let Some(ad) = ad.as_dict() else { continue };
                let sub = String::from_utf8_lossy(ad.name("Subtype").unwrap_or(b"")).into_owned();
                let s = |k: &str| ad.get(k).and_then(|o| pdf.resolve(r, o)).and_then(|o| o.as_str().map(pdf_string)).unwrap_or_default();
                if let Some(act) = pdf.dict_get(r, ad, "A") {
                    if let Some(u) = act.as_dict().and_then(|a| a.get("URI")).and_then(Obj::as_str) {
                        t.links.push((i + 1, pdf_string(u)));
                    }
                    if let Some(js) = act.as_dict().and_then(|a| script_text(pdf, r, a)) {
                        t.scripts.push((format!("link on page {}", i + 1), js));
                    }
                }
                if sub == "FileAttachment"
                    && let Some(fs) = pdf.dict_get(r, ad, "FS")
                        && let Some(a) = attachment(pdf, r, &s("Contents"), fs.as_dict()) {
                            t.attachments.push(a);
                        }
                let text = s("Contents");
                if !matches!(sub.as_str(), "Link" | "Popup" | "Widget") && (!text.is_empty() || sub == "Redact") {
                    t.notes.push(Note { page: i + 1, kind: sub.clone(), author: s("T"), text, when: s("M"), hidden: ad.int("F").unwrap_or(0) & 2 != 0 });
                }
            }
        }
        if let Some(aa) = pdf.dict_get(r, d, "AA").and_then(|x| x.as_dict().cloned()) {
            for (k, v) in &aa.0 {
                if let Some(js) = pdf.resolve(r, v).and_then(|a| a.as_dict().and_then(|a| script_text(pdf, r, a))) {
                    t.scripts.push((format!("page {} action {}", i + 1, String::from_utf8_lossy(k)), js));
                }
            }
        }
    }
    t.fonts = fonts.into_iter().collect();
    if let Some(cat) = pdf.catalog(r)
        && let Some(c) = cat.as_dict() {
            if let Some(pi) = pdf.dict_get(r, c, "PieceInfo") {
                piece_info(pdf, r, &pi, &mut t.piece_info);
            }
            if let Some(oa) = pdf.dict_get(r, c, "OpenAction")
                && let Some(js) = oa.as_dict().and_then(|a| script_text(pdf, r, a)) {
                    t.scripts.push(("runs when the file opens".into(), js));
                }
            if let Some(names) = pdf.dict_get(r, c, "Names")
                && let Some(nd) = names.as_dict() {
                    if let Some(ef) = pdf.dict_get(r, nd, "EmbeddedFiles") {
                        for (name, spec) in name_tree(pdf, r, &ef) {
                            if let Some(a) = attachment(pdf, r, &name, pdf.resolve(r, &spec).as_deref().and_then(Obj::as_dict)) {
                                t.attachments.push(a);
                            }
                        }
                    }
                    if let Some(js) = pdf.dict_get(r, nd, "JavaScript") {
                        for (name, a) in name_tree(pdf, r, &js) {
                            if let Some(code) = pdf.resolve(r, &a).and_then(|a| a.as_dict().and_then(|a| script_text(pdf, r, a))) {
                                t.scripts.push((format!("document script \"{name}\""), code));
                            }
                        }
                    }
                }
        }
    for (name, f) in fields(pdf, r) {
        let v = match f.get("V").and_then(|v| pdf.resolve(r, v)).as_deref() {
            Some(Obj::Str(s)) => pdf_string(s),
            Some(Obj::Name(n)) => String::from_utf8_lossy(n).into_owned(),
            Some(Obj::Array(a)) => a.iter().filter_map(Obj::as_str).map(pdf_string).collect::<Vec<_>>().join(", "),
            _ => String::new(),
        };
        if f.name("FT") == Some(b"Sig") {
            continue;
        }
        let hidden = f.int("F").unwrap_or(0) & 2 != 0;
        if !v.is_empty() && v != "Off" {
            t.fields.push((name, v, hidden));
        }
    }
    t.timeline = timeline(pdf, &t);
    t
}

fn script_text(pdf: &Pdf, r: usize, a: &Dict) -> Option<String> {
    if a.name("S") != Some(b"JavaScript") {
        return None;
    }
    let js = pdf.dict_get(r, a, "JS")?;
    Some(match &*js {
        Obj::Str(s) => pdf_string(s),
        Obj::Stream(s) => String::from_utf8_lossy(pdf.decode(s).bytes()).into_owned(),
        _ => return None,
    })
}

fn name_tree(pdf: &Pdf, r: usize, node: &Obj) -> Vec<(String, Obj)> {
    let mut out = Vec::new();
    let mut stack = vec![(node.clone(), 0)];
    while let Some((n, depth)) = stack.pop() {
        if depth > 32 || out.len() > 10_000 {
            break;
        }
        let Some(d) = pdf.resolve(r, &n) else { continue };
        let Some(d) = d.as_dict() else { continue };
        if let Some(names) = pdf.dict_get(r, d, "Names") {
            for p in names.as_array().unwrap_or(&[]).chunks(2) {
                if let [k, v] = p {
                    let key = pdf.resolve(r, k).and_then(|k| k.as_str().map(pdf_string)).unwrap_or_default();
                    out.push((key, v.clone()));
                }
            }
        }
        if let Some(kids) = pdf.dict_get(r, d, "Kids") {
            for k in kids.as_array().unwrap_or(&[]) {
                stack.push((k.clone(), depth + 1));
            }
        }
    }
    out
}

fn attachment(pdf: &Pdf, r: usize, label: &str, spec: Option<&Dict>) -> Option<Attachment> {
    let spec = spec?;
    let name = ["UF", "F", "DOS", "Unix"].iter().find_map(|k| spec.get(k).and_then(Obj::as_str).map(pdf_string)).unwrap_or_else(|| label.to_string());
    let ef = pdf.dict_get(r, spec, "EF")?;
    let ef = ef.as_dict()?;
    let s = ["UF", "F"].iter().find_map(|k| pdf.dict_get(r, ef, k))?;
    let st = s.as_stream()?;
    let data = pdf.decode(st).bytes().to_vec();
    let params = pdf.dict_get(r, &st.dict, "Params");
    let p = |k: &str| params.as_ref().and_then(|p| p.as_dict()).and_then(|p| p.get(k)).and_then(Obj::as_str).map(pdf_string).unwrap_or_default();
    Some(Attachment {
        name,
        size: data.len(),
        description: spec.get("Desc").and_then(Obj::as_str).map(pdf_string).unwrap_or_default(),
        created: p("CreationDate"),
        modified: p("ModDate"),
        mime: st.dict.name("Subtype").map(|m| String::from_utf8_lossy(m).replace("#2F", "/")).unwrap_or_default(),
        data,
    })
}

fn piece_info(pdf: &Pdf, r: usize, pi: &Obj, out: &mut Vec<(String, usize)>) {
    let Some(d) = pi.as_dict() else { return };
    for (k, v) in &d.0 {
        let app = String::from_utf8_lossy(k).into_owned();
        let mut size = 0;
        if let Some(vd) = pdf.resolve(r, v) {
            let mut refs = Vec::new();
            vd.refs(&mut refs);
            for n in refs.iter().take(10_000) {
                if let Some(o) = pdf.get(r, *n)
                    && let Some(s) = o.as_stream() {
                        size += s.raw.len();
                    }
            }
        }
        if !out.iter().any(|(a, _)| *a == app) {
            out.push((app, size));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_resources(pdf: &Pdf, r: usize, res: &Dict, page: Option<usize>, fonts: &mut std::collections::BTreeSet<String>, photos: &mut Vec<Photo>, seen: &mut HashSet<u32>, depth: usize) {
    if depth > 8 {
        return;
    }
    if let Some(f) = pdf.dict_get(r, res, "Font") {
        for (_, v) in f.as_dict().map(|d| d.0.clone()).unwrap_or_default() {
            if let Some(fd) = pdf.resolve(r, &v)
                && let Some(n) = fd.as_dict().and_then(|d| d.name("BaseFont")) {
                    fonts.insert(String::from_utf8_lossy(n).into_owned());
                }
        }
    }
    let Some(xo) = pdf.dict_get(r, res, "XObject") else { return };
    for (_, v) in xo.as_dict().map(|d| d.0.clone()).unwrap_or_default() {
        let num = v.as_ref().map(|x| x.0);
        if let Some(n) = num
            && !seen.insert(n) {
                continue;
            }
        let Some(o) = pdf.resolve(r, &v) else { continue };
        let Some(s) = o.as_stream() else { continue };
        match s.dict.name("Subtype") {
            Some(b"Image") => {
                if let Decoded::Image(bytes, f) = pdf.decode(s)
                    && (f == "DCTDecode" || f == "DCT")
                        && let Some(p) = exif(&bytes) {
                            photos.push(Photo { object: num.unwrap_or(0), page, width: s.dict.int("Width").unwrap_or(0), height: s.dict.int("Height").unwrap_or(0), ..p });
                        }
            }
            Some(b"Form") => {
                if let Some(fr) = pdf.dict_get(r, &s.dict, "Resources").and_then(|x| x.as_dict().cloned()) {
                    collect_resources(pdf, r, &fr, page, fonts, photos, seen, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// Camera, software, time and GPS from a JPEG's EXIF block.
pub fn exif(jpeg: &[u8]) -> Option<Photo> {
    let mut i = 2;
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    while i + 4 < jpeg.len() {
        if jpeg[i] != 0xFF {
            return None;
        }
        let marker = jpeg[i + 1];
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if marker == 0xE1 && jpeg[i + 4..].starts_with(b"Exif\0\0") {
            let tiff = &jpeg[i + 10..(i + 2 + len).min(jpeg.len())];
            return parse_tiff(tiff);
        }
        if marker == 0xDA {
            return None;
        }
        i += 2 + len;
    }
    None
}

fn parse_tiff(t: &[u8]) -> Option<Photo> {
    let le = t.get(..2)? == b"II";
    let u16_at = |o: usize| -> Option<u16> { let b = t.get(o..o + 2)?; Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) }) };
    let u32_at = |o: usize| -> Option<u32> { let b = t.get(o..o + 4)?; Some(if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) }) };
    let ifd = |off: usize| -> Vec<(u16, u16, u32, usize)> {
        let mut v = Vec::new();
        let Some(n) = u16_at(off) else { return v };
        for k in 0..n.min(512) as usize {
            let e = off + 2 + k * 12;
            let (Some(tag), Some(typ), Some(count)) = (u16_at(e), u16_at(e + 2), u32_at(e + 4)) else { break };
            v.push((tag, typ, count, e + 8));
        }
        v
    };
    let size = |typ: u16| -> usize { match typ { 1 | 2 | 7 => 1, 3 => 2, 4 | 9 => 4, 5 | 10 => 8, _ => 1 } };
    let data_at = |typ: u16, count: u32, field: usize| -> usize { if size(typ) * count as usize <= 4 { field } else { u32_at(field).unwrap_or(0) as usize } };
    let ascii = |typ: u16, count: u32, field: usize| -> String {
        let o = data_at(typ, count, field);
        t.get(o..o + count as usize).map(|b| String::from_utf8_lossy(b).trim_end_matches('\0').trim().to_string()).unwrap_or_default()
    };
    let rationals = |count: u32, field: usize| -> Vec<f64> {
        let o = u32_at(field).unwrap_or(0) as usize;
        (0..count as usize).filter_map(|k| { let n = u32_at(o + k * 8)? as f64; let d = u32_at(o + k * 8 + 4)? as f64; (d != 0.0).then(|| n / d) }).collect()
    };
    let mut p = Photo { object: 0, page: None, width: 0, height: 0, camera: String::new(), software: String::new(), taken: String::new(), gps: None, artist: String::new() };
    let (mut make, mut model) = (String::new(), String::new());
    let first = u32_at(4)? as usize;
    let mut exif_ifd = None;
    let mut gps_ifd = None;
    for (tag, typ, count, f) in ifd(first) {
        match tag {
            0x010F => make = ascii(typ, count, f),
            0x0110 => model = ascii(typ, count, f),
            0x0131 => p.software = ascii(typ, count, f),
            0x0132 => if p.taken.is_empty() { p.taken = ascii(typ, count, f) },
            0x013B => p.artist = ascii(typ, count, f),
            0x8769 => exif_ifd = u32_at(f).map(|x| x as usize),
            0x8825 => gps_ifd = u32_at(f).map(|x| x as usize),
            _ => {}
        }
    }
    if let Some(e) = exif_ifd {
        for (tag, typ, count, f) in ifd(e) {
            if tag == 0x9003 {
                p.taken = ascii(typ, count, f);
            }
        }
    }
    if let Some(g) = gps_ifd {
        let (mut lat, mut lon, mut ns, mut ew) = (None, None, 'N', 'E');
        for (tag, typ, count, f) in ifd(g) {
            match tag {
                1 => ns = ascii(typ, count, f).chars().next().unwrap_or('N'),
                2 => lat = Some(rationals(count, f)),
                3 => ew = ascii(typ, count, f).chars().next().unwrap_or('E'),
                4 => lon = Some(rationals(count, f)),
                _ => {}
            }
        }
        let dms = |v: &[f64]| -> Option<f64> { (v.len() == 3).then(|| v[0] + v[1] / 60.0 + v[2] / 3600.0) };
        if let (Some(a), Some(b)) = (lat.as_deref().and_then(dms), lon.as_deref().and_then(dms)) {
            p.gps = Some((if ns == 'S' { -a } else { a }, if ew == 'W' { -b } else { b }));
        }
    }
    p.camera = if model.to_lowercase().starts_with(&make.to_lowercase()) || make.is_empty() { model } else { format!("{make} {model}") };
    (!p.camera.is_empty() || !p.taken.is_empty() || p.gps.is_some() || !p.software.is_empty()).then_some(p)
}

fn timeline(pdf: &Pdf, t: &Traces) -> Vec<Event> {
    let mut ev: Vec<Event> = Vec::new();
    let mut push = |when: Option<DateTime<FixedOffset>>, zoneless: bool, what: String, source: String| {
        if let Some(w) = when {
            ev.push(Event { when: w, zoneless, what, source });
        }
    };
    // Info dates as each revision recorded them.
    let mut last_mod = String::new();
    for r in 0..pdf.revs.len() {
        let info = info_map(pdf, r);
        if r == 0
            && let Some(c) = info.get("CreationDate") {
                let tool = [info.get("Creator"), info.get("Producer")].iter().flatten().map(|s| s.as_str()).collect::<Vec<_>>().join(" → ");
                push(pdf_date(c), !c.contains(['+', '-', 'Z']), format!("created{}", if tool.is_empty() { String::new() } else { format!(" with {tool}") }), "document info".into());
            }
        if let Some(m) = info.get("ModDate")
            && *m != last_mod {
                let by = info.get("Producer").map(|p| format!(" by {p}")).unwrap_or_default();
                push(pdf_date(m), !m.contains(['+', '-', 'Z']), format!("saved (revision {}){by}", r + 1), "document info".into());
                last_mod = m.clone();
            }
    }
    if let Some(x) = &t.xmp {
        for (k, label) in [("xmp:CreateDate", "created (XMP)"), ("xmp:ModifyDate", "modified (XMP)"), ("xmp:MetadataDate", "metadata written (XMP)")] {
            if let Some(v) = x.fields.get(k) {
                push(iso_date(v), false, label.into(), "XMP".into());
            }
        }
        for (when, action, sw, changed) in &x.history {
            let what = format!("{}{}{}", if action.is_empty() { "event" } else { action }, if sw.is_empty() { String::new() } else { format!(" in {sw}") }, if changed.is_empty() { String::new() } else { format!(" (changed {changed})") });
            push(iso_date(when), false, what, "XMP history".into());
        }
    }
    for n in &t.notes {
        push(pdf_date(&n.when), !n.when.contains(['+', '-', 'Z']), format!("{} by {} on page {}", n.kind.to_lowercase(), if n.author.is_empty() { "someone" } else { &n.author }, n.page), "annotation".into());
    }
    for s in &t.signatures {
        push(pdf_date(&s.when), false, format!("signed by {}", if s.name.is_empty() { "an unnamed signer" } else { &s.name }), "signature".into());
    }
    for a in &t.attachments {
        push(pdf_date(&a.created), false, format!("attachment {} created", a.name), "attachment".into());
        push(pdf_date(&a.modified), false, format!("attachment {} modified", a.name), "attachment".into());
    }
    for p in &t.photos {
        push(exif_date(&p.taken), true, format!("photo taken{} (image {})", if p.camera.is_empty() { String::new() } else { format!(" on {}", p.camera) }, p.object), "EXIF".into());
    }
    ev.sort_by_key(|e| e.when);
    ev.dedup_by(|a, b| a.when == b.when && a.what == b.what);
    ev
}

/// Where an annotation is, for the record.
#[allow(dead_code)]
pub fn annot_rect(d: &Dict) -> Option<crate::content::Rect> {
    rect_of(d.get("Rect"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Pdf {
        Pdf::parse(std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap())
    }

    #[test]
    fn dates() {
        let d = pdf_date("D:20260304101500+01'00'").unwrap();
        assert_eq!(d.to_rfc3339(), "2026-03-04T10:15:00+01:00");
        assert!(pdf_date("D:2026").is_some());
        assert_eq!(iso_date("2026-02-12T17:03:41Z").unwrap().to_rfc3339(), "2026-02-12T17:03:41+00:00");
    }

    #[test]
    fn traces_in_the_hidden_fixture() {
        for f in ["hidden.pdf", "enc-hidden.pdf"] {
            traces_of(f);
        }
    }

    fn traces_of(name: &str) {
        let p = fixture(name);
        let t = traces(&p);
        let x = t.xmp.as_ref().unwrap();
        assert_eq!(x.history.len(), 2);
        assert!(x.history[1].2.contains("Acrobat"));
        assert_eq!(x.fields.get("dc:creator").map(String::as_str), Some("Mira Ruiz"));
        assert!(t.notes.iter().any(|n| n.author == "M. Ruiz" && n.text.contains("August")), "{:?}", t.notes);
        assert!(t.attachments.iter().any(|a| a.name == "salaries.csv" && String::from_utf8_lossy(&a.data).contains("182000")));
        let photo = t.photos.first().expect("photo");
        assert_eq!(photo.camera, "Pixel 9 Pro");
        let (la, lo) = photo.gps.unwrap();
        assert!((la - 51.5074).abs() < 0.001 && (lo + 0.1277).abs() < 0.001, "{la} {lo}");
        assert!(t.timeline.len() >= 4);
    }
}
