//! Glyphs into readable lines.

use crate::content::{Glyph, Page};

pub struct Line {
    /// Glyph indices into `Page::glyphs`, left to right.
    pub glyphs: Vec<usize>,
    pub y: f64,
}

/// Group glyphs into lines by baseline and order them left to right. `keep` filters glyphs.
pub fn lines(page: &Page, keep: &dyn Fn(usize) -> bool) -> Vec<Line> {
    let mut idx: Vec<usize> = (0..page.glyphs.len()).filter(|&i| keep(i) && !page.glyphs[i].text.is_empty()).collect();
    let key = |g: &Glyph| -> (f64, f64) { ((g.rect.y0 + g.rect.y1) / 2.0, g.rect.x0) };
    idx.sort_by(|&a, &b| {
        let (ya, xa) = key(&page.glyphs[a]);
        let (yb, xb) = key(&page.glyphs[b]);
        yb.total_cmp(&ya).then(xa.total_cmp(&xb))
    });
    let mut out: Vec<Line> = Vec::new();
    for i in idx {
        let g = &page.glyphs[i];
        let (y, _) = key(g);
        let h = g.rect.h().max(1.0);
        match out.last_mut() {
            Some(l) if (l.y - y).abs() < h * 0.45 => l.glyphs.push(i),
            _ => out.push(Line { glyphs: vec![i], y }),
        }
    }
    for l in &mut out {
        // Keep each string together in the order it was drawn, then order the strings left to
        // right. Sorting single glyphs by x would interleave two strings drawn over each other
        // (a label printed on top of covered text) into nonsense.
        l.glyphs.sort_unstable();
        let mut chunks: Vec<Vec<usize>> = Vec::new();
        for &i in &l.glyphs {
            let g = &page.glyphs[i];
            let joins = chunks.last().and_then(|c| c.last()).is_some_and(|&p| {
                let pg = &page.glyphs[p];
                let h = g.rect.h().max(pg.rect.h()).max(0.5);
                i == p + 1 && g.rect.x0 >= pg.rect.x0 - h * 0.1 && g.rect.x0 - pg.rect.x1 < h * 3.0
            });
            if joins {
                chunks.last_mut().unwrap().push(i);
            } else {
                chunks.push(vec![i]);
            }
        }
        chunks.sort_by(|a, b| page.glyphs[a[0]].rect.x0.total_cmp(&page.glyphs[b[0]].rect.x0));
        l.glyphs = chunks.concat();
        // Drop exact duplicates (fake bold: the same text drawn twice, slightly offset).
        let mut kept: Vec<usize> = Vec::new();
        for &i in &l.glyphs {
            let g = &page.glyphs[i];
            let dup = kept.iter().rev().take(3).any(|&k| {
                let o = &page.glyphs[k];
                o.text == g.text && (o.rect.x0 - g.rect.x0).abs() < g.rect.h() * 0.1 && !g.text.trim().is_empty()
            });
            if !dup {
                kept.push(i);
            }
        }
        l.glyphs = kept;
    }
    out
}

/// Text of a run of glyphs, with spaces where the gaps are wide.
pub fn join(page: &Page, glyphs: &[usize]) -> String {
    let mut s = String::new();
    let mut prev: Option<&Glyph> = None;
    for &i in glyphs {
        let g = &page.glyphs[i];
        if let Some(p) = prev {
            let gap = g.rect.x0 - p.rect.x1;
            let h = g.rect.h().max(p.rect.h()).max(0.1);
            if gap > h * 0.18 && !s.ends_with(' ') && !g.text.starts_with(' ') {
                s.push(' ');
            }
        }
        s.push_str(&g.text);
        prev = Some(g);
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page's text, one line per line.
pub fn page_text(page: &Page, keep: &dyn Fn(usize) -> bool) -> Vec<String> {
    lines(page, keep).iter().map(|l| join(page, &l.glyphs)).filter(|s| !s.is_empty()).collect()
}
