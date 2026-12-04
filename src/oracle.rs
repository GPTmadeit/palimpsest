//! What a proper redaction still gives away.
//!
//! When a redaction is applied properly, the text is gone. But two things usually stay:
//!
//! - **The hole's size.** The words either side keep their positions, so the gap between them is
//!   exactly the width of the removed text in that font, to a hundredth of a point. Fonts give
//!   every letter its own width, so only some names fit.
//! - **The letters.** An embedded font subset carries only the glyphs the document used when it
//!   was written. Redaction tools rarely re-subset, so letters that only the removed text used
//!   are still in the font ("ghost letters"). A candidate for the hole must be drawable with the
//!   font, and is far likelier if it uses those letters.
//!
//! This is the attack described by Bland, Iyer and Levchenko, "Story Beyond the Eye: Glyph
//! Positions Break PDF Text Redaction" (PETS 2023), reduced to its simplest, checkable form.

use crate::content::{PaintKind, Rect};
use crate::hidden::PageScan;
use crate::layout;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const FIRST: &str = include_str!("data/first.txt");
pub const LAST: &str = include_str!("data/last.txt");

/// Widths, in points on the page, of what a font draws at one particular size.
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub chars: HashMap<char, f64>,
    pub tc: f64,
    pub tw: f64,
    /// A space's width when the subset has no space glyph.
    pub space: f64,
}

impl Metrics {
    /// None when the font can't draw one of the characters.
    pub fn width(&self, s: &str) -> Option<f64> {
        let mut w = 0.0;
        for c in s.chars() {
            if c == ' ' {
                w += self.chars.get(&' ').copied().unwrap_or(self.space) + self.tw + self.tc;
            } else {
                w += self.chars.get(&c)? + self.tc;
            }
        }
        Some(w)
    }
}

/// A properly applied redaction: a dark box with nothing under it, on a line of text.
#[derive(Clone, Debug, Serialize)]
pub struct Slot {
    pub page: usize,
    pub rect: [f64; 4],
    /// The font of the text around it, without the subset tag.
    pub font: String,
    /// Text height in points.
    pub size: f64,
    /// The width of the removed text, in points.
    pub width: f64,
    /// Measured from the words either side (exact), rather than from the box (approximate).
    pub by_gap: bool,
    pub before: String,
    pub after: String,
    /// About how many characters of this font fill it.
    pub letters: (usize, usize),
    pub fits: Vec<Fit>,
    /// How many candidates were tried, and how many fit (`fits` keeps the best few).
    pub tried: usize,
    pub matched: usize,
    #[serde(skip)]
    pub metrics: Metrics,
    /// Ghost letters of its font.
    pub ghosts: Vec<char>,
    /// The only redaction in its font: if the ghost letters came from removed text, they came
    /// from this one, so a candidate must contain them all.
    pub sole: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fit {
    pub text: String,
    pub width: f64,
    /// Points off the measured width.
    pub off: f64,
    pub source: String,
    /// How many of the font's ghost letters it uses.
    pub ghosts: usize,
}

/// Letters a subset font carries that no text in the document draws.
#[derive(Clone, Debug, Serialize)]
pub struct Ghost {
    pub font: String,
    pub letters: Vec<String>,
    /// Everything the font carries, for display.
    pub carried: Vec<String>,
    pub pages: Vec<usize>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Oracle {
    pub slots: Vec<Slot>,
    pub ghosts: Vec<Ghost>,
}

#[derive(Default)]
struct FontFacts {
    carried: BTreeMap<String, f64>,
    used: BTreeSet<String>,
    pages: BTreeSet<usize>,
}

/// Collected page by page while the final version is read.
#[derive(Default)]
pub struct Facts {
    slots: Vec<(Slot, String)>,
    fonts: BTreeMap<String, FontFacts>,
}

/// Note what this page shows: its sealed redactions, and which letters each subset font carries
/// and draws.
pub fn page_facts(s: &PageScan, n: usize, facts: &mut Facts) {
    let page = &s.page;
    for (i, f) in page.fonts.iter().enumerate() {
        if !f.is_subset() || f.type3.is_some() || !f.carried_is_proven() {
            continue;
        }
        let ff = facts.fonts.entry(f.name.clone()).or_default();
        if ff.carried.is_empty() {
            ff.carried = f.carried().into_iter().collect();
        }
        ff.pages.insert(n);
        for g in &page.glyphs {
            if page.runs[g.run].font_ix == Some(i) {
                ff.used.insert(g.text.clone());
                for c in g.text.chars() {
                    ff.used.insert(c.to_string());
                }
            }
        }
    }
    let visible = |i: usize| s.kinds[i].is_none() && !page.glyphs[i].text.trim().is_empty();
    let mut seen: Vec<Rect> = Vec::new();
    for p in &page.paints {
        let dark = match &p.kind {
            PaintKind::Box => p.fill.is_some_and(|f| f < 0.3),
            PaintKind::Image { dark, .. } => *dark,
            PaintKind::Annotation(a) => a != "Widget" && p.fill.is_some_and(|f| f < 0.3),
        };
        let r = p.rect;
        if !dark || p.alpha < 0.8 || p.off_layer.is_some() || r.h() < 3.0 || r.h() > 72.0 || r.w() < 4.0 {
            continue;
        }
        if seen.iter().any(|q| (q.x0 - r.x0).abs() < 1.0 && (q.x1 - r.x1).abs() < 1.0 && (q.y0 - r.y0).abs() < 1.0) {
            continue;
        }
        // Text under it or on it (a failed redaction, a highlighter) is recovered elsewhere.
        let inside: Vec<usize> = (0..page.glyphs.len()).filter(|&i| page.glyphs[i].rect.inside_share(&r) > 0.5 && !page.glyphs[i].text.trim().is_empty()).collect();
        if inside.iter().map(|&i| page.glyphs[i].text.chars().filter(|c| c.is_alphanumeric()).count()).sum::<usize>() >= 2 {
            continue;
        }
        let on_line: Vec<usize> = (0..page.glyphs.len())
            .filter(|&i| {
                let g = &page.glyphs[i];
                let size = page.runs[g.run].size;
                let overlap = g.rect.y1.min(r.y1) - g.rect.y0.max(r.y0);
                // Body text the box's height, not footnote markers beside it.
                visible(i) && size > r.h() * 0.6 && size < r.h() * 1.6 && overlap > g.rect.h() * 0.5
            })
            .collect();
        let left = on_line.iter().copied().filter(|&i| {
            let g = &page.glyphs[i];
            let sz = page.runs[g.run].size;
            (g.rect.x0 + g.rect.x1) / 2.0 < r.x0 && g.rect.x1 <= r.x0 + sz * 0.35 && r.x0 - g.rect.x1 < sz * 2.5
        }).max_by(|&a, &b| page.glyphs[a].rect.x1.total_cmp(&page.glyphs[b].rect.x1));
        let right = on_line.iter().copied().filter(|&i| {
            let g = &page.glyphs[i];
            let sz = page.runs[g.run].size;
            (g.rect.x0 + g.rect.x1) / 2.0 > r.x1 && g.rect.x0 >= r.x1 - sz * 0.35 && g.rect.x0 - r.x1 < sz * 2.5
        }).min_by(|&a, &b| page.glyphs[a].rect.x0.total_cmp(&page.glyphs[b].rect.x0));
        let Some(anchor) = left.or(right) else { continue };
        let run = &page.runs[page.glyphs[anchor].run];
        let Some(fi) = run.font_ix else { continue };
        let font = &page.fonts[fi];
        if font.type3.is_some() || run.em <= 0.0 {
            continue;
        }
        let by_gap = match (left, right) {
            (Some(a), Some(b)) => {
                let (ga, gb) = (&page.glyphs[a], &page.glyphs[b]);
                // Stray punctuation inside the box means the tool moved the text after it.
                inside.is_empty() && page.runs[gb.run].font_ix == Some(fi) && (ga.rect.y0 - gb.rect.y0).abs() < run.size * 0.15 && gb.rect.x0 > ga.rect.x1
            }
            _ => false,
        };
        let width = if by_gap { page.glyphs[right.unwrap()].rect.x0 - page.glyphs[left.unwrap()].rect.x1 } else { r.w() };
        let mut chars = HashMap::new();
        for (t, w) in font.carried() {
            let mut cs = t.chars();
            if let (Some(c), None) = (cs.next(), cs.next()) {
                chars.entry(c).or_insert(w / 1000.0 * run.em);
            }
        }
        if chars.len() < 3 {
            continue;
        }
        let mut metrics = Metrics { chars, tc: run.tc, tw: run.tw, space: 0.278 * run.em };
        // Justified lines stretch their spaces. Measure by how much, from the visible gaps
        // between words on this line in this font.
        let mut row: Vec<usize> = on_line.iter().copied().filter(|&i| page.runs[page.glyphs[i].run].font_ix == Some(fi)).collect();
        row.sort_by(|&a, &b| page.glyphs[a].rect.x0.total_cmp(&page.glyphs[b].rect.x0));
        let nominal = metrics.width(" ").unwrap_or(0.0) + metrics.tc;
        let mut stretch: Vec<f64> = row
            .windows(2)
            .map(|w| page.glyphs[w[1]].rect.x0 - page.glyphs[w[0]].rect.x1)
            .filter(|g| *g > nominal * 0.6 && *g < nominal * 3.5)
            .map(|g| g - nominal)
            .collect();
        stretch.sort_by(f64::total_cmp);
        let stretched = if stretch.len() >= 2 { stretch[stretch.len() / 2] } else { 0.0 };
        if stretched.abs() > 0.05 {
            metrics.tw += stretched;
        }
        let lower: Vec<f64> = ('a'..='z').filter_map(|c| metrics.chars.get(&c).copied()).collect();
        let avg = if lower.len() >= 5 { lower.iter().sum::<f64>() / lower.len() as f64 } else { 0.5 * run.em };
        let est = width / (avg + metrics.tc).max(0.01);
        let letters = ((est * 0.85).round().max(1.0) as usize, (est * 1.15).round().max(1.0) as usize);
        // Context: the visible words either side on the same line.
        let mut lhs: Vec<usize> = on_line.iter().copied().filter(|&i| page.glyphs[i].rect.x1 <= r.x0 + run.size * 0.35).collect();
        let mut rhs: Vec<usize> = on_line.iter().copied().filter(|&i| page.glyphs[i].rect.x0 >= r.x1 - run.size * 0.35).collect();
        lhs.sort_by(|&a, &b| page.glyphs[a].rect.x0.total_cmp(&page.glyphs[b].rect.x0));
        rhs.sort_by(|&a, &b| page.glyphs[a].rect.x0.total_cmp(&page.glyphs[b].rect.x0));
        let before = tail(&layout::join(page, &lhs), 48);
        let after = head(&layout::join(page, &rhs), 48);
        seen.push(r);
        facts.slots.push((
            Slot { page: n, rect: [r.x0, r.y0, r.x1, r.y1], font: font.family(), size: run.size, width, by_gap, before, after, letters, fits: Vec::new(), tried: 0, matched: 0, metrics, ghosts: Vec::new(), sole: false },
            font.name.clone(),
        ));
    }
}

fn tail(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n { s.to_string() } else { format!("…{}", c[c.len() - n..].iter().collect::<String>().trim_start()) }
}

fn head(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= n { s.to_string() } else { format!("{}…", c[..n].iter().collect::<String>().trim_end()) }
}

/// Candidates: (text, where it came from).
pub fn candidates(text: &[Vec<Vec<String>>], guesses: &[String], known: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut have: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut add = |t: String, src: String, out: &mut Vec<(String, String)>| {
        let t = t.trim().to_string();
        if t.chars().count() >= 2 && have.insert(t.clone()) {
            out.push((t, src));
        }
    };
    for g in guesses {
        add(g.clone(), "your list".into(), &mut out);
    }
    for (t, src) in known {
        add(t.clone(), src.clone(), &mut out);
    }
    // Names and words the document itself uses anywhere, in any version.
    let word = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '\'' && c != '-').trim_end_matches(['.', '\'']).to_string();
    for rev in text.iter().rev() {
        for (p, lines) in rev.iter().enumerate() {
            for l in lines {
                let toks: Vec<String> = l.split_whitespace().map(word).filter(|w| !w.is_empty()).collect();
                // Name-like: Title-case words of letters (initials allowed), not headings.
                let name = |w: &String| {
                    let mut cs = w.chars();
                    cs.next().is_some_and(|c| c.is_uppercase())
                        && w.chars().all(|c| c.is_alphabetic() || c == '.' || c == '\'' || c == '-' || c == '’')
                        && (w.chars().skip(1).any(|c| c.is_lowercase()) || (w.len() == 2 && w.ends_with('.')))
                };
                const SMALL: &[&str] = &["The", "And", "Of", "Or", "To", "In", "On", "At", "For", "By", "Id", "See", "As", "Re", "Fw", "Fwd", "From", "Sent", "Subject", "Cc", "Bcc", "Date", "With", "This", "That", "But", "If", "It", "He", "She", "We", "They", "His", "Her", "Our", "Its", "An", "A", "I", "Is", "Was", "Are", "Not", "No", "Yes", "Mr", "Ms", "Mrs", "Dr", "Page", "Case", "Document", "Filed", "Exhibit", "Volume", "Section", "Table", "United", "States", "Court", "District"];
                let name = |w: &String| name(w) && !SMALL.contains(&w.trim_end_matches(['.', ',', ':'])) ;
                for i in 0..toks.len() {
                    if name(&toks[i]) && toks[i].chars().count() >= 3 && !toks[i].ends_with('.') {
                        add(toks[i].clone(), format!("a word on page {}", p + 1), &mut out);
                    }
                    for n in 2..=3 {
                        if i + n <= toks.len() && toks[i..i + n].iter().all(name) {
                            add(toks[i..i + n].join(" "), format!("a name on page {}", p + 1), &mut out);
                        }
                    }
                }
                if out.len() > 30_000 {
                    break;
                }
            }
        }
    }
    let firsts: Vec<&str> = FIRST.split_whitespace().collect();
    let lasts: Vec<&str> = LAST.split_whitespace().collect();
    for f in &firsts {
        add(f.to_string(), "a common first name".into(), &mut out);
    }
    for l in &lasts {
        add(l.to_string(), "a common surname".into(), &mut out);
    }
    for f in &firsts {
        for l in &lasts {
            add(format!("{f} {l}"), "a common name".into(), &mut out);
        }
    }
    for f in &firsts {
        let i = f.chars().next().unwrap_or('A');
        for l in &lasts {
            add(format!("{i}. {l}"), "a common name".into(), &mut out);
        }
    }
    out
}

/// Which candidates fit this slot, best first.
/// (best fits, candidates tried, candidates that fit).
pub fn fit(slot: &Slot, pool: &[(String, String)], keep: usize) -> (Vec<Fit>, usize, usize) {
    let tol = if slot.by_gap { (slot.width * 0.012).max(0.5) } else { (slot.width * 0.02).max(1.0) };
    let mut fits: Vec<(f64, Fit)> = Vec::new();
    let mut tried = 0;
    for (t, src) in pool {
        let mine = src == "your list" || src.starts_with("recovered");
        // A box is only roughly the text's size: too loose to pick from thousands of names,
        // but enough to check the few someone has reason to suspect.
        if !slot.by_gap && !mine {
            continue;
        }
        let Some(core) = slot.metrics.width(t) else { continue };
        tried += 1;
        let sp = slot.metrics.width(" ").unwrap_or(0.0);
        let variants: &[f64] = if slot.by_gap { &[0.0, 1.0, 2.0] } else { &[0.0] };
        let (w, off) = variants.iter().map(|k| core + k * sp).map(|w| (w, (w - slot.width).abs())).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        if off > tol {
            continue;
        }
        let ghosts = slot.ghosts.iter().filter(|g| t.contains(**g)).count();
        if slot.sole && ghosts < slot.ghosts.len() && !mine {
            continue;
        }
        // Positions are written rounded, and tools disagree about widths by a few thousandths
        // of an em: inside that noise every fit is as good as exact.
        let noise = if slot.by_gap { 0.06 + slot.width * 0.0015 } else { 0.4 };
        let score = (off - noise).max(0.0) / tol - 0.35 * ghosts.min(3) as f64 - if mine { 0.15 } else { 0.0 };
        fits.push((score, Fit { text: t.clone(), width: w, off, source: src.clone(), ghosts }));
    }
    fits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let matched = fits.len();
    (fits.into_iter().take(keep).map(|x| x.1).collect(), tried, matched)
}

/// `known`: text recovered by other means, with where it came from; a fit confirms it.
pub fn finish(facts: Facts, text: &[Vec<Vec<String>>], guesses: &[String], known: &[(String, String)]) -> Oracle {
    let mut ghosts = Vec::new();
    let mut ghost_of: HashMap<String, Vec<char>> = HashMap::new();
    for (name, f) in &facts.fonts {
        // A font that carries all of printable ASCII wasn't cut down to what was used.
        let ascii = f.carried.keys().filter(|c| c.len() == 1 && c.as_bytes()[0].is_ascii_graphic()).count();
        if f.used.is_empty() || f.carried.len() > 400 || ascii >= 90 {
            continue;
        }
        // Dotless i and j are parts of accented letters, embedded with them.
        let letters: Vec<String> = f.carried.keys().filter(|c| c.chars().count() == 1 && c.chars().all(|ch| (ch.is_alphanumeric() || "@+#$%&".contains(ch)) && ch != 'ı' && ch != 'ȷ') && !f.used.contains(*c)).cloned().collect();
        if letters.is_empty() {
            continue;
        }
        ghost_of.insert(name.clone(), letters.iter().filter_map(|l| l.chars().next()).collect());
        let family = if name.len() > 7 && name.as_bytes()[6] == b'+' { name[7..].to_string() } else { name.clone() };
        ghosts.push(Ghost { font: family, letters, carried: f.carried.keys().filter(|c| c.chars().count() == 1 && !c.trim().is_empty()).cloned().collect(), pages: f.pages.iter().copied().collect() });
    }
    let pool = if facts.slots.is_empty() { Vec::new() } else { candidates(text, guesses, known) };
    let mut slots = Vec::new();
    let mut per_font: HashMap<String, usize> = HashMap::new();
    for (_, name) in &facts.slots {
        *per_font.entry(name.clone()).or_default() += 1;
    }
    for (mut s, name) in facts.slots {
        s.ghosts = ghost_of.get(&name).cloned().unwrap_or_default();
        s.sole = per_font.get(&name) == Some(&1) && !s.ghosts.is_empty();
        let (fits, tried, matched) = fit(&s, &pool, 12);
        s.fits = fits;
        s.tried = tried;
        s.matched = matched;
        slots.push(s);
    }
    Oracle { slots, ghosts }
}

#[cfg(test)]
mod tests {
    use crate::doc::Pdf;

    fn oracle(name: &str, guesses: &[&str]) -> super::Oracle {
        let p = Pdf::parse(std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap());
        let rep = crate::analysis::analyse_guessing(&p, std::path::Path::new(name), &guesses.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &|_, _| {});
        rep.oracle
    }

    #[test]
    fn a_sealed_name_is_measured_and_its_letters_linger() {
        let o = oracle("sealed.pdf", &["Kwame Osei", "Kofi Mensah", "Ama Owusu"]);
        // The font still carries K and O, which only the removed name used.
        let g = &o.ghosts[0];
        assert!(g.letters.contains(&"K".to_string()) && g.letters.contains(&"O".to_string()), "{g:?}");
        let s = &o.slots[0];
        assert!(s.by_gap, "{s:?}");
        assert!(s.before.ends_with("was") && s.after.starts_with(", who"), "{s:?}");
        assert_eq!(s.fits[0].text, "Kwame Osei", "{:#?}", s.fits);
        assert!(s.fits[0].off < 0.05);
        // With no list at all: it is the only redaction in its font, so the name must contain
        // both ghost letters. Of the thousands of names the font can draw, only a handful fit
        // the width and contain K and O, and the right one is among them.
        let o = oracle("sealed.pdf", &[]);
        let s = &o.slots[0];
        assert!(s.sole && s.matched <= 20, "{} fit: {:#?}", s.matched, s.fits);
        assert!(s.fits.iter().any(|f| f.text == "Kwame Osei"), "{:#?}", s.fits);
    }

    #[test]
    fn a_redaction_saved_over_is_measured_by_its_box() {
        // The redaction in the final version is real; the name is in revision 1. Its box,
        // drawn by the redaction tool around the old words, fits them.
        let o = oracle("incremental.pdf", &["the day shift manager"]);
        let s = &o.slots[0];
        assert!(s.fits[0].source.starts_with("recovered"), "{:#?}", s.fits);
        assert!(!s.by_gap && s.before.ends_with("leak:"), "{s:?}");
        assert_eq!(s.fits[0].text, "the night shift supervisor, K. Osei", "{:#?}", s.fits);
    }

    #[test]
    fn ordinary_files_have_no_slots_and_no_ghosts() {
        for f in ["blackbox.pdf", "hidden.pdf", "highlighter.pdf", "orphan.pdf"] {
            let o = oracle(f, &[]);
            assert!(o.slots.is_empty(), "{f}: {:?}", o.slots);
            assert!(o.ghosts.is_empty(), "{f}: {:?}", o.ghosts);
        }
    }
}
#[cfg(test)]
mod dbg {
    #[test]
    fn dump() {
        let Ok(path) = std::env::var("PDF") else { return };
        let pg: usize = std::env::var("PG").unwrap().parse().unwrap();
        let p = crate::doc::Pdf::parse(std::fs::read(path).unwrap());
        let r = p.last();
        let pages = p.pages(r);
        let s = crate::hidden::scan_page(&p, r, pg, &pages[pg - 1].1);
        for (i, f) in s.page.fonts.iter().enumerate() {
            let used: std::collections::BTreeSet<String> = s.page.glyphs.iter().filter(|g| s.page.runs[g.run].font_ix == Some(i)).map(|g| g.text.clone()).collect();
            eprintln!("{} proven={} carried={:?}\n   used={:?}", f.name, f.carried_is_proven(), f.carried().iter().map(|x| x.0.clone()).collect::<String>(), used.into_iter().collect::<String>());
        }
    }
}
