//! Many documents at once: which ones are related, through fingerprints their authors never see.
//!
//! - **The same source document.** Editors stamp XMP with a document ID that survives "Save As",
//!   export and editing, plus the IDs of what a file was derived from.
//! - **The same file.** The trailer's first ID is set when a file is created and kept by every
//!   incremental save.
//! - **The same picture**, byte for byte: a scan, a logo, a signature image.
//! - **The same font session.** A subset font's tag (the ABCDEF in ABCDEF+Arial) is drawn at
//!   random each time a document is written. Two files that share one were written together,
//!   or one was built from the other.
//! - **The same people** (authors, commenters) and **the same passages** of text.

use crate::analysis::Report;
use crate::doc::Pdf;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, Serialize, Default)]
pub struct Print {
    pub name: String,
    pub path: String,
    pub title: String,
    pub pages: usize,
    pub bytes: usize,
    pub versions: usize,
    pub created: String,
    pub tools: Vec<String>,
    pub people: Vec<String>,
    /// Trailer IDs (first = permanent).
    pub file_id: String,
    pub doc_ids: Vec<String>,
    pub fonts: Vec<String>,
    pub images: usize,
    /// What palimpsest found inside, for colouring.
    pub recovered: usize,
    pub hidden: usize,
    pub measured: usize,
    pub ghosts: usize,
    /// Printer serials read from tracking dots, with when each page was printed.
    pub printers: Vec<(String, String)>,
    pub locked: bool,
    pub failed: Option<String>,
    #[serde(skip)]
    image_hashes: BTreeMap<String, (i64, i64)>,
    #[serde(skip)]
    shingles: HashMap<u64, String>,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LinkKind {
    SameDocument,
    SameFile,
    SameImage,
    SamePrinter,
    FontSession,
    Passage,
    Person,
}

impl LinkKind {
    pub fn label(&self) -> &'static str {
        match self {
            LinkKind::SameDocument => "the same source document",
            LinkKind::SameFile => "the same original file",
            LinkKind::SameImage => "the same picture, byte for byte",
            LinkKind::SamePrinter => "printed on the same printer (tracking dots)",
            LinkKind::FontSession => "fonts cut in the same writing session",
            LinkKind::Passage => "the same passages of text",
            LinkKind::Person => "the same person",
        }
    }
    /// How much it binds two documents, 0..1.
    pub fn strength(&self) -> f32 {
        match self {
            LinkKind::SameDocument | LinkKind::SameFile => 1.0,
            LinkKind::SameImage => 0.8,
            LinkKind::SamePrinter => 0.7,
            LinkKind::FontSession => 0.75,
            LinkKind::Passage => 0.6,
            LinkKind::Person => 0.35,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub kind: LinkKind,
    /// What exactly they share, for people to check.
    pub detail: String,
    pub count: usize,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Subset tags some producers use for every file (AAAAAA+, ABCDEE+, BAAAAA+...): not random,
/// so they link nothing.
fn random_tag(tag: &str) -> bool {
    let distinct: BTreeSet<char> = tag.chars().collect();
    distinct.len() >= 4 && !tag.starts_with("ABCDE") && !tag.starts_with("AAAA")
}

fn norm_id(s: &str) -> String {
    let s = s.trim().to_lowercase();
    s.trim_start_matches("uuid:").trim_start_matches("xmp.did:").trim_start_matches("xmp.iid:").trim_start_matches("adobe:docid:indd:").to_string()
}

/// Everything about one file that can tie it to another.
pub fn fingerprint(pdf: &Pdf, rep: &Report, name: &str, path: &str) -> Print {
    let t = &rep.traces;
    let mut p = Print { name: name.to_string(), path: path.to_string(), bytes: pdf.data.len(), versions: rep.revisions.len(), ..Default::default() };
    p.pages = rep.revisions.last().map(|r| r.pages).unwrap_or(0);
    p.title = t.info.get("Title").cloned().or_else(|| t.xmp.as_ref().and_then(|x| x.fields.get("dc:title").cloned())).unwrap_or_default();
    p.created = t.info.get("CreationDate").and_then(|d| crate::meta::pdf_date(d)).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
    for k in ["Creator", "Producer"] {
        if let Some(v) = t.info.get(k)
            && !v.trim().is_empty() && !p.tools.contains(v) {
                p.tools.push(v.clone());
            }
    }
    let mut people: BTreeSet<String> = BTreeSet::new();
    if let Some(a) = t.info.get("Author") {
        people.insert(a.trim().to_string());
    }
    if let Some(x) = &t.xmp
        && let Some(a) = x.fields.get("dc:creator") {
            people.insert(a.trim().to_string());
        }
    for n in &t.notes {
        people.insert(n.author.trim().to_string());
    }
    const NOBODY: &[&str] = &["", "anonymous", "unknown", "user", "admin", "administrator", "owner", "author", "microsoft office user", "windows user"];
    p.people = people.into_iter().filter(|a| !NOBODY.contains(&a.to_lowercase().as_str()) && a.chars().any(char::is_alphabetic)).collect();
    if let Some((first, _)) = &t.id {
        p.file_id = first.clone();
    }
    if let Some(x) = &t.xmp {
        for k in ["xmpMM:DocumentID", "xmpMM:OriginalDocumentID", "stRef:documentID", "xmpMM:DerivedFrom"] {
            if let Some(v) = x.fields.get(k) {
                for id in v.split([',', ';', ' ']) {
                    let id = norm_id(id);
                    if id.len() >= 8 && !p.doc_ids.contains(&id) {
                        p.doc_ids.push(id);
                    }
                }
            }
        }
    }
    p.fonts = t.fonts.iter().filter(|f| f.len() > 7 && f.as_bytes()[6] == b'+' && f[..6].bytes().all(|b| b.is_ascii_uppercase()) && random_tag(&f[..6])).cloned().collect();
    // Pictures, by the bytes stored in the file.
    for b in pdf.bodies.iter().filter(|b| b.stream && b.packed.is_none()) {
        let Some(ind) = pdf.raw_at(b.start) else { continue };
        let Some(s) = ind.obj.as_stream() else { continue };
        if s.dict.name("Subtype") != Some(b"Image") {
            continue;
        }
        let (w, h) = (s.dict.int("Width").unwrap_or(0), s.dict.int("Height").unwrap_or(0));
        if w * h < 48 * 48 || s.raw.len() < 512 {
            continue;
        }
        let mut sha = Sha256::new();
        sha.update(&s.raw);
        p.image_hashes.insert(hex(&sha.finalize()[..12]), (w, h));
    }
    p.images = p.image_hashes.len();
    // Passages: runs of eight words, normalised.
    for page in &rep.final_text {
        let words: Vec<String> = page.iter().flat_map(|l| l.split_whitespace()).map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()).filter(|w| !w.is_empty()).collect();
        for win in words.windows(8) {
            if win.iter().map(|w| w.len()).sum::<usize>() < 30 {
                continue;
            }
            let key = win.join(" ");
            let mut sha = Sha256::new();
            sha.update(key.as_bytes());
            let h = u64::from_le_bytes(sha.finalize()[..8].try_into().unwrap());
            p.shingles.entry(h).or_insert(key);
            if p.shingles.len() > 200_000 {
                break;
            }
        }
    }
    p.recovered = rep.recovered.len();
    p.hidden = rep.hidden.iter().filter(|h| h.kind != crate::hidden::Kind::CoveredLabel).count();
    p.measured = rep.oracle.slots.len();
    p.ghosts = rep.oracle.ghosts.iter().map(|g| g.letters.len()).sum();
    p.printers = rep.dots.scans.iter().filter_map(|s| s.docucolor.as_ref().map(|d| (d.serial.clone(), d.printed()))).collect();
    p
}

/// A file that couldn't be read still gets a star.
pub fn unreadable(name: &str, path: &str, why: &str) -> Print {
    Print { name: name.into(), path: path.into(), failed: Some(why.into()), ..Default::default() }
}

/// The links between print `n` and every print before it.
pub fn links_to(prints: &[Print], n: usize) -> Vec<Link> {
    let mut out = Vec::new();
    let b = &prints[n];
    if b.failed.is_some() {
        return out;
    }
    // Passages shared by many documents (boilerplate) say little: count how widely each is used.
    for (a_i, a) in prints.iter().enumerate().take(n) {
        if a.failed.is_some() {
            continue;
        }
        let mut push = |kind: LinkKind, detail: String, count: usize| out.push(Link { a: a_i, b: n, kind, detail, count });
        let ids: Vec<&String> = a.doc_ids.iter().filter(|i| b.doc_ids.contains(i)).collect();
        if let Some(id) = ids.first() {
            push(LinkKind::SameDocument, format!("XMP document ID {id}"), ids.len());
        }
        if !a.file_id.is_empty() && a.file_id == b.file_id {
            push(LinkKind::SameFile, format!("file ID {}", a.file_id), 1);
        }
        let imgs: Vec<(&String, &(i64, i64))> = a.image_hashes.iter().filter(|(h, _)| b.image_hashes.contains_key(*h)).collect();
        if let Some((h, (w, ht))) = imgs.first() {
            push(LinkKind::SameImage, format!("{} identical {} ({w}×{ht}, sha256 {}…)", imgs.len(), if imgs.len() == 1 { "picture" } else { "pictures" }, &h[..12]), imgs.len());
        }
        if let Some(((sa, ta), (_, tb))) = a.printers.iter().find_map(|x| b.printers.iter().find(|y| y.0 == x.0).map(|y| (x, y))) {
            let when = if ta == tb { format!("both printed {ta}") } else { format!("printed {ta} and {tb}") };
            push(LinkKind::SamePrinter, format!("printer serial {sa}, {when}"), 1);
        }
        let fonts: Vec<&String> = a.fonts.iter().filter(|f| b.fonts.contains(f)).collect();
        if let Some(f) = fonts.first() {
            push(LinkKind::FontSession, format!("{} {} with the same random tag, e.g. {f}", fonts.len(), if fonts.len() == 1 { "font" } else { "fonts" }), fonts.len());
        }
        let shared: Vec<&String> = a.shingles.iter().filter(|(h, _)| b.shingles.contains_key(*h)).map(|(_, t)| t).collect();
        if shared.len() >= 3 {
            let mut sample = shared.clone();
            sample.sort();
            push(LinkKind::Passage, format!("{} shared runs of eight words, e.g. “{}”", shared.len(), sample[0]), shared.len());
        }
        let people: Vec<&String> = a.people.iter().filter(|x| b.people.iter().any(|y| y.eq_ignore_ascii_case(x))).collect();
        if let Some(who) = people.first() {
            push(LinkKind::Person, who.to_string(), people.len());
        }
    }
    out
}

/// Groups of documents joined by any link, largest first; singletons last.
pub fn clusters(n: usize, links: &[Link]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut y = x;
        while p[y] != r {
            let next = p[y];
            p[y] = r;
            y = next;
        }
        r
    }
    for l in links.iter().filter(|l| l.kind != LinkKind::Person) {
        let (ra, rb) = (find(&mut parent, l.a), find(&mut parent, l.b));
        if ra != rb {
            parent[ra] = rb;
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.len()));
    out
}

/// PDFs named on the command line or inside the folders named, in a stable order.
pub fn gather(args: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for a in args {
        if a.is_dir() {
            let mut stack = vec![a.clone()];
            while let Some(d) = stack.pop() {
                let Ok(rd) = std::fs::read_dir(&d) else { continue };
                let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
                entries.sort();
                for e in entries {
                    if e.is_dir() {
                        stack.push(e);
                    } else if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) && seen.insert(e.clone()) {
                        out.push(e);
                    }
                }
            }
        } else if seen.insert(a.clone()) {
            out.push(a.clone());
        }
    }
    out
}

/// Read and fingerprint one file.
pub fn read(path: &std::path::Path) -> Print {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let shown = path.display().to_string();
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => return unreadable(&name, &shown, &e.to_string()),
    };
    if crate::obj::find(&data[..data.len().min(1024)], b"%PDF-").is_none() {
        return unreadable(&name, &shown, "not a PDF");
    }
    let pdf = Pdf::parse(data);
    if pdf.locked() {
        let mut p = unreadable(&name, &shown, "locked with a password");
        p.locked = true;
        return p;
    }
    let rep = crate::analysis::analyse(&pdf, path);
    fingerprint(&pdf, &rep, &name, &shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(n: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(format!("{}/tests/fixtures/{n}", env!("CARGO_MANIFEST_DIR")))
    }

    #[test]
    fn copies_and_rewrites_of_one_file_are_tied_together() {
        // objstm.pdf and linearized.pdf were rewritten from blackbox.pdf by qpdf; hidden.pdf is
        // unrelated.
        let files = ["blackbox.pdf", "objstm.pdf", "linearized.pdf", "hidden.pdf"];
        let prints: Vec<Print> = files.iter().map(|f| read(&fx(f))).collect();
        let links: Vec<Link> = (0..prints.len()).flat_map(|n| links_to(&prints, n)).collect();
        let tied = |a: usize, b: usize| links.iter().any(|l| (l.a, l.b) == (a.min(b), a.max(b)) && l.kind == LinkKind::SameFile);
        assert!(tied(0, 1) && tied(0, 2) && tied(1, 2), "{links:#?}");
        assert!(links.iter().any(|l| l.kind == LinkKind::Passage && l.b == 1));
        assert!(!links.iter().any(|l| l.a == 3 || l.b == 3), "{links:#?}");
        let c = clusters(prints.len(), &links);
        assert_eq!(c[0], vec![0, 1, 2]);
        assert_eq!(c[1], vec![3]);
    }

    #[test]
    fn a_lifted_page_keeps_its_font_session() {
        let prints = vec![read(&fx("sealed.pdf")), read(&fx("excerpt.pdf"))];
        assert_ne!(prints[0].file_id, prints[1].file_id);
        let links = links_to(&prints, 1);
        assert!(links.iter().any(|l| l.kind == LinkKind::FontSession && l.detail.contains("+Liberation")), "{links:#?}");
        assert!(!links.iter().any(|l| l.kind == LinkKind::SameFile));
    }

    #[test]
    fn placeholder_subset_tags_link_nothing() {
        assert!(!random_tag("AAAAAA") && !random_tag("ABCDEE") && !random_tag("BAAAAA"));
        assert!(random_tag("KYJVLJ") && random_tag("CAFLCM"));
    }

    #[test]
    fn pages_from_one_printer_are_tied_by_its_serial() {
        let a = Print { name: "a".into(), printers: vec![("00482193".into(), "2024-08-02 23:47".into())], ..Default::default() };
        let b = Print { name: "b".into(), printers: vec![("00482193".into(), "2024-08-05 08:10".into())], ..Default::default() };
        let c = Print { name: "c".into(), printers: vec![("00111111".into(), "2024-08-02 23:47".into())], ..Default::default() };
        let prints = vec![a, b, c];
        let links: Vec<Link> = (0..3).flat_map(|n| links_to(&prints, n)).collect();
        let tied: Vec<&Link> = links.iter().filter(|l| l.kind == LinkKind::SamePrinter).collect();
        assert_eq!(tied.len(), 1, "{links:#?}");
        assert!(tied[0].detail.contains("00482193") && tied[0].detail.contains("2024-08-05"));
    }

    #[test]
    fn the_printed_fixture_reads_its_tracking_dots() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/printed.pdf");
        let p = read(std::path::Path::new(path));
        assert_eq!(p.printers, vec![("00482193".to_string(), "2024-08-02 23:47".to_string())]);
    }
}
