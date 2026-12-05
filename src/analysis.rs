//! The whole analysis of one file, shared by the command line and the window.

use crate::doc::Pdf;
use crate::{hidden, meta, obj, orphans, png, revisions, update};
use anyhow::{Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Something someone tried to remove, recovered.
#[derive(Serialize, Clone)]
pub struct Recovered {
    pub how: String,
    pub page: usize,
    pub text: String,
    pub context: String,
    pub detail: String,
    /// The version (0-based) in which the text can be found on its page.
    pub rev: usize,
    /// Where on the page, when known: [x0, y0, x1, y1] in PDF points.
    pub rect: Option<[f64; 4]>,
    /// Leftover object it came from, if any.
    pub object: Option<u32>,
}

#[derive(Serialize)]
pub struct Report {
    pub file: String,
    pub sha256: String,
    pub bytes: usize,
    pub pdf_version: String,
    pub encrypted: bool,
    pub rebuilt_xref: bool,
    pub structure_notes: Vec<String>,
    pub recovered: Vec<Recovered>,
    pub hidden: Vec<hidden::Hidden>,
    pub ocr_pages: Vec<usize>,
    pub revisions: Vec<revisions::RevInfo>,
    pub leftovers: Vec<orphans::Orphan>,
    pub traces: meta::Traces,
    /// Applied redactions measured against the font, and letters the fonts still carry.
    pub oracle: crate::oracle::Oracle,
    /// Printer tracking dots in colour scans.
    pub dots: crate::dots::Dots,
    /// The final version's text, page by page.
    #[serde(skip)]
    pub final_text: Vec<Vec<String>>,
}

pub fn when_of(info: &std::collections::BTreeMap<String, String>) -> String {
    info.get("ModDate").or(info.get("CreationDate")).and_then(|d| meta::pdf_date(d)).map(|d| d.format("%Y-%m-%d %H:%M %:z").to_string()).unwrap_or_else(|| "—".into())
}

/// Letters and digits only, lowercased: for comparing text laid out differently.
pub fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Text decoded with the wrong font comes out as symbols and replacement characters.
pub fn readable(s: &str) -> bool {
    let total = s.chars().filter(|c| !c.is_whitespace()).count();
    let good = s.chars().filter(|c| c.is_alphanumeric() || ".,;:'\"()-–—$%&/?!".contains(*c)).count();
    total > 0 && good * 10 >= total * 8 && !s.contains('\u{FFFD}')
}

pub fn analyse(pdf: &Pdf, path: &Path) -> Report {
    analyse_with(pdf, path, &|_, _| {})
}

/// `progress(stage, share done 0..1)`.
pub fn analyse_with(pdf: &Pdf, path: &Path, progress: &dyn Fn(&str, f32)) -> Report {
    analyse_guessing(pdf, path, &[], progress)
}

/// `guesses`: names the user suspects, tried first against each applied redaction.
pub fn analyse_guessing(pdf: &Pdf, path: &Path, guesses: &[String], progress: &dyn Fn(&str, f32)) -> Report {
    let nrev = pdf.revs.len().max(1);
    let mut scanned = revisions::scan_with(pdf, &|r, f| progress("reading pages", (r as f32 + f) / nrev as f32 * 0.8));
    progress("looking for leftovers", 0.85);
    let last = pdf.last();
    let final_text: std::collections::HashSet<String> = scanned.text[last].iter().flatten().cloned().collect();
    let final_norm: std::collections::HashSet<String> = scanned.text.iter().flatten().flatten().map(|l| norm(l)).filter(|l| !l.is_empty()).collect();
    let mut recovered = Vec::new();
    // 1. Failed redactions in the final file.
    let final_hidden = scanned.hidden[last].clone();
    for h in final_hidden.iter().filter(|h| h.kind.rank() <= 1) {
        recovered.push(Recovered { how: h.kind.label().into(), page: h.page, text: h.text.clone(), context: h.context.clone(), detail: h.detail.clone(), rev: last, rect: Some([h.rect.x0, h.rect.y0, h.rect.x1, h.rect.y1]), object: None });
    }
    // 2. Text removed by a later save: still in the earlier revision.
    for r in &scanned.revs {
        for c in &r.removed {
            let gone_for_good = !final_text.contains(&c.line.replace(['⟦', '⟧'], ""));
            if gone_for_good {
                let when = when_of(&r.info);
                let how = if r.pages_removed.is_empty() { format!("removed in revision {}", r.n) } else { format!("removed in revision {} (pages deleted: {})", r.n, r.pages_removed.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")) };
                recovered.push(Recovered { how, page: c.page, text: c.words.clone(), context: c.line.clone(), detail: format!("revision {} still holds it; saved {when}", r.n - 1), rev: r.n - 2, rect: None, object: None });
            }
        }
    }
    // 3. Leftover objects whose text isn't in the final document or already recovered above.
    let leftovers = orphans::find(pdf);
    let known: std::collections::HashSet<String> = recovered.iter().flat_map(|r| [r.text.clone(), r.context.replace(['⟦', '⟧'], "")]).collect();
    for o in &leftovers {
        // New text only: not anywhere in any revision, not already recovered, and readable.
        let fresh: Vec<&String> = o.text.iter().filter(|l| readable(l) && !final_norm.contains(&norm(l)) && !known.iter().any(|k| k.contains(l.as_str()) || l.contains(k.as_str()))).collect();
        if !fresh.is_empty() && (o.what.contains("content") || o.what.contains("page") || o.what.contains("annotation") || o.what.contains("drawing")) {
            for l in fresh {
                recovered.push(Recovered { how: format!("left behind in object {}", o.num), page: 0, text: l.clone(), context: format!("⟦{l}⟧"), detail: format!("{} that nothing in the document uses any more", o.what), rev: last, rect: None, object: Some(o.num) });
            }
        }
    }
    progress("measuring redactions", 0.9);
    let facts = std::mem::take(&mut scanned.facts);
    let known: Vec<(String, String)> = recovered.iter().map(|r| (r.text.clone(), format!("recovered: {}", r.how))).collect();
    let oracle = crate::oracle::finish(facts, &scanned.text, guesses, &known);
    progress("looking for printer dots", 0.92);
    let dots = crate::dots::find(pdf, last, &scanned.images, &|f| progress("looking for printer dots", 0.92 + f * 0.05));
    progress("collecting traces", 0.97);
    let mut sha = Sha256::new();
    sha.update(&pdf.data);
    Report {
        file: path.display().to_string(),
        sha256: update::hex(&sha.finalize()),
        bytes: pdf.data.len(),
        pdf_version: pdf.version.clone(),
        encrypted: pdf.encrypted(),
        rebuilt_xref: pdf.rebuilt,
        structure_notes: pdf.notes.clone(),
        recovered,
        hidden: final_hidden.into_iter().filter(|h| h.kind.rank() > 1).collect(),
        ocr_pages: scanned.ocr_pages.clone(),
        revisions: scanned.revs,
        leftovers,
        traces: meta::traces(pdf),
        oracle,
        dots,
        final_text: scanned.text.get(last).cloned().unwrap_or_default(),
    }
}


pub fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    let n = n.trim_start_matches('.').to_string();
    if n.is_empty() { "unnamed".into() } else { n.chars().take(120).collect() }
}


pub fn write_extract(pdf: &Pdf, rep: &Report, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let w = |p: PathBuf, d: &[u8]| -> Result<()> {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, d).with_context(|| format!("writing {}", p.display()))
    };
    for r in 0..pdf.revs.len() {
        w(dir.join("versions").join(format!("rev-{}.pdf", r + 1)), pdf.revision_bytes(r))?;
    }
    let scanned_text = revisions::scan(pdf).text;
    for (r, pages) in scanned_text.iter().enumerate() {
        let mut s = String::new();
        for (i, lines) in pages.iter().enumerate() {
            s.push_str(&format!("──── page {} ────\n", i + 1));
            for l in lines {
                s.push_str(l);
                s.push('\n');
            }
        }
        w(dir.join("text").join(format!("rev-{}.txt", r + 1)), s.as_bytes())?;
    }
    let mut rec = String::new();
    for r in &rep.recovered {
        rec.push_str(&format!("[{}{}]\n{}\n({})\n\n", if r.page > 0 { format!("page {}, ", r.page) } else { String::new() }, r.how, r.context, r.detail));
    }
    for h in &rep.hidden {
        rec.push_str(&format!("[page {}, {}]\n{}\n({})\n\n", h.page, h.kind.label(), h.context, h.detail));
    }
    w(dir.join("recovered.txt"), rec.as_bytes())?;
    for o in &rep.leftovers {
        let base = dir.join("leftovers");
        if let Some((bytes, fmt, wd, ht, comps)) = &o.image {
            match fmt.as_str() {
                "DCTDecode" | "DCT" => w(base.join(format!("obj-{}.jpg", o.num)), bytes)?,
                "JPXDecode" => w(base.join(format!("obj-{}.jp2", o.num)), bytes)?,
                "raw" => match png::encode(bytes, *wd as usize, *ht as usize, *comps as usize) {
                    Some(p) => w(base.join(format!("obj-{}.png", o.num)), &p)?,
                    None => w(base.join(format!("obj-{}.bin", o.num)), bytes)?,
                },
                _ => w(base.join(format!("obj-{}.{}", o.num, fmt.to_lowercase())), bytes)?,
            }
        } else if !o.text.is_empty() {
            w(base.join(format!("obj-{}.txt", o.num)), (o.text.join("\n") + "\n").as_bytes())?;
        } else if !o.raw.is_empty() {
            w(base.join(format!("obj-{}.bin", o.num)), &o.raw)?;
        }
    }
    for a in &rep.traces.attachments {
        w(dir.join("attachments").join(safe_name(&a.name)), &a.data)?;
    }
    let tail = pdf.appended();
    if tail.iter().any(|c| !obj::is_ws(*c)) {
        w(dir.join("appended.bin"), tail)?;
    }
    w(dir.join("report.json"), serde_json::to_string_pretty(rep)?.as_bytes())?;
    Ok(())
}

