//! What changed from one revision to the next, and above all: what text used to be in the
//! document and was later taken out.

use crate::doc::Pdf;
use crate::hidden::{self, Hidden};
use crate::meta;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub page: usize,
    /// The old line with the removed words in ⟦ ⟧ (or the new line with added words marked).
    pub line: String,
    /// Just the words that went (or came).
    pub words: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RevInfo {
    /// 1-based.
    pub n: usize,
    pub end: usize,
    pub bytes_added: usize,
    pub objects_changed: usize,
    pub objects_new: usize,
    pub objects_freed: usize,
    pub pages: usize,
    pub xref_stream: bool,
    pub info: BTreeMap<String, String>,
    pub info_changes: Vec<(String, String, String)>,
    pub removed: Vec<Change>,
    pub added: Vec<Change>,
    pub pages_removed: Vec<usize>,
    pub pages_added: Vec<usize>,
    pub annotations_added: usize,
    pub annotations_removed: usize,
    /// A digital signature covers the file up to the end of this revision.
    pub signed: Option<meta::Signature>,
}

pub struct Scanned {
    pub revs: Vec<RevInfo>,
    /// Lines per page per revision (all text, hidden or not).
    pub text: Vec<Vec<Vec<String>>>,
    /// Hidden text found in each revision.
    pub hidden: Vec<Vec<Hidden>>,
    pub ocr_pages: Vec<usize>,
    /// What the final version's pages show about its applied redactions and font subsets.
    pub facts: crate::oracle::Facts,
    /// Pictures on the final version's pages: (page, object, where drawn).
    pub images: Vec<(usize, u32, crate::content::Rect)>,
}

pub fn scan(pdf: &Pdf) -> Scanned {
    scan_with(pdf, &|_, _| {})
}

/// `progress(revision, share done 0..1)` is called as pages are read.
pub fn scan_with(pdf: &Pdf, progress: &dyn Fn(usize, f32)) -> Scanned {
    let sigs = meta::signatures(pdf);
    let mut revs: Vec<RevInfo> = Vec::new();
    let mut text: Vec<Vec<Vec<String>>> = Vec::new();
    let mut hidden_all = Vec::new();
    let mut ocr_pages = Vec::new();
    let mut prev_pages: Vec<u32> = Vec::new();
    let mut prev_annots = 0usize;
    let mut facts = crate::oracle::Facts::default();
    let mut images = Vec::new();
    for r in 0..pdf.revs.len() {
        let rev = &pdf.revs[r];
        let pages = pdf.pages(r);
        let mut lines = Vec::new();
        let mut hid = Vec::new();
        let mut annots = 0;
        for (i, (_, d)) in pages.iter().enumerate() {
            progress(r, i as f32 / pages.len().max(1) as f32);
            let s = hidden::scan_page(pdf, r, i + 1, d);
            if s.ocr && r == pdf.last() {
                ocr_pages.push(i + 1);
            }
            if r == pdf.last() {
                crate::oracle::page_facts(&s, i + 1, &mut facts);
                images.extend(s.page.images.iter().filter_map(|(n, r)| n.map(|n| (i + 1, n, *r))));
            }
            lines.push(s.all_lines);
            hid.extend(s.hidden);
            annots += pdf.dict_get(r, d, "Annots").and_then(|a| a.as_array().map(|a| a.len())).unwrap_or(0);
        }
        let info = meta::info_map(pdf, r);
        let page_ids: Vec<u32> = pages.iter().map(|(n, _)| *n).collect();
        let (removed, added, info_changes, pages_removed, pages_added) = match (r.checked_sub(1), revs.last()) {
            (Some(_), Some(prev)) => {
                let (rm, ad) = diff_text(&text[r - 1], &lines);
                let mut ic = Vec::new();
                for k in prev.info.keys().chain(info.keys()).collect::<std::collections::BTreeSet<_>>() {
                    let (a, b) = (prev.info.get(k).cloned().unwrap_or_default(), info.get(k).cloned().unwrap_or_default());
                    if a != b {
                        ic.push((k.clone(), a, b));
                    }
                }
                let pr: Vec<usize> = prev_pages.iter().enumerate().filter(|(_, p)| !page_ids.contains(p)).map(|(i, _)| i + 1).collect();
                let pa: Vec<usize> = page_ids.iter().enumerate().filter(|(_, p)| !prev_pages.contains(p)).map(|(i, _)| i + 1).collect();
                (rm, ad, ic, pr, pa)
            }
            _ => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        };
        let prev_map = r.checked_sub(1).map(|p| &pdf.revs[p].map);
        let (mut changed, mut new, mut freed) = (0, 0, 0);
        for (k, e) in &rev.own {
            match (prev_map.and_then(|m| m.get(k)), e) {
                (_, crate::doc::Entry::Free(_)) => freed += 1,
                (Some(_), _) => changed += 1,
                (None, _) => new += 1,
            }
        }
        let start = r.checked_sub(1).map(|p| pdf.revs[p].end).unwrap_or(0);
        let signed = sigs.iter().find(|s| s.covers.abs_diff(rev.end) <= 4 || (r == pdf.last() && s.covers >= rev.end.saturating_sub(4))).cloned();
        revs.push(RevInfo {
            n: r + 1,
            end: rev.end,
            bytes_added: rev.end - start,
            objects_changed: changed,
            objects_new: new,
            objects_freed: freed,
            pages: pages.len(),
            xref_stream: rev.xref_stream,
            info,
            info_changes,
            removed,
            added,
            pages_removed,
            pages_added,
            annotations_added: annots.saturating_sub(prev_annots),
            annotations_removed: prev_annots.saturating_sub(annots),
            signed,
        });
        prev_annots = annots;
        prev_pages = page_ids;
        text.push(lines);
        hidden_all.push(hid);
    }
    Scanned { revs, text, hidden: hidden_all, ocr_pages, facts, images }
}

/// Line diff between two revisions' text, refined to words where a line was edited.
pub fn diff_text(a: &[Vec<String>], b: &[Vec<String>]) -> (Vec<Change>, Vec<Change>) {
    let flat = |x: &[Vec<String>]| -> Vec<(usize, String)> { x.iter().enumerate().flat_map(|(p, ls)| ls.iter().map(move |l| (p + 1, l.clone()))).collect() };
    let (fa, fb) = (flat(a), flat(b));
    let ops = lcs(&fa.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), &fb.iter().map(|x| x.1.as_str()).collect::<Vec<_>>());
    let mut removed = Vec::new();
    let mut added = Vec::new();
    // Walk blocks of consecutive deletions/insertions and pair them up for word diffs.
    let mut i = 0;
    while i < ops.len() {
        if let Op::Same(..) = ops[i] {
            i += 1;
            continue;
        }
        let mut dels = Vec::new();
        let mut ins = Vec::new();
        while i < ops.len() && !matches!(ops[i], Op::Same(..)) {
            match ops[i] {
                Op::Del(x) => dels.push(x),
                Op::Ins(y) => ins.push(y),
                Op::Same(..) => {}
            }
            i += 1;
        }
        for (k, &d) in dels.iter().enumerate() {
            let old = &fa[d];
            match ins.get(k).map(|&y| &fb[y]) {
                Some(new) if similar(&old.1, &new.1) => {
                    let (o, n) = word_diff(&old.1, &new.1);
                    if let Some(o) = o {
                        removed.push(Change { page: old.0, line: o.0, words: o.1 });
                    }
                    if let Some(n) = n {
                        added.push(Change { page: new.0, line: n.0, words: n.1 });
                    }
                }
                _ => removed.push(Change { page: old.0, line: format!("⟦{}⟧", old.1), words: old.1.clone() }),
            }
        }
        for (k, &y) in ins.iter().enumerate() {
            let paired = dels.get(k).is_some_and(|&d| similar(&fa[d].1, &fb[y].1));
            if !paired {
                added.push(Change { page: fb[y].0, line: format!("⟦{}⟧", fb[y].1), words: fb[y].1.clone() });
            }
        }
    }
    (removed, added)
}

fn similar(a: &str, b: &str) -> bool {
    let wa: Vec<&str> = a.split_whitespace().collect();
    let wb: Vec<&str> = b.split_whitespace().collect();
    let common = lcs(&wa, &wb).iter().filter(|o| matches!(o, Op::Same(..))).count();
    common * 2 >= wa.len().min(wb.len()).max(1)
}

type Marked = Option<(String, String)>;

/// Mark the words that differ. Returns (old line marked, removed words), (new line, added words).
fn word_diff(a: &str, b: &str) -> (Marked, Marked) {
    let wa: Vec<&str> = a.split_whitespace().collect();
    let wb: Vec<&str> = b.split_whitespace().collect();
    let ops = lcs(&wa, &wb);
    let mark = |words: &[&str], gone: &[bool]| -> Marked {
        if !gone.iter().any(|g| *g) {
            return None;
        }
        let mut parts = Vec::new();
        let mut only = Vec::new();
        let mut i = 0;
        while i < words.len() {
            if gone[i] {
                let mut j = i;
                while j < words.len() && gone[j] {
                    j += 1;
                }
                parts.push(format!("⟦{}⟧", words[i..j].join(" ")));
                only.extend_from_slice(&words[i..j]);
                i = j;
            } else {
                parts.push(words[i].to_string());
                i += 1;
            }
        }
        Some((parts.join(" "), only.join(" ")))
    };
    let mut gone_a = vec![true; wa.len()];
    let mut gone_b = vec![true; wb.len()];
    for o in &ops {
        if let Op::Same(x, y) = o {
            gone_a[*x] = false;
            gone_b[*y] = false;
        }
    }
    (mark(&wa, &gone_a), mark(&wb, &gone_b))
}

#[derive(Clone, Copy, Debug)]
enum Op {
    Same(usize, usize),
    Del(usize),
    Ins(usize),
}

/// Longest-common-subsequence edit script. Quadratic, so long inputs are trimmed of their
/// common start and end first, and very long middles fall back to a set comparison.
fn lcs(a: &[&str], b: &[&str]) -> Vec<Op> {
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] {
        suf += 1;
    }
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let mut out: Vec<Op> = (0..pre).map(|i| Op::Same(i, i)).collect();
    if ma.len() * mb.len() > 25_000_000 {
        let sb: std::collections::HashSet<&str> = mb.iter().copied().collect();
        let sa: std::collections::HashSet<&str> = ma.iter().copied().collect();
        out.extend(ma.iter().enumerate().filter(|(_, x)| !sb.contains(*x)).map(|(i, _)| Op::Del(pre + i)));
        out.extend(mb.iter().enumerate().filter(|(_, x)| !sa.contains(*x)).map(|(j, _)| Op::Ins(pre + j)));
    } else {
        let (n, m) = (ma.len(), mb.len());
        let mut t = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * (m + 1) + j] = if ma[i] == mb[j] { t[(i + 1) * (m + 1) + j + 1] + 1 } else { t[(i + 1) * (m + 1) + j].max(t[i * (m + 1) + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n || j < m {
            if i < n && j < m && ma[i] == mb[j] {
                out.push(Op::Same(pre + i, pre + j));
                i += 1;
                j += 1;
            } else if j < m && (i == n || t[i * (m + 1) + j + 1] >= t[(i + 1) * (m + 1) + j]) {
                out.push(Op::Ins(pre + j));
                j += 1;
            } else {
                out.push(Op::Del(pre + i));
                i += 1;
            }
        }
    }
    out.extend((0..suf).map(|k| Op::Same(a.len() - suf + k, b.len() - suf + k)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_words_are_found_in_the_earlier_revision() {
        let p = Pdf::parse(std::fs::read(format!("{}/tests/fixtures/incremental.pdf", env!("CARGO_MANIFEST_DIR"))).unwrap());
        let s = scan(&p);
        assert_eq!(s.revs.len(), 3);
        let r2 = &s.revs[1];
        assert!(r2.removed.iter().any(|c| c.words.contains("night shift supervisor, K. Osei")), "{:#?}", r2.removed);
        assert!(r2.info_changes.iter().any(|(k, a, b)| k == "Author" && a == "A. Mercer" && b == "Legal Dept"), "{:?}", r2.info_changes);
        let r3 = &s.revs[2];
        assert_eq!(r3.pages_removed, vec![2]);
        assert!(r3.removed.iter().any(|c| c.words.contains("call logs for March")), "{:#?}", r3.removed);
    }

    #[test]
    fn word_marks() {
        let (o, n) = word_diff("Source: the night shift, K. Osei today", "Source: today");
        assert_eq!(o.unwrap(), ("Source: ⟦the night shift, K. Osei⟧ today".to_string(), "the night shift, K. Osei".to_string()));
        assert!(n.is_none());
    }
}
