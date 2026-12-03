//! Text that is in a page but that no reader sees: under boxes, invisible, white on white,
//! microscopic, off the page, clipped away, in a switched-off layer, or marked for redaction
//! and never actually redacted.

use crate::content::{Interp, Page, PaintKind, Rect, rect_of};
use crate::doc::Pdf;
use crate::layout;
use crate::obj::{Dict, Obj};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Drawn over by a dark box, dark image or annotation: a failed redaction.
    Covered,
    /// Dark text on an equally dark background: blacked out with a highlighter.
    Highlighted,
    /// A redaction label ("Redacted", "(b)(6)", ...) under another box: not the content itself.
    CoveredLabel,
    /// Inside a redaction annotation that was never applied.
    MarkedNotApplied,
    /// Covered by a white box drawn afterwards.
    WhitedOut,
    /// Drawn underneath an image.
    UnderImage,
    /// Text rendering mode 3: drawn invisibly (outside an OCR layer).
    Invisible,
    /// White (or near-white) text on a white page.
    White,
    /// Smaller than 1 pt.
    Tiny,
    /// Outside the visible page area.
    OffPage,
    /// Cut away by a clipping path.
    Clipped,
    /// Fully transparent.
    Transparent,
    /// In optional content that is switched off.
    HiddenLayer,
}

impl Kind {
    pub fn label(&self) -> &'static str {
        match self {
            Kind::Covered => "under a black box",
            Kind::CoveredLabel => "old redaction label under a box",
            Kind::Highlighted => "blacked out with a highlighter",
            Kind::MarkedNotApplied => "marked for redaction, never applied",
            Kind::WhitedOut => "under a white box",
            Kind::UnderImage => "under an image",
            Kind::Invisible => "invisible text",
            Kind::White => "white text",
            Kind::Tiny => "microscopic text",
            Kind::OffPage => "outside the page",
            Kind::Clipped => "clipped out of view",
            Kind::Transparent => "fully transparent",
            Kind::HiddenLayer => "in a hidden layer",
        }
    }
    /// Failed redactions first: those are what someone tried to remove.
    pub fn rank(&self) -> u8 {
        match self {
            Kind::Covered | Kind::MarkedNotApplied | Kind::Highlighted => 0,
            Kind::WhitedOut | Kind::UnderImage => 1,
            _ => 2,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Hidden {
    /// 1-based page number.
    pub page: usize,
    pub kind: Kind,
    pub text: String,
    /// The whole line, with the hidden part in ⟦ ⟧.
    pub context: String,
    /// What hides it, e.g. "a black box drawn over it" or the layer name.
    pub detail: String,
    #[serde(skip)]
    #[allow(dead_code)]
    pub rect: Rect,
}

pub struct PageScan {
    #[allow(dead_code)]
    pub page: Page,
    pub hidden: Vec<Hidden>,
    /// The page is a scan with a text layer for search (OCR): its invisible text is normal.
    pub ocr: bool,
    pub visible_lines: Vec<String>,
    pub all_lines: Vec<String>,
    /// Why each glyph (by index into `page.glyphs`) can't be seen, if it can't.
    #[allow(dead_code)]
    pub kinds: Vec<Option<Kind>>,
    /// The glyph is part of a reported finding (not layout noise below the thresholds).
    #[allow(dead_code)]
    pub reported: Vec<bool>,
}

pub fn page_box(pdf: &Pdf, rev: usize, page: &Dict) -> Rect {
    let mb = rect_of(page.get("MediaBox").and_then(|o| pdf.resolve(rev, o)).as_deref()).unwrap_or(Rect::new(0.0, 0.0, 612.0, 792.0));
    match rect_of(page.get("CropBox").and_then(|o| pdf.resolve(rev, o)).as_deref()) {
        Some(cb) => cb.intersect(&mb),
        None => mb,
    }
}

pub fn scan_page(pdf: &Pdf, rev: usize, n: usize, page_dict: &Dict) -> PageScan {
    let page = Interp::new(pdf, rev).run_page(page_dict);
    let bx = page_box(pdf, rev, page_dict);
    let big_image = page.images.iter().any(|(_, r)| r.intersect(&bx).area() > bx.area() * 0.5);
    let invisible_count = page.glyphs.iter().filter(|g| matches!(page.runs[g.run].mode, 3 | 7)).count();
    let ocr = big_image && invisible_count > 0;
    let redacts = redact_marks(pdf, rev, page_dict);
    let mut kinds: Vec<Option<(Kind, String)>> = Vec::with_capacity(page.glyphs.len());
    for g in &page.glyphs {
        let run = &page.runs[g.run];
        let r = &g.rect;
        let k = if let Some(layer) = &run.off_layer {
            Some((Kind::HiddenLayer, format!("layer \"{layer}\" is switched off")))
        } else if let Some(m) = redacts.iter().find(|m| r.inside_share(m) > 0.5) {
            let _ = m;
            Some((Kind::MarkedNotApplied, "a redaction annotation still waiting to be applied".into()))
        } else if matches!(run.mode, 3 | 7) {
            if ocr { None } else { Some((Kind::Invisible, "drawn with text render mode 3 (no fill, no outline)".into())) }
        } else if run.alpha < 0.05 {
            Some((Kind::Transparent, format!("opacity {:.0}%", run.alpha * 100.0)))
        } else if run.size < 1.0 && run.size > 0.0 {
            Some((Kind::Tiny, format!("{:.2} pt high", run.size)))
        } else if r.inside_share(&bx) < 0.2 {
            Some((Kind::OffPage, "placed outside the page's visible area".into()))
        } else if run.clip.is_some_and(|c| r.inside_share(&c) < 0.2) {
            Some((Kind::Clipped, "outside the clipping path in force".into()))
        } else if let Some(p) = page.paints.iter().filter(|p| !matches!(&p.kind, PaintKind::Annotation(s) if s == "Widget")).find(|p| p.seq > run.seq && p.alpha >= 0.8 && p.off_layer.is_none() && r.inside_share(&p.rect) >= 0.6 && (p.fill.is_some_and(|f| f < 0.3) || matches!(p.kind, PaintKind::Image { .. }))) {
            let what = match &p.kind {
                PaintKind::Box => "a black box drawn over it".to_string(),
                PaintKind::Image { dark: true, .. } => "a black image placed over it".to_string(),
                PaintKind::Image { .. } => "an image placed over it".to_string(),
                PaintKind::Annotation(s) => format!("a {s} annotation drawn over it"),
            };
            let kind = match (&p.kind, p.fill.is_some_and(|f| f < 0.3)) {
                (_, true) => Kind::Covered,
                _ => Kind::UnderImage,
            };
            Some((kind, what))
        } else if let Some(p) = page.paints.iter().filter(|p| !matches!(&p.kind, PaintKind::Annotation(s) if s == "Widget")).find(|p| p.seq > run.seq && p.alpha >= 0.95 && p.off_layer.is_none() && r.inside_share(&p.rect) >= 0.9 && p.fill.is_some_and(|f| f > 0.92) && p.rect.area() < bx.area() * 0.9) {
            Some((Kind::WhitedOut, match &p.kind {
                PaintKind::Annotation(s) => format!("a white {s} annotation drawn over it"),
                _ => "a white box drawn over it".into(),
            }))
        } else if let Some((bg, dark)) = same_as_background(&page, run, r) {
            if dark {
                Some((Kind::Highlighted, format!("{} text on a {} background (a highlighter used as redaction)", shade(run.fill), shade(Some(bg)))))
            } else {
                Some((Kind::White, format!("{} text on a {} box", shade(run.fill), shade(Some(bg)))))
            }
        } else if run.fill.is_some_and(|f| f > 0.95) && matches!(run.mode, 0 | 2 | 4 | 6) {
            // White text is only hidden if nothing dark or pictured is underneath it.
            let backed = page.paints.iter().any(|p| p.seq < run.seq && r.inside_share(&p.rect) > 0.5 && (p.fill.is_none_or(|f| f < 0.6) || matches!(p.kind, PaintKind::Image { .. })));
            if backed { None } else { Some((Kind::White, "white text on a white page".into())) }
        } else {
            None
        };
        kinds.push(k);
    }
    // Spans per line.
    let lines = layout::lines(&page, &|_| true);
    let mut hidden = Vec::new();
    let mut reported = vec![false; page.glyphs.len()];
    for line in &lines {
        let mut i = 0;
        while i < line.glyphs.len() {
            let Some((k, detail)) = kinds[line.glyphs[i]].clone() else {
                i += 1;
                continue;
            };
            let mut j = i;
            while j + 1 < line.glyphs.len() {
                let next = &kinds[line.glyphs[j + 1]];
                let is_space = page.glyphs[line.glyphs[j + 1]].text.trim().is_empty();
                if next.as_ref().is_some_and(|(nk, _)| *nk == k) || (is_space && j + 2 < line.glyphs.len() && kinds[line.glyphs[j + 2]].as_ref().is_some_and(|(nk, _)| *nk == k)) {
                    j += 1;
                } else {
                    break;
                }
            }
            let span = &line.glyphs[i..=j];
            let text = layout::join(&page, span);
            // Layout noise: a character spilling past a table cell, a column running off the
            // edge. Only whole lines off the page, and more than a stray character, count.
            let alnum = text.chars().filter(|c| c.is_alphanumeric()).count();
            let min = match k {
                Kind::Covered | Kind::Highlighted => 2,
                Kind::MarkedNotApplied | Kind::HiddenLayer => 1,
                Kind::WhitedOut | Kind::Clipped | Kind::UnderImage => 4,
                _ => 3,
            };
            let partial_overflow = matches!(k, Kind::OffPage) && line.glyphs.iter().any(|&g| kinds[g].is_none() && !page.glyphs[g].text.trim().is_empty());
            if alnum >= min && !partial_overflow {
                let before = layout::join(&page, &line.glyphs[..i]);
                let after = layout::join(&page, &line.glyphs[j + 1..]);
                let mut context = before.clone();
                if !context.is_empty() {
                    context.push(' ');
                }
                context.push_str(&format!("⟦{text}⟧"));
                if !after.is_empty() {
                    if !after.starts_with([',', '.', ';', ':', ')', '!', '?']) {
                        context.push(' ');
                    }
                    context.push_str(&after);
                }
                let rect = span.iter().fold(page.glyphs[span[0]].rect, |a, &g| {
                    let r = page.glyphs[g].rect;
                    Rect::new(a.x0.min(r.x0), a.y0.min(r.y0), a.x1.max(r.x1), a.y1.max(r.y1))
                });
                let (k, detail) = if k == Kind::Covered && is_redaction_label(&text) { (Kind::CoveredLabel, format!("{detail}; it is a redaction label, not the redacted content")) } else { (k, detail) };
                for &g in span {
                    reported[g] = true;
                }
                hidden.push(Hidden { page: n, kind: k, text, context, detail, rect });
            }
            i = j + 1;
        }
    }
    let visible_lines = layout::page_text(&page, &|i| kinds[i].is_none());
    let all_lines = layout::page_text(&page, &|_| true);
    let kinds = kinds.into_iter().map(|k| k.map(|(k, _)| k)).collect();
    PageScan { page, hidden, ocr, visible_lines, all_lines, kinds, reported }
}

/// The colour of the last thing painted under this glyph, if the text matches it: (background
/// luminance, is dark).
fn same_as_background(page: &Page, run: &crate::content::Run, r: &Rect) -> Option<(f64, bool)> {
    let fill = run.fill?;
    if !matches!(run.mode, 0 | 2 | 4 | 6) {
        return None;
    }
    let under = page.paints.iter().filter(|p| p.seq < run.seq && p.off_layer.is_none() && p.alpha >= 0.95 && r.inside_share(&p.rect) >= 0.6).max_by_key(|p| p.seq)?;
    if matches!(under.kind, PaintKind::Image { dark: false, .. }) {
        return None;
    }
    let bg = under.fill?;
    ((bg - fill).abs() < 0.08).then_some((bg, bg < 0.5))
}

fn shade(l: Option<f64>) -> &'static str {
    match l {
        Some(l) if l < 0.15 => "black",
        Some(l) if l < 0.5 => "dark",
        Some(l) if l > 0.92 => "white",
        Some(_) => "light",
        None => "unknown-colour",
    }
}

/// Standard redaction labels (FOIA exemptions, US court and DOJ categories).
fn is_redaction_label(t: &str) -> bool {
    let l = t.to_lowercase();
    const WORDS: &[&str] = &["redacted", "harm to ongoing matter", "investigative technique", "personal privacy", "grand jury", "exemption", "withheld", "classified", "privileged"];
    if WORDS.iter().any(|w| l.contains(w)) {
        return true;
    }
    // Made only of label words or short capital abbreviations (HOM, GJ, PP, IT).
    const VOCAB: &[&str] = &["harm", "to", "ongoing", "matter", "investigative", "technique", "personal", "privacy", "grand", "jury", "redacted", "redaction", "exempt", "exemption", "withheld", "foia", "b", "-", "(", ")"];
    let tokens: Vec<String> = t.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == '-' || c == ':' || c == ',').filter(|w| !w.is_empty()).map(String::from).collect();
    if !tokens.is_empty() && tokens.iter().all(|w| VOCAB.contains(&w.to_lowercase().as_str()) || (w.len() <= 3 && w.chars().all(|c| c.is_ascii_uppercase()))) {
        return true;
    }
    // (b)(6), (b)(7)(C), b6, b7c ...
    let compact: String = l.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() <= 16 && (compact.starts_with("(b)(") || (compact.starts_with('b') && compact[1..].chars().next().is_some_and(|c| c.is_ascii_digit())))
}

/// Redaction annotations that were marked but never applied: their areas.
fn redact_marks(pdf: &Pdf, rev: usize, page: &Dict) -> Vec<Rect> {
    let mut out = Vec::new();
    let Some(annots) = pdf.dict_get(rev, page, "Annots") else { return out };
    for a in annots.as_array().unwrap_or(&[]) {
        let Some(ad) = pdf.resolve(rev, a) else { continue };
        let Some(ad) = ad.as_dict() else { continue };
        if ad.name("Subtype") != Some(b"Redact") {
            continue;
        }
        let quads: Vec<f64> = ad.get("QuadPoints").and_then(Obj::as_array).map(|q| q.iter().filter_map(Obj::as_f64).collect()).unwrap_or_default();
        if quads.len() >= 8 {
            for q in quads.chunks(8) {
                if q.len() == 8 {
                    out.push(Rect::from_points(&[(q[0], q[1]), (q[2], q[3]), (q[4], q[5]), (q[6], q[7])]));
                }
            }
        } else if let Some(r) = rect_of(ad.get("Rect")) {
            out.push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(name: &str) -> Vec<PageScan> {
        let p = Pdf::parse(std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap());
        let r = p.last();
        p.pages(r).iter().enumerate().map(|(i, (_, d))| scan_page(&p, r, i + 1, d)).collect()
    }

    #[test]
    fn black_boxes_give_up_their_text() {
        for f in ["blackbox.pdf", "objstm.pdf", "linearized.pdf"] {
            let s = scan(f);
            let covered: Vec<&str> = s[0].hidden.iter().filter(|h| h.kind == Kind::Covered).map(|h| h.text.as_str()).collect();
            assert!(covered.iter().any(|t| t.contains("Jordan Vale of 14 Harbor Lane")), "{f}: {covered:?}");
            assert!(covered.iter().any(|t| t.contains("2,450,000")), "{f}: {covered:?}");
            // Visible text keeps the uncovered words and loses the covered ones.
            let vis = s[0].visible_lines.join("\n");
            assert!(vis.contains("Claimant:") && !vis.contains("Harbor"), "{vis}");
            assert!(!s[0].hidden.iter().any(|h| h.text.contains("respondent")));
        }
    }

    #[test]
    fn hidden_text_of_every_kind() {
        let s = scan("hidden.pdf");
        let h = &s[0].hidden;
        let has = |k: Kind, t: &str| h.iter().any(|x| x.kind == k && x.text.contains(t));
        assert!(has(Kind::White, "launch slips to August"), "{h:#?}");
        assert!(has(Kind::Invisible, "budget overrun"), "{h:#?}");
        assert!(has(Kind::Tiny, "kickback"), "{h:#?}");
        assert!(has(Kind::OffPage, "draft paragraph"), "{h:#?}");
        assert!(has(Kind::MarkedNotApplied, "press office"), "{h:#?}");
        assert!(!h.iter().any(|x| x.text.contains("on schedule")));
    }

    #[test]
    fn libreoffice_highlighter_and_shape() {
        // Made in LibreOffice Writer: black character background, and a black rectangle shape.
        let s = scan("highlighter.pdf");
        let h = &s[0].hidden;
        assert!(h.iter().any(|x| x.kind == Kind::Highlighted && x.text == "Dana Whitlock of Corvallis" && x.context.contains("⟦Dana Whitlock of Corvallis⟧, agreed")), "{h:#?}");
        assert!(h.iter().any(|x| x.kind == Kind::Highlighted && x.text == "ACCT 5521-0093"), "{h:#?}");
        assert!(h.iter().any(|x| x.kind == Kind::Covered && x.text.contains("boathouse behind Pier 9")), "{h:#?}");
        assert!(!h.iter().any(|x| x.text.contains("MEMORANDUM") || x.text.contains("agreed to testify")));
    }
}
