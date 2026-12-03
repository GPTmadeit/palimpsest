//! palimpsest: PDF archaeology.

mod content;
mod crypt;
mod doc;
mod filters;
mod hidden;
mod layout;
mod meta;
mod obj;
mod orphans;
mod png;
mod revisions;
mod text;
mod update;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use doc::Pdf;
use hidden::Kind;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "palimpsest", version, about = "PDF archaeology: rebuild every earlier version of a PDF, recover text under failed redactions, and dig out what was deleted or hidden.", after_help = "Run `palimpsest FILE.pdf` for the full report.")]
struct Cli {
    /// No colour.
    #[arg(long, global = true)]
    plain: bool,
    /// User password, for files locked with one (most protected PDFs open without).
    #[arg(long, global = true, default_value = "")]
    password: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// The full report: recovered text, hidden text, revisions, leftovers, people, software, timeline.
    Dig {
        file: PathBuf,
        /// Also write everything recovered into this folder (earlier versions as PDFs, text, images, attachments).
        #[arg(long, short)]
        extract: Option<PathBuf>,
        /// Machine-readable report on stdout.
        #[arg(long)]
        json: bool,
        /// Show every detail, not just the highlights (all leftovers, all fonts, full timeline).
        #[arg(long)]
        all: bool,
    },
    /// All text in one revision (default: the latest), including text no reader can see.
    Text {
        file: PathBuf,
        /// Revision number (1 = the original).
        #[arg(long)]
        rev: Option<usize>,
    },
    /// What changed between two revisions, word by word.
    Diff {
        file: PathBuf,
        /// Earlier revision (default: the first).
        #[arg(long)]
        from: Option<usize>,
        /// Later revision (default: the last).
        #[arg(long)]
        to: Option<usize>,
    },
    /// Write each earlier version of the file as its own PDF.
    Revisions {
        file: PathBuf,
        /// Folder to write rev-1.pdf, rev-2.pdf, ... into.
        out: PathBuf,
    },
    /// Print one object as it is in a revision, with its decoded stream.
    Show {
        file: PathBuf,
        object: u32,
        #[arg(long)]
        rev: Option<usize>,
        /// Write the decoded stream to this file instead of printing it.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Replace this program with the latest release.
    Update {
        /// Only report whether there is a newer release.
        #[arg(long)]
        check: bool,
    },
}

struct Ui {
    color: bool,
    quiet: bool,
}

impl Ui {
    fn c(&self, code: &str, s: &str) -> String {
        if self.color { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    fn banner(&self, sub: &str) {
        if self.quiet {
            return;
        }
        let title = format!("  PALIMPSEST  ·  {sub}  ·  v{}  ", env!("CARGO_PKG_VERSION"));
        let w = title.chars().count();
        eprintln!("{}", self.c("35", &format!("╔{}╗", "═".repeat(w))));
        eprintln!("{}{}{}", self.c("35", "║"), self.c("1;97", &title), self.c("35", "║"));
        eprintln!("{}", self.c("35", &format!("╚{}╝", "═".repeat(w))));
    }
    fn step(&self, n: usize, of: usize, label: &str, text: &str) {
        if !self.quiet {
            eprintln!(" {} {:<12}{}", self.c("2", &format!("[{n}/{of}]")), self.c("1", label), text);
        }
    }
    fn note(&self, text: &str) {
        if !self.quiet {
            eprintln!("              {}", self.c("2", text));
        }
    }
    fn boxed(&self, code: &str, label: &str, lines: &[String]) {
        let width = lines.iter().map(|l| strip_ansi(l).chars().count()).max().unwrap_or(0).max(label.chars().count() + 4) + 2;
        println!("  {}", self.c(code, &format!("┌─ {label} {}┐", "─".repeat(width.saturating_sub(label.chars().count() + 3)))));
        for l in lines {
            let pad = width - 1 - strip_ansi(l).chars().count();
            println!("  {} {l}{}{}", self.c(code, "│"), " ".repeat(pad), self.c(code, "│"));
        }
        println!("  {}", self.c(code, &format!("└{}┘", "─".repeat(width))));
    }
    fn section(&self, title: &str) {
        println!();
        println!("  {}", self.c("1;97", title));
    }
    /// Recovered text: the hidden part bright, the rest dim.
    fn marked(&self, s: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        let mut buf = String::new();
        for ch in s.chars() {
            match ch {
                '⟦' => {
                    out.push_str(&self.c("2", &buf));
                    buf.clear();
                    inside = true;
                }
                '⟧' => {
                    out.push_str(&self.c("1;93", &format!("⟦{buf}⟧")));
                    buf.clear();
                    inside = false;
                }
                c => buf.push(c),
            }
        }
        out.push_str(&if inside { self.c("1;93", &buf) } else { self.c("2", &buf) });
        out
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut esc = false;
    for ch in s.chars() {
        if esc {
            if ch.is_ascii_alphabetic() {
                esc = false;
            }
        } else if ch == '\x1b' {
            esc = true;
        } else {
            out.push(ch);
        }
    }
    out
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn size(n: usize) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / 1024.0 / 1024.0),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}

fn clip(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

static PASSWORD: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn load(path: &Path) -> Result<Pdf> {
    let mut data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if data.starts_with(&[0x1f, 0x8b]) {
        // A gzipped PDF: read through it.
        let mut out = Vec::new();
        if std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&data[..]), &mut out).is_ok() {
            data = out;
        }
    }
    if data.len() < 8 || obj::find(&data[..data.len().min(1024)], b"%PDF-").is_none() {
        bail!("{} doesn't look like a PDF (no %PDF- header in the first 1 KB)", path.display());
    }
    Ok(Pdf::parse_with_password(data, PASSWORD.get().map(|p| p.as_bytes()).unwrap_or(b"")))
}

fn when_of(info: &std::collections::BTreeMap<String, String>) -> String {
    info.get("ModDate").or(info.get("CreationDate")).and_then(|d| meta::pdf_date(d)).map(|d| d.format("%Y-%m-%d %H:%M %:z").to_string()).unwrap_or_else(|| "—".into())
}

/// Something someone tried to remove, recovered.
#[derive(Serialize, Clone)]
struct Recovered {
    how: String,
    page: usize,
    text: String,
    context: String,
    detail: String,
}

#[derive(Serialize)]
struct Report {
    file: String,
    sha256: String,
    bytes: usize,
    pdf_version: String,
    encrypted: bool,
    rebuilt_xref: bool,
    structure_notes: Vec<String>,
    recovered: Vec<Recovered>,
    hidden: Vec<hidden::Hidden>,
    ocr_pages: Vec<usize>,
    revisions: Vec<revisions::RevInfo>,
    leftovers: Vec<orphans::Orphan>,
    traces: meta::Traces,
}

/// Letters and digits only, lowercased: for comparing text laid out differently.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}

/// Text decoded with the wrong font comes out as symbols and replacement characters.
fn readable(s: &str) -> bool {
    let total = s.chars().filter(|c| !c.is_whitespace()).count();
    let good = s.chars().filter(|c| c.is_alphanumeric() || ".,;:'\"()-–—$%&/?!".contains(*c)).count();
    total > 0 && good * 10 >= total * 8 && !s.contains('\u{FFFD}')
}

fn analyse(pdf: &Pdf, path: &Path) -> Report {
    let scanned = revisions::scan(pdf);
    let last = pdf.last();
    let final_text: std::collections::HashSet<String> = scanned.text[last].iter().flatten().cloned().collect();
    let final_norm: std::collections::HashSet<String> = scanned.text.iter().flatten().flatten().map(|l| norm(l)).filter(|l| !l.is_empty()).collect();
    let mut recovered = Vec::new();
    // 1. Failed redactions in the final file.
    let final_hidden = scanned.hidden[last].clone();
    for h in final_hidden.iter().filter(|h| h.kind.rank() <= 1) {
        recovered.push(Recovered { how: h.kind.label().into(), page: h.page, text: h.text.clone(), context: h.context.clone(), detail: h.detail.clone() });
    }
    // 2. Text removed by a later save: still in the earlier revision.
    for r in &scanned.revs {
        for c in &r.removed {
            let gone_for_good = !final_text.contains(&c.line.replace(['⟦', '⟧'], ""));
            if gone_for_good {
                let when = when_of(&r.info);
                let how = if r.pages_removed.is_empty() { format!("removed in revision {}", r.n) } else { format!("removed in revision {} (pages deleted: {})", r.n, r.pages_removed.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")) };
                recovered.push(Recovered { how, page: c.page, text: c.words.clone(), context: c.line.clone(), detail: format!("revision {} still holds it; saved {when}", r.n - 1) });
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
                recovered.push(Recovered { how: format!("left behind in object {}", o.num), page: 0, text: l.clone(), context: format!("⟦{l}⟧"), detail: format!("{} that nothing in the document uses any more", o.what) });
            }
        }
    }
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
    }
}

fn run_dig(file: &Path, extract: Option<&Path>, json: bool, all: bool, ui: &Ui) -> Result<()> {
    ui.banner("PDF archaeology");
    let pdf = load(file)?;
    if pdf.locked() {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ui.step(1, 2, "file", &format!("{name}  ·  {}  ·  PDF {}", size(pdf.data.len()), pdf.version));
        ui.step(2, 2, "structure", &format!("{}  ·  {} inside", plural(pdf.bodies.len(), "object", "objects"), plural(pdf.revs.len(), "version", "versions")));
        for n in &pdf.notes {
            ui.note(n);
        }
        println!();
        let mut lines = vec![format!("{} saved in this file; their contents are encrypted.", plural(pdf.revs.len(), "version is", "versions are"))];
        lines.push("Run again with --password to dig into them.".into());
        ui.boxed("33", "LOCKED  ·  A PASSWORD IS NEEDED TO READ THE CONTENTS", &lines);
        if json {
            println!("{}", serde_json::json!({"file": file.display().to_string(), "locked": true, "versions": pdf.revs.len(), "notes": pdf.notes}));
        }
        return Ok(());
    }
    let rep = analyse(&pdf, file);
    if let Some(dir) = extract {
        write_extract(&pdf, &rep, dir)?;
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&rep)?);
        return Ok(());
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    ui.step(1, 5, "file", &format!("{name}  ·  {}  ·  PDF {}", size(rep.bytes), rep.pdf_version));
    ui.note(&format!("sha256 {}", rep.sha256));
    let nrev = rep.revisions.len();
    let saves = if nrev == 1 { "saved once, no earlier versions inside".to_string() } else { format!("{nrev} versions inside: the original plus {} incremental {}", nrev - 1, if nrev == 2 { "save" } else { "saves" }) };
    ui.step(2, 5, "structure", &format!("{}  ·  {}", plural(pdf.bodies.len(), "object", "objects"), saves));
    for n in &rep.structure_notes {
        ui.note(n);
    }
    if pdf.locked() {
        ui.note("without the password only the file's structure can be read; text, streams and metadata stay encrypted");
    }
    let pages_final = rep.revisions.last().map(|r| r.pages).unwrap_or(0);
    ui.step(3, 5, "pages", &format!("{} in the current version{}", plural(pages_final, "page", "pages"), if rep.ocr_pages.is_empty() { String::new() } else { format!(" ({} scanned with a text layer)", rep.ocr_pages.len()) }));
    let n_hidden = rep.hidden.len();
    ui.step(4, 5, "text", &format!("{} recovered  ·  {} hidden in plain sight  ·  {}", plural(rep.recovered.len(), "passage", "passages"), n_hidden, plural(rep.leftovers.len(), "leftover object", "leftover objects")));
    let t = &rep.traces;
    ui.step(5, 5, "traces", &format!("{} on the timeline  ·  {} comments  ·  {} attachments  ·  {} photos with EXIF", t.timeline.len(), t.notes.len(), t.attachments.len(), t.photos.len()));
    println!();

    // Headline.
    let mut head = Vec::new();
    let label;
    let code;
    if rep.recovered.is_empty() && rep.hidden.is_empty() {
        label = "NOTHING HIDDEN OR REMOVED FOUND".to_string();
        code = "32";
        head.push(if nrev > 1 { format!("{} earlier versions checked; no text was taken out between them.", nrev - 1) } else { "One version only; no covered, invisible or leftover text.".to_string() });
    } else {
        let n = rep.recovered.len();
        let only_labels = n == 0 && rep.hidden.iter().all(|h| h.kind == Kind::CoveredLabel);
        label = if n > 0 {
            format!("{} RECOVERED  ·  TEXT SOMEONE TRIED TO REMOVE", plural(n, "PASSAGE", "PASSAGES"))
        } else if only_labels {
            "NO REDACTED CONTENT RECOVERED  ·  ONLY OLD LABELS UNDER BOXES".into()
        } else {
            "TEXT HIDDEN IN PLAIN SIGHT".into()
        };
        code = if only_labels { "33" } else { "1;91" };
        if only_labels {
            head.push(format!("{} sit under newer redaction boxes.", plural(rep.hidden.len(), "redaction label", "redaction labels")));
            head.push("The redactions were re-labelled; the text they hide was removed properly.".into());
        }
        for r in rep.recovered.iter().take(6) {
            let pg = if r.page > 0 { format!("p{} ", r.page) } else { String::new() };
            head.push(format!("{}{}", ui.c("2", &format!("{pg}{}: ", r.how)), ui.c("1;93", &clip(&r.text, 70))));
        }
        if n > 6 {
            head.push(ui.c("2", &format!("… and {} more below", n - 6)));
        }
        if n == 0 && !only_labels {
            for h in rep.hidden.iter().take(6) {
                head.push(format!("{}{}", ui.c("2", &format!("p{} {}: ", h.page, h.kind.label())), ui.c("1;93", &clip(&h.text, 70))));
            }
        }
    }
    ui.boxed(code, &label, &head);

    if !rep.recovered.is_empty() {
        ui.section("RECOVERED");
        for (i, r) in rep.recovered.iter().enumerate() {
            let pg = if r.page > 0 { format!("page {}  ·  ", r.page) } else { String::new() };
            println!("  {:>3}  {}", ui.c("1", &(i + 1).to_string()), ui.c("36", &format!("{pg}{}", r.how)));
            println!("       {}", ui.marked(&clip(&r.context, 160)));
            println!("       {}", ui.c("2", &r.detail));
        }
    }
    if !rep.hidden.is_empty() {
        ui.section("HIDDEN IN PLAIN SIGHT  (in the current version, but no reader sees it)");
        for h in rep.hidden.iter().take(if all { usize::MAX } else { 20 }) {
            println!("   {}  {}", ui.c("36", &format!("p{:<3} {:<22}", h.page, h.kind.label())), ui.marked(&clip(&h.context, 120)));
            if all {
                println!("        {}", ui.c("2", &h.detail));
            }
        }
        if !all && rep.hidden.len() > 20 {
            println!("   {}", ui.c("2", &format!("… {} more (--all)", rep.hidden.len() - 20)));
        }
    }
    if !rep.ocr_pages.is_empty() {
        println!();
        let (n, verb) = if rep.ocr_pages.len() == 1 { ("page", "is a scan") } else { ("pages", "are scans") };
        let list = rep.ocr_pages.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ");
        println!("  {}", ui.c("2", &format!("{n} {list} {verb} with an invisible text layer for search; that layer is normal and not counted as hidden")));
    }

    // Revisions.
    ui.section(&format!("VERSIONS  ({})", nrev));
    println!("   {}", ui.c("2", &format!("{:<3} {:<24} {:>9}  {:<5}  {}", "#", "saved", "size", "pages", "what changed")));
    for r in &rep.revisions {
        let mut what: Vec<String> = Vec::new();
        if r.n == 1 {
            let tool = [r.info.get("Creator"), r.info.get("Producer")].iter().flatten().map(|s| s.as_str()).collect::<Vec<_>>().join(" → ");
            what.push(if tool.is_empty() { "the original".into() } else { format!("the original, from {}", clip(&tool, 60)) });
        } else {
            if !r.removed.is_empty() {
                what.push(plural(r.removed.len(), "passage removed", "passages removed"));
            }
            if !r.added.is_empty() {
                what.push(plural(r.added.len(), "passage added", "passages added"));
            }
            if !r.pages_removed.is_empty() {
                what.push(format!("deleted page {}", r.pages_removed.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")));
            }
            if !r.pages_added.is_empty() {
                what.push(format!("added page {}", r.pages_added.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")));
            }
            if r.annotations_added > 0 {
                what.push(plural(r.annotations_added, "annotation added", "annotations added"));
            }
            if r.annotations_removed > 0 {
                what.push(plural(r.annotations_removed, "annotation removed", "annotations removed"));
            }
            for (k, a, b) in &r.info_changes {
                if k == "ModDate" {
                    continue;
                }
                what.push(format!("{k}: {} → {}", if a.is_empty() { "—".into() } else { clip(a, 30) }, if b.is_empty() { "—".into() } else { clip(b, 30) }));
            }
            if what.is_empty() {
                what.push(format!("{} objects changed, {} new (no visible text change)", r.objects_changed, r.objects_new));
            }
        }
        if let Some(s) = &r.signed {
            what.push(ui.c("1;92", &format!("signed by {}", if s.name.is_empty() { "an unnamed signer" } else { &s.name })));
        }
        let sz = if r.n == 1 { size(r.bytes_added) } else { format!("+{}", size(r.bytes_added)) };
        println!("   {:<3} {:<24} {:>9}  {:<5}  {}", r.n, when_of(&r.info), sz, r.pages, what.join("  ·  "));
    }
    if let Some(s) = t.signatures.iter().find(|s| s.changed_after) {
        println!("   {}", ui.c("1;91", &format!("the file was changed after it was signed by {}: everything past byte {} is unsigned", if s.name.is_empty() { "the signer" } else { &s.name }, thousands(s.covers))));
    }
    if nrev > 1 {
        println!("   {}", ui.c("2", &format!("each earlier version is a complete PDF inside this one: palimpsest revisions {} DIR", shell_quote(&rep.file))));
    }

    // Leftovers.
    if !rep.leftovers.is_empty() {
        ui.section(&format!("LEFT BEHIND  ({} objects nothing in the document uses)", rep.leftovers.len()));
        let interesting: Vec<&orphans::Orphan> = rep.leftovers.iter().filter(|o| all || !o.text.is_empty() || o.image.is_some()).collect();
        for o in interesting.iter().take(if all { usize::MAX } else { 12 }) {
            let why = match o.why {
                orphans::Why::Unreferenced => "unused",
                orphans::Why::Unlisted => "unlisted",
            };
            println!("   {}  {}  {} ({})", ui.c("36", &format!("obj {:<5}", o.num)), ui.c("2", &format!("{why:<8}")), o.what, size(o.bytes));
            for l in o.text.iter().take(if all { 50 } else { 3 }) {
                println!("               {}", ui.c("2", &clip(l, 110)));
            }
            if !all && o.text.len() > 3 {
                println!("               {}", ui.c("2", &format!("… {} more lines", o.text.len() - 3)));
            }
        }
        let rest = rep.leftovers.len() - interesting.len().min(if all { usize::MAX } else { 12 });
        if rest > 0 {
            println!("   {}", ui.c("2", &format!("… {} more without text (--all lists them; --extract saves them)", rest)));
        }
    }

    // People, software, traces.
    ui.section("PEOPLE, SOFTWARE AND TRACES");
    let row = |k: &str, v: String| println!("   {}  {}", ui.c("36", &format!("{k:<12}")), v);
    let mut authors: Vec<String> = Vec::new();
    for r in &rep.revisions {
        if let Some(a) = r.info.get("Author")
            && !authors.contains(a) {
                authors.push(a.clone());
            }
    }
    if let Some(x) = t.xmp.as_ref().and_then(|x| x.fields.get("dc:creator"))
        && !authors.contains(x) {
            authors.push(format!("{x} (XMP)"));
        }
    if !authors.is_empty() {
        row("author", authors.join("  →  "));
    }
    let mut tools: Vec<String> = Vec::new();
    for r in &rep.revisions {
        for k in ["Creator", "Producer"] {
            if let Some(v) = r.info.get(k)
                && !tools.contains(v) {
                    tools.push(v.clone());
                }
        }
    }
    if let Some(x) = &t.xmp {
        for v in x.fields.get("xmp:CreatorTool").into_iter().chain(x.fields.get("pdf:Producer")).chain(x.history.iter().map(|h| &h.2)) {
            if !v.is_empty() && !tools.contains(v) {
                tools.push(v.clone());
            }
        }
    }
    if !tools.is_empty() {
        row("software", tools.join("  ·  "));
    }
    for (k, a, b) in &t.disagreements {
        row("mismatch", format!("{k} is \"{}\" in the document info but \"{}\" in the XMP metadata", clip(a, 50), clip(b, 50)));
    }
    if let Some(x) = &t.xmp {
        for k in ["xmpMM:DocumentID", "xmpMM:OriginalDocumentID", "xmpMM:DerivedFrom", "pdfx:Company", "pdfx:SourceModified", "pdfx:Comments"] {
            if let Some(v) = x.fields.get(k) {
                row(k.split(':').next_back().unwrap_or(k), clip(v, 100));
            }
        }
    }
    if let Some((a, b)) = &t.id {
        row("file ID", if a == b { format!("{a} (unchanged since it was first written)") } else { format!("{a} → {b} (changed after it was first written)") });
    }
    for n in t.notes.iter().filter(|n| !n.text.is_empty()).take(if all { usize::MAX } else { 10 }) {
        let who = if n.author.is_empty() { "unsigned".to_string() } else { n.author.clone() };
        row("comment", format!("p{} {} by {}{}: \"{}\"", n.page, n.kind, who, if n.hidden { " (hidden)" } else { "" }, clip(&n.text, 90)));
    }
    for (name, v, hidden) in &t.fields {
        row("form field", format!("{name} = \"{}\"{}", clip(v, 80), if *hidden { "  (hidden field)" } else { "" }));
    }
    for a in &t.attachments {
        row("attachment", format!("{} ({}){}", a.name, size(a.size), if a.description.is_empty() || a.description == a.name { String::new() } else { format!(" — {}", clip(&a.description, 60)) }));
    }
    for p in &t.photos {
        let gps = p.gps.map(|(la, lo)| format!("  ·  GPS {:.5}°{} {:.5}°{}", la.abs(), if la >= 0.0 { 'N' } else { 'S' }, lo.abs(), if lo >= 0.0 { 'E' } else { 'W' })).unwrap_or_default();
        let pg = p.page.map(|x| format!("p{x} ")).unwrap_or_default();
        row("photo", format!("{pg}image {}: {}{}{}{}", p.object, if p.camera.is_empty() { "camera unknown".to_string() } else { p.camera.clone() }, if p.taken.is_empty() { String::new() } else { format!("  ·  taken {}", p.taken) }, gps, if p.software.is_empty() { String::new() } else { format!("  ·  {}", p.software) }));
    }
    for (u_page, u) in t.links.iter().take(if all { usize::MAX } else { 8 }) {
        row("link", format!("p{u_page} {}", clip(u, 100)));
    }
    for (where_, code) in &t.scripts {
        row("script", format!("{where_}: {}", clip(code, 90)));
    }
    if !t.off_layers.is_empty() {
        row("layers off", t.off_layers.join(", "));
    }
    if t.thumbnails > 0 {
        row("thumbnails", format!("{} pages carry a stored thumbnail image (it can show the page as it was before later edits)", t.thumbnails));
    }
    for (app, bytes) in &t.piece_info {
        row("private data", format!("{app} saved its own data inside the PDF ({}); editors like Illustrator keep the full original artwork here", size(*bytes)));
    }
    if all && !t.fonts.is_empty() {
        row("fonts", t.fonts.join(", "));
    }

    if !t.timeline.is_empty() {
        ui.section("TIMELINE");
        for e in t.timeline.iter().take(if all { usize::MAX } else { 25 }) {
            let when = if e.zoneless { e.when.format("%Y-%m-%d %H:%M:%S (no zone)").to_string() } else { e.when.format("%Y-%m-%d %H:%M:%S %:z").to_string() };
            println!("   {}  {}  {}", ui.c("36", &when), e.what, ui.c("2", &format!("[{}]", e.source)));
        }
        println!("   {}", ui.c("2", "dates are what the software recorded; clocks can be wrong and metadata can be edited"));
    }
    if let Some(dir) = extract {
        println!();
        println!("  {} {}", ui.c("1;92", "extracted to"), dir.display());
    } else if !rep.recovered.is_empty() || nrev > 1 || !rep.leftovers.is_empty() {
        println!();
        println!("  {}", ui.c("2", &format!("save it all (earlier versions, recovered text, images, attachments): palimpsest dig {} --extract DIR", shell_quote(&rep.file))));
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)) { s.to_string() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

fn safe_name(s: &str) -> String {
    let n: String = s.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    let n = n.trim_start_matches('.').to_string();
    if n.is_empty() { "unnamed".into() } else { n.chars().take(120).collect() }
}

fn write_extract(pdf: &Pdf, rep: &Report, dir: &Path) -> Result<()> {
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

fn pick_rev(pdf: &Pdf, n: Option<usize>) -> Result<usize> {
    let count = pdf.revs.len();
    match n {
        None => Ok(count - 1),
        Some(n) if n >= 1 && n <= count => Ok(n - 1),
        Some(n) => bail!("there is no revision {n}: this file has {count} (1 = the original)"),
    }
}

fn run_text(file: &Path, rev: Option<usize>, ui: &Ui) -> Result<()> {
    let pdf = load(file)?;
    let r = pick_rev(&pdf, rev)?;
    for (i, (_, d)) in pdf.pages(r).iter().enumerate() {
        let s = hidden::scan_page(&pdf, r, i + 1, d);
        println!("{}", ui.c("2", &format!("──── page {} ────", i + 1)));
        for l in &s.visible_lines {
            println!("{l}");
        }
        for h in &s.hidden {
            if h.kind == Kind::Invisible && s.ocr {
                continue;
            }
            println!("{}", ui.c("1;93", &format!("[{}] {}", h.kind.label(), h.context)));
        }
    }
    Ok(())
}

fn run_diff(file: &Path, from: Option<usize>, to: Option<usize>, ui: &Ui) -> Result<()> {
    let pdf = load(file)?;
    let a = pick_rev(&pdf, Some(from.unwrap_or(1)))?;
    let b = pick_rev(&pdf, to)?;
    if pdf.revs.len() == 1 {
        println!("only one version in this file: nothing to compare");
        return Ok(());
    }
    let text = |r: usize| -> Vec<Vec<String>> { pdf.pages(r).iter().enumerate().map(|(i, (_, d))| hidden::scan_page(&pdf, r, i + 1, d).all_lines).collect() };
    let (removed, added) = revisions::diff_text(&text(a), &text(b));
    println!("{}", ui.c("1", &format!("revision {} → revision {}", a + 1, b + 1)));
    if removed.is_empty() && added.is_empty() {
        println!("no text changed");
    }
    for c in &removed {
        println!("{} {}", ui.c("1;91", &format!("- p{:<3}", c.page)), ui.marked(&c.line));
    }
    for c in &added {
        println!("{} {}", ui.c("1;92", &format!("+ p{:<3}", c.page)), ui.marked(&c.line));
    }
    Ok(())
}

fn run_revisions(file: &Path, out: &Path) -> Result<()> {
    let pdf = load(file)?;
    std::fs::create_dir_all(out)?;
    for r in 0..pdf.revs.len() {
        let p = out.join(format!("rev-{}.pdf", r + 1));
        std::fs::write(&p, pdf.revision_bytes(r))?;
        let info = meta::info_map(&pdf, r);
        println!("{}  {}  {} pages  saved {}", p.display(), size(pdf.revs[r].end), pdf.pages(r).len(), when_of(&info));
    }
    Ok(())
}

fn run_show(file: &Path, num: u32, rev: Option<usize>, out: Option<&Path>) -> Result<()> {
    let pdf = load(file)?;
    let r = pick_rev(&pdf, rev)?;
    // Where this object has been.
    let mut history = Vec::new();
    for (i, rv) in pdf.revs.iter().enumerate() {
        if let Some(e) = rv.map.get(&num) {
            history.push(format!("rev {}: {}", i + 1, match e {
                doc::Entry::At(o, g) => format!("at byte {o} (generation {g})"),
                doc::Entry::In(s, k) => format!("inside object stream {s}, #{k}"),
                doc::Entry::Free(_) => "deleted".into(),
            }));
        }
    }
    let copies = pdf.bodies.iter().filter(|b| b.num == num).count();
    println!("object {num}: {}  ·  {} in the file", if history.is_empty() { "not in any cross-reference".into() } else { history.join("; ") }, plural(copies, "copy", "copies"));
    let o = match pdf.get(r, num) {
        Some(o) => o,
        None => {
            let b = pdf.bodies.iter().rev().find(|b| b.num == num && b.packed.is_none()).context("no such object")?;
            std::rc::Rc::new(pdf.raw_at(b.start).context("unreadable")?.obj)
        }
    };
    println!("{o}");
    if let Some(s) = o.as_stream() {
        let d = pdf.decode(s);
        if let filters::Decoded::Partial(_, why) = &d {
            eprintln!("(stream only partly decoded: {why})");
        }
        let bytes = d.bytes();
        if let Some(p) = out {
            std::fs::write(p, bytes)?;
            println!("wrote {} to {}", size(bytes.len()), p.display());
        } else {
            let printable = bytes.iter().filter(|&&c| c == b'\n' || c == b'\r' || c == b'\t' || (32..127).contains(&c)).count();
            if bytes.is_empty() || printable * 100 / bytes.len().max(1) > 85 {
                println!("{}", String::from_utf8_lossy(bytes));
            } else {
                for chunk in bytes.chunks(16).take(32) {
                    println!("{}", chunk.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
                }
                if bytes.len() > 512 {
                    println!("… {} (use --out FILE)", size(bytes.len()));
                }
            }
        }
    }
    Ok(())
}

fn run_update(check_only: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    match update::check()? {
        None => println!("palimpsest {current} is the latest."),
        Some(u) if check_only => println!("palimpsest {} is available (you have {current}). Run `palimpsest update`.", u.version),
        Some(u) => {
            println!("downloading palimpsest {}…", u.version);
            update::install(&u)?;
            println!("updated {current} → {}.", u.version);
        }
    }
    Ok(())
}

fn main() {
    // `palimpsest FILE` is short for `palimpsest dig FILE`.
    let mut args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let commands = ["dig", "text", "diff", "revisions", "show", "update", "help"];
    let mut k = 1;
    while k < args.len() {
        let a = args[k].to_string_lossy().into_owned();
        if a == "--password" {
            k += 2;
            continue;
        }
        if a.starts_with('-') {
            k += 1;
            continue;
        }
        if !commands.contains(&a.as_str()) {
            args.insert(k, "dig".into());
        }
        break;
    }
    let cli = Cli::parse_from(args);
    let _ = PASSWORD.set(cli.password.clone());
    let json = matches!(&cli.cmd, Cmd::Dig { json: true, .. });
    let ui = Ui { color: !cli.plain && std::io::stdout().is_terminal(), quiet: json };
    let r = match &cli.cmd {
        Cmd::Dig { file, extract, json, all } => run_dig(file, extract.as_deref(), *json, *all, &ui),
        Cmd::Text { file, rev } => run_text(file, *rev, &ui),
        Cmd::Diff { file, from, to } => run_diff(file, *from, *to, &ui),
        Cmd::Revisions { file, out } => run_revisions(file, out),
        Cmd::Show { file, object, rev, out } => run_show(file, *object, *rev, out.as_deref()),
        Cmd::Update { check } => run_update(*check),
    };
    if let Err(e) = r {
        eprintln!("palimpsest: {e:#}");
        std::process::exit(1);
    }
}
