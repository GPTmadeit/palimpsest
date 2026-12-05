//! Printer tracking dots in scanned pages.
//!
//! Many colour laser printers and copiers add a faint grid of yellow dots to every page they
//! print: a Machine Identification Code. When such a page is scanned in colour, the dots come
//! along into the PDF. This finds them, works out the grid they sit on and how the pattern
//! repeats, and decodes the Xerox DocuColor layout that the EFF documented in 2005 (printer
//! serial number, and the date and time on the printer's clock).
//!
//! Other makers use other layouts; for those it reports the repeating pattern it found but does
//! not guess at its meaning.

use crate::content::Rect;
use crate::doc::Pdf;
use crate::filters::Decoded;
use crate::obj::Obj;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Default)]
pub struct Dots {
    pub scans: Vec<Scan>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Scan {
    pub page: usize,
    pub object: u32,
    pub width: usize,
    pub height: usize,
    /// Pixels per inch, from the size the page shows the image at.
    pub dpi: f64,
    /// Yellow specks that sit on the grid.
    pub dots: usize,
    /// Distance between neighbouring grid places, millimetres (across, down).
    pub pitch_mm: (f64, f64),
    /// How far the scan is turned, degrees.
    pub angle: f64,
    /// The pattern repeats every this many grid places (across, down).
    pub period: (usize, usize),
    /// How many copies of the pattern the page carries.
    pub repeats: usize,
    /// The pattern, voted over all copies: rows of cells, each the share of copies with a dot.
    pub tile: Vec<Vec<f32>>,
    pub docucolor: Option<DocuColor>,
    #[serde(skip)]
    pub view: Option<View>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocuColor {
    /// 8 rows × 15 columns as printed: row 0 is the parity row, column 0 the parity column.
    pub matrix: Vec<Vec<bool>>,
    /// Columns 14·13·12·11 (the EFF found six- and eight-digit serials).
    pub serial: String,
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// Column 15: unknown, constant for a given printer.
    pub col15: u32,
    /// Copies on the page that match the decoded block on their own: no dot where it has none,
    /// and at most a quarter of its dots lost to the scan.
    pub agreeing: usize,
    /// Cells put right using the parity row and column.
    pub corrected: usize,
    /// How the block lies on the scan.
    pub orientation: String,
}

impl DocuColor {
    pub fn printed(&self) -> String {
        format!("{:04}-{:02}-{:02} {:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute)
    }
    /// Value of column `c` (1..=15) the way the EFF reads it.
    pub fn column(&self, c: usize) -> u32 {
        value(&self.matrix, c - 1)
    }
}

/// What the app needs to show the dots: a full-resolution crop around one copy of the pattern.
#[derive(Debug, Clone)]
pub struct View {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    /// Dot centres inside the crop.
    pub points: Vec<(f32, f32)>,
    /// Grid: place (i, j) is at origin + i·across + j·down, crop pixels.
    pub origin: (f32, f32),
    pub across: (f32, f32),
    pub down: (f32, f32),
    /// The grid place of the decoded block's top-left cell, and its size in places (across, down),
    /// already turned to reading orientation: cell (c, r) of the matrix is at `cell(c, r)`.
    pub block: Option<Block>,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub at: [(f32, f32); 4],
    /// Centre of every cell of the 15×8 matrix in crop pixels, `[row][col]`.
    pub cells: Vec<Vec<(f32, f32)>>,
}

const MIN_SIDE: usize = 900;
const MAX_PIXELS: usize = 80_000_000;

/// Look at every colour picture on the pages; `images` holds (page, object, where it is drawn).
pub fn find(pdf: &Pdf, rev: usize, images: &[(usize, u32, Rect)], progress: &dyn Fn(f32)) -> Dots {
    let mut seen = HashSet::new();
    let mut scans = Vec::new();
    for (i, (page, num, rect)) in images.iter().enumerate() {
        progress(i as f32 / images.len().max(1) as f32);
        if !seen.insert(*num) {
            continue;
        }
        let Some((w, h, rgb)) = pixels(pdf, rev, *num) else { continue };
        let dpi = if rect.w() > 1.0 { w as f64 / (rect.w() / 72.0) } else { 300.0 };
        if let Some(s) = read(&rgb, w, h, dpi.clamp(72.0, 2400.0), *page, *num) {
            scans.push(s);
        }
    }
    Dots { scans }
}

fn components(pdf: &Pdf, rev: usize, cs: Option<&Obj>) -> usize {
    match cs.and_then(|c| pdf.resolve(rev, c)).as_deref() {
        Some(Obj::Name(n)) if n == b"DeviceRGB" || n == b"CalRGB" => 3,
        Some(Obj::Name(n)) if n == b"DeviceCMYK" => 4,
        Some(Obj::Array(a)) => match a.first().and_then(Obj::as_name) {
            Some(b"ICCBased") => a.get(1).and_then(|x| pdf.resolve(rev, x)).and_then(|x| x.as_stream().and_then(|s| s.dict.int("N")).or_else(|| x.as_dict().and_then(|d| d.int("N")))).unwrap_or(3) as usize,
            Some(b"CalRGB") | Some(b"Lab") => 3,
            _ => 1,
        },
        _ => 1,
    }
}

/// A colour image at full resolution as RGB bytes. Grey, bilevel and small images give None:
/// they cannot hold yellow dots that can be told apart.
pub fn pixels(pdf: &Pdf, rev: usize, num: u32) -> Option<(usize, usize, Vec<u8>)> {
    let o = pdf.get(rev, num)?;
    let s = o.as_stream()?;
    let d = &s.dict;
    let w = d.int("Width")?.max(1) as usize;
    let h = d.int("Height")?.max(1) as usize;
    if w.min(h) < MIN_SIDE || w * h > MAX_PIXELS || matches!(d.get("ImageMask"), Some(Obj::Bool(true))) {
        return None;
    }
    let comps = components(pdf, rev, d.get("ColorSpace"));
    match pdf.decode(s) {
        Decoded::Image(bytes, f) if f == "DCTDecode" || f == "DCT" => {
            if comps == 1 && d.get("ColorSpace").is_some() {
                return None;
            }
            let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?;
            if img.color().channel_count() < 3 {
                return None;
            }
            let rgb = img.to_rgb8();
            Some((rgb.width() as usize, rgb.height() as usize, rgb.into_raw()))
        }
        Decoded::Data(raw) | Decoded::Partial(raw, _) => {
            if d.int("BitsPerComponent").unwrap_or(8) != 8 || !(comps == 3 || comps == 4) || raw.len() < w * h * comps {
                return None;
            }
            if comps == 3 {
                return Some((w, h, raw[..w * h * 3].to_vec()));
            }
            let mut out = Vec::with_capacity(w * h * 3);
            for p in raw[..w * h * 4].as_chunks::<4>().0 {
                let k = 255 - p[3] as u32;
                out.extend_from_slice(&[((255 - p[0] as u32) * k / 255) as u8, ((255 - p[1] as u32) * k / 255) as u8, ((255 - p[2] as u32) * k / 255) as u8]);
            }
            Some((w, h, out))
        }
        _ => None,
    }
}

/// Yellow specks: (x, y, strength). Pale paper where blue dips below red and green.
pub fn specks(rgb: &[u8], w: usize, h: usize, dpi: f64) -> Vec<(f32, f32, f32)> {
    let px_mm = dpi / 25.4;
    let yel = |i: usize| -> i32 { (rgb[i * 3] as i32).min(rgb[i * 3 + 1] as i32) - rgb[i * 3 + 2] as i32 };
    let paper = |i: usize| -> bool { rgb[i * 3].min(rgb[i * 3 + 1]) >= 150 };
    // What blank paper looks like here.
    let mut hist = [0u64; 256];
    let mut n = 0u64;
    for i in (0..w * h).step_by(3) {
        if paper(i) {
            hist[yel(i).clamp(0, 255) as usize] += 1;
            n += 1;
        }
    }
    if n < 1000 {
        return Vec::new();
    }
    let pct = |p: f64| -> i32 {
        let want = (n as f64 * p) as u64;
        let mut acc = 0;
        for (v, c) in hist.iter().enumerate() {
            acc += c;
            if acc >= want {
                return v as i32;
            }
        }
        255
    };
    let (med, p90) = (pct(0.5), pct(0.9));
    if std::env::var_os("PALIMPSEST_DEBUG_DOTS").is_some() { eprintln!("dots: paper yellowness median {med} p90 {p90}"); }
    let t = med + (3 * (p90 - med)).max(9);
    let max_area = ((0.55 * px_mm).powi(2) * 1.2).max(6.0) as usize;
    let max_side = (0.7 * px_mm).max(3.0) as usize;
    let hot = |i: usize| paper(i) && yel(i) >= t;
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if seen[start] || !hot(start) {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut area, mut sx, mut sy, mut sw, mut peak) = (0usize, 0f64, 0f64, 0f64, 0i32);
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            let wt = (yel(i) - t + 1) as f64;
            area += 1;
            sx += x as f64 * wt;
            sy += y as f64 * wt;
            sw += wt;
            peak = peak.max(yel(i) - med);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1), (-1, -1), (1, 1), (-1, 1), (1, -1)] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let j = ny as usize * w + nx as usize;
                if !seen[j] && hot(j) {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if area <= max_area && x1 - x0 < max_side && y1 - y0 < max_side {
            out.push(((sx / sw) as f32, (sy / sw) as f32, peak as f32));
        }
    }
    // Merge pieces of one dot (JPEG halves colour resolution and rings round edges).
    let near = 0.3 * px_mm as f32;
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut merged: Vec<(f32, f32, f32)> = Vec::new();
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let key = |x: f32, y: f32| ((x / near) as i64, (y / near) as i64);
    'next: for p in out {
        let (kx, ky) = key(p.0, p.1);
        for ox in -1..=1 {
            for oy in -1..=1 {
                for &m in grid.get(&(kx + ox, ky + oy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let q = merged[m];
                    if (q.0 - p.0).hypot(q.1 - p.1) < near {
                        continue 'next;
                    }
                }
            }
        }
        grid.entry((kx, ky)).or_default().push(merged.len());
        merged.push(p);
    }
    // Faint specks are paper grain and colour fringes; real dots stand well above them.
    let mut peaks: Vec<f64> = merged.iter().map(|p| p.2 as f64).collect();
    peaks.sort_by(|a, b| a.total_cmp(b));
    let strong = peaks.get(peaks.len() * 9 / 10).copied().unwrap_or(0.0) as f32;
    merged.retain(|p| p.2 >= 0.35 * strong);
    merged
}

fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    Some(v[v.len() / 2])
}

/// The smallest strong spacing in a set of distances.
fn spacing(d: &[f64], lo: f64, hi: f64) -> Option<f64> {
    let bin = 0.25;
    let nb = ((hi - lo) / bin) as usize + 2;
    let mut h = vec![0f64; nb];
    for &x in d {
        if x >= lo && x < hi {
            h[((x - lo) / bin) as usize] += 1.0;
        }
    }
    let s: Vec<f64> = (0..nb).map(|i| h[i.saturating_sub(2)..(i + 3).min(nb)].iter().sum()).collect();
    let top = s.iter().cloned().fold(0.0, f64::max);
    if top < 8.0 {
        return None;
    }
    let p0 = (1..nb - 1).find(|&i| s[i] >= 0.35 * top && s[i] >= s[i - 1] && s[i] >= s[i + 1]).map(|i| lo + (i as f64 + 0.5) * bin)?;
    let mut fit: Vec<f64> = d
        .iter()
        .filter_map(|&x| {
            let k = (x / p0).round();
            ((1.0..=4.0).contains(&k) && (x / p0 - k).abs() < 0.15).then_some(x / k)
        })
        .collect();
    median(&mut fit)
}

struct Lattice {
    o: (f64, f64),
    a: (f64, f64),
    b: (f64, f64),
}

impl Lattice {
    fn at(&self, i: f64, j: f64) -> (f64, f64) {
        (self.o.0 + i * self.a.0 + j * self.b.0, self.o.1 + i * self.a.1 + j * self.b.1)
    }
    /// Fractional grid coordinates of a point.
    fn coords(&self, x: f64, y: f64) -> (f64, f64) {
        let det = self.a.0 * self.b.1 - self.a.1 * self.b.0;
        let (dx, dy) = (x - self.o.0, y - self.o.1);
        ((dx * self.b.1 - dy * self.b.0) / det, (self.a.0 * dy - self.a.1 * dx) / det)
    }
}

/// Fit the grid the specks sit on.
/// Grid place of each speck, or None for specks off the grid.
type Places = Vec<Option<(i64, i64)>>;
/// (i, j, x, y): a speck at grid place (i, j) and where it is.
type Row = (f64, f64, f64, f64);

fn lattice(pts: &[(f32, f32, f32)], px_mm: f64) -> Option<(Lattice, Places)> {
    let r = 3.2 * px_mm;
    let mut bucket: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, p) in pts.iter().enumerate() {
        bucket.entry(((p.0 as f64 / r) as i64, (p.1 as f64 / r) as i64)).or_default().push(i);
    }
    let mut horiz = Vec::new();
    let mut vert = Vec::new();
    let mut angles = Vec::new();
    for (i, p) in pts.iter().enumerate() {
        let (bx, by) = ((p.0 as f64 / r) as i64, (p.1 as f64 / r) as i64);
        for ox in -1..=1 {
            for oy in -1..=1 {
                for &j in bucket.get(&(bx + ox, by + oy)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    if j <= i {
                        continue;
                    }
                    let (dx, dy) = ((pts[j].0 - p.0) as f64, (pts[j].1 - p.1) as f64);
                    let (dx, dy) = if dx < 0.0 || (dx == 0.0 && dy < 0.0) { (-dx, -dy) } else { (dx, dy) };
                    if dx.hypot(dy) > r || dx.hypot(dy) < 0.25 * px_mm {
                        continue;
                    }
                    if dy.abs() <= 0.2 * dx {
                        horiz.push((dx, dy));
                        angles.push(dy.atan2(dx));
                    } else if dx.abs() <= 0.2 * dy.abs() {
                        vert.push((dx, dy));
                    }
                }
            }
        }
    }
    let theta = median(&mut angles)?;
    let (c, s) = (theta.cos(), theta.sin());
    let hx: Vec<f64> = horiz.iter().map(|(dx, dy)| dx * c + dy * s).collect();
    let vy: Vec<f64> = vert.iter().map(|(dx, dy)| (-dx * s + dy * c).abs()).collect();
    let px = spacing(&hx, 0.25 * px_mm, r)?;
    let py = spacing(&vy, 0.25 * px_mm, r)?;
    let mut lat = Lattice { o: (0.0, 0.0), a: (px * c, px * s), b: (-py * s, py * c) };
    // Phase: where the grid places fall, measured from the middle of the dots.
    let (cx, cy) = (pts.iter().map(|p| p.0 as f64).sum::<f64>() / pts.len() as f64, pts.iter().map(|p| p.1 as f64).sum::<f64>() / pts.len() as f64);
    lat.o = (cx, cy);
    let circ = |f: &dyn Fn(&(f32, f32, f32)) -> f64| -> f64 {
        let (mut sx, mut sy) = (0.0, 0.0);
        for p in pts {
            let a = f(p) * std::f64::consts::TAU;
            sx += a.cos();
            sy += a.sin();
        }
        sy.atan2(sx) / std::f64::consts::TAU
    };
    let fi = circ(&|p| lat.coords(p.0 as f64, p.1 as f64).0);
    let fj = circ(&|p| lat.coords(p.0 as f64, p.1 as f64).1);
    lat.o = lat.at(fi, fj);
    // Refine outward from the middle: a small error in angle or spacing grows across the page.
    let extent = pts.iter().map(|p| lat.coords(p.0 as f64, p.1 as f64)).map(|(i, j)| i.abs().max(j.abs())).fold(0.0, f64::max);
    let mut reach = 25.0;
    loop {
        let mut rows: Vec<Row> = Vec::new();
        for p in pts {
            let (fi, fj) = lat.coords(p.0 as f64, p.1 as f64);
            let (i, j) = (fi.round(), fj.round());
            if i.abs().max(j.abs()) <= reach && (fi - i).abs() < 0.3 && (fj - j).abs() < 0.3 {
                rows.push((i, j, p.0 as f64, p.1 as f64));
            }
        }
        if rows.len() < 12 {
            return None;
        }
        // Least squares for x = ox + i·ax + j·bx (and the same for y).
        let solve = |val: &dyn Fn(&Row) -> f64| -> Option<(f64, f64, f64)> {
            let mut m = [[0f64; 3]; 3];
            let mut v = [0f64; 3];
            for q in &rows {
                let f = [1.0, q.0, q.1];
                for a in 0..3 {
                    for b in 0..3 {
                        m[a][b] += f[a] * f[b];
                    }
                    v[a] += f[a] * val(q);
                }
            }
            solve3(m, v).map(|s| (s[0], s[1], s[2]))
        };
        let (ox, ax, bx) = solve(&|q| q.2)?;
        let (oy, ay, by) = solve(&|q| q.3)?;
        lat = Lattice { o: (ox, oy), a: (ax, ay), b: (bx, by) };
        if reach >= extent {
            break;
        }
        reach *= 2.0;
    }
    let mut on = 0;
    let cells: Vec<Option<(i64, i64)>> = pts
        .iter()
        .map(|p| {
            let (fi, fj) = lat.coords(p.0 as f64, p.1 as f64);
            let ok = (fi - fi.round()).abs() < 0.25 && (fj - fj.round()).abs() < 0.25;
            on += ok as usize;
            ok.then_some((fi.round() as i64, fj.round() as i64))
        })
        .collect();
    (on * 10 >= pts.len() * 7).then_some((lat, cells))
}

#[allow(clippy::needless_range_loop)]
fn solve3(mut m: [[f64; 3]; 3], mut v: [f64; 3]) -> Option<[f64; 3]> {
    for c in 0..3 {
        let p = (c..3).max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs()))?;
        if m[p][c].abs() < 1e-9 {
            return None;
        }
        m.swap(c, p);
        v.swap(c, p);
        for r in 0..3 {
            if r != c {
                let f = m[r][c] / m[c][c];
                for k in 0..3 {
                    m[r][k] -= f * m[c][k];
                }
                v[r] -= f * v[c];
            }
        }
    }
    Some([v[0] / m[0][0], v[1] / m[1][1], v[2] / m[2][2]])
}

/// The shortest shift along one axis that maps the pattern onto itself.
fn period(set: &HashSet<(i64, i64)>, along: (i64, i64), max: i64) -> Option<(usize, f64)> {
    let n = set.len() as f64;
    let scores: Vec<f64> = (1..=max).map(|k| set.iter().filter(|(i, j)| set.contains(&(i + k * along.0, j + k * along.1))).count() as f64 / n).collect();
    let mut sorted = scores.clone();
    let base = median(&mut sorted)?;
    let top = scores.iter().cloned().fold(0.0, f64::max);
    if top < 0.45 || top < base + 0.25 {
        return None;
    }
    let k = scores.iter().position(|&s| s >= 0.85 * top)?;
    Some((k + 1, scores[k]))
}

fn value(m: &[Vec<bool>], col: usize) -> u32 {
    (1..8).fold(0, |acc, r| acc * 2 + m[r][col] as u32)
}

/// Turn a tile (rows of cells) one of eight ways: `o % 4` quarter turns clockwise, mirrored if `o >= 4`.
fn orient<T: Copy>(t: &[Vec<T>], o: usize) -> Vec<Vec<T>> {
    let mut t: Vec<Vec<T>> = if o >= 4 { t.iter().map(|r| r.iter().rev().cloned().collect()).collect() } else { t.to_vec() };
    for _ in 0..o % 4 {
        let (h, w) = (t.len(), t[0].len());
        t = (0..w).map(|c| (0..h).rev().map(|r| t[r][c]).collect()).collect();
    }
    t
}

/// Where cell (r, c) of tile turned by `o` came from in the unturned tile (h rows, w columns).
fn unorient(r: usize, c: usize, o: usize, h: usize, w: usize) -> (usize, usize) {
    // Undo the quarter turns, then the mirror.
    let (mut r, mut c) = (r, c);
    let (mut hh, mut ww) = if o % 2 == 1 { (w, h) } else { (h, w) };
    for _ in 0..o % 4 {
        // Turned cell (r, c) of a tile hh×ww came from (hh' - 1 - c, r) of the tile before the turn (ww×hh).
        let (pr, pc) = (ww - 1 - c, r);
        r = pr;
        c = pc;
        std::mem::swap(&mut hh, &mut ww);
    }
    if o >= 4 {
        c = ww - 1 - c;
    }
    (r, c)
}

struct Reading {
    m: Vec<Vec<bool>>,
    corrected: usize,
    score: f64,
}

/// Read a 15×8 window as a DocuColor block, if its parity holds (or can be put right) and its
/// fields make sense.
fn docucolor(win: &[Vec<bool>], margin_empty: bool, o: usize) -> Option<Reading> {
    let mut m = win.to_vec();
    let bad_rows: Vec<usize> = (1..8).filter(|&r| m[r].iter().filter(|&&b| b).count() % 2 == 0).collect();
    let bad_cols: Vec<usize> = (0..15).filter(|&c| (0..8).filter(|&r| m[r][c]).count() % 2 == 0).collect();
    let corrected = match (bad_rows.len(), bad_cols.len()) {
        (0, 0) => 0,
        (1, 1) => {
            m[bad_rows[0]][bad_cols[0]] ^= true;
            1
        }
        (0, 1) => {
            m[0][bad_cols[0]] ^= true;
            1
        }
        _ => return None,
    };
    let v = |c: usize| value(&m, c - 1);
    let (minute, hour, day, month) = (v(2), v(5), v(6), v(7));
    if minute > 59 || hour > 23 || !(1..=31).contains(&day) || !(1..=12).contains(&month) || (11..=14).any(|c| v(c) > 99) {
        return None;
    }
    let mut score = 0.0;
    if v(10) == 127 {
        score += 3.0;
    }
    score += [3, 4, 9].iter().filter(|&&c| v(c) == 0).count() as f64;
    if margin_empty {
        score += 2.0;
    }
    if v(8) <= 40 || v(8) >= 90 {
        score += 1.0;
    }
    if o >= 4 {
        score -= 1.5;
    } else if o % 2 == 1 {
        score -= 0.5;
    }
    score -= corrected as f64;
    // Without the separator column or a clear border, a block that merely passes parity is noise.
    (v(10) == 127 || margin_empty).then_some(Reading { m, corrected, score })
}

/// Look for a tracking-dot grid in one image.
pub fn read(rgb: &[u8], w: usize, h: usize, dpi: f64, page: usize, object: u32) -> Option<Scan> {
    let px_mm = dpi / 25.4;
    let pts = specks(rgb, w, h, dpi);
    let dbg = std::env::var_os("PALIMPSEST_DEBUG_DOTS").is_some();
    if dbg {
        eprintln!("dots: image {object} {w}x{h} at {dpi:.0} dpi: {} specks", pts.len());
    }
    if pts.len() < 60 {
        return None;
    }
    let Some((lat, cells)) = lattice(&pts, px_mm) else { if dbg { eprintln!("dots: no lattice"); } return None };
    if dbg { eprintln!("dots: lattice a={:?} b={:?}, {} on grid", lat.a, lat.b, cells.iter().flatten().count()); }
    let set: HashSet<(i64, i64)> = cells.iter().flatten().cloned().collect();
    if set.len() < 60 {
        return None;
    }
    let (pw, _) = period(&set, (1, 0), 64)?;
    let (ph, _) = period(&set, (0, 1), 48)?;
    if pw * ph < 24 {
        return None;
    }
    // Fold every dot into one copy of the pattern, and count the copies that are there.
    let (i0, j0) = (set.iter().map(|c| c.0).min()?, set.iter().map(|c| c.1).min()?);
    let mut per: HashMap<(i64, i64), Vec<(usize, usize)>> = HashMap::new();
    for &(i, j) in &set {
        per.entry(((i - i0).div_euclid(pw as i64), (j - j0).div_euclid(ph as i64))).or_default().push((((j - j0).rem_euclid(ph as i64)) as usize, ((i - i0).rem_euclid(pw as i64)) as usize));
    }
    let mut sizes: Vec<f64> = per.values().map(|v| v.len() as f64).collect();
    let typical = sizes.iter().cloned().fold(0.0, f64::max).max(median(&mut sizes).unwrap_or(0.0));
    #[allow(clippy::type_complexity)]
    let present: Vec<(&(i64, i64), &Vec<(usize, usize)>)> = per.iter().filter(|(_, v)| v.len() as f64 >= 0.5 * typical).collect();
    if present.len() < 2 {
        return None;
    }
    let mut votes = vec![vec![0f32; pw]; ph];
    for (_, v) in &present {
        for &(r, c) in v.iter() {
            votes[r][c] += 1.0;
        }
    }
    let tile: Vec<Vec<f32>> = votes.iter().map(|r| r.iter().map(|v| v / present.len() as f32).collect()).collect();
    let on: Vec<Vec<bool>> = tile.iter().map(|r| r.iter().map(|&v| v >= 0.5).collect()).collect();

    // DocuColor: 15 columns × 8 rows somewhere in the tile, any way up.
    let mut best: Option<(f64, usize, usize, usize, Reading)> = None;
    for o in 0..8 {
        let t = orient(&on, o);
        let (th, tw) = (t.len(), t[0].len());
        if th < 8 || tw < 15 {
            continue;
        }
        for oy in 0..th {
            for ox in 0..tw {
                let cell = |r: usize, c: usize| t[(oy + r) % th][(ox + c) % tw];
                let win: Vec<Vec<bool>> = (0..8).map(|r| (0..15).map(|c| cell(r, c)).collect()).collect();
                let margin_empty = (th > 8 || tw > 15)
                    && (th == 8 || ((0..15).all(|c| !cell(th - 1, c)) && (0..15).all(|c| !cell(8, c))))
                    && (tw == 15 || ((0..8).all(|r| !cell(r, tw - 1)) && (0..8).all(|r| !cell(r, 15))));
                if let Some(rd) = docucolor(&win, margin_empty, o)
                    && best.as_ref().is_none_or(|b| rd.score > b.0) {
                        best = Some((rd.score, o, oy, ox, rd));
                    }
            }
        }
    }
    let docucolor = best.as_ref().map(|(_, o, oy, ox, rd)| {
        // How many copies read the same on their own.
        let agreeing = present
            .iter()
            .filter(|(_, v)| {
                let mut own = vec![vec![false; pw]; ph];
                for &(r, c) in v.iter() {
                    own[r][c] = true;
                }
                let t = orient(&own, *o);
                let (th, tw) = (t.len(), t[0].len());
                let cells = || (0..8).flat_map(|r| (0..15).map(move |c| (r, c)));
                let extra = cells().filter(|&(r, c)| t[(oy + r) % th][(ox + c) % tw] && !rd.m[r][c]).count();
                let lost = cells().filter(|&(r, c)| !t[(oy + r) % th][(ox + c) % tw] && rd.m[r][c]).count();
                let dots = cells().filter(|&(r, c)| rd.m[r][c]).count();
                extra == 0 && lost * 4 <= dots
            })
            .count();
        let m = &rd.m;
        let v = |c: usize| value(m, c - 1);
        let y = v(8);
        DocuColor {
            matrix: m.clone(),
            serial: format!("{:02}{:02}{:02}{:02}", v(14), v(13), v(12), v(11)),
            year: if y >= 70 { 1900 + y } else { 2000 + y },
            month: v(7),
            day: v(6),
            hour: v(5),
            minute: v(2),
            col15: v(15),
            agreeing,
            corrected: rd.corrected,
            orientation: match o {
                0 => "upright",
                1 => "turned a quarter clockwise",
                2 => "upside down",
                3 => "turned a quarter anticlockwise",
                _ => "mirrored",
            }
            .into(),
        }
    });
    let unknown_ok = present.len() >= 4 && docucolor.is_none();
    if docucolor.is_none() && !unknown_ok {
        return None;
    }

    // A crop around the fullest copy for the app.
    let &(&(bi, bj), _) = present.iter().max_by_key(|(k, v)| (v.len(), -(k.0.abs() + k.1.abs())))?;
    let gi = i0 + bi * pw as i64;
    let gj = j0 + bj * ph as i64;
    let block_cells: Option<Vec<Vec<(f64, f64)>>> = best.as_ref().map(|(_, o, oy, ox, _)| {
        let tt = orient(&on, *o);
        let (th, tw) = (tt.len(), tt[0].len());
        (0..8)
            .map(|r| {
                (0..15)
                    .map(|c| {
                        let (rr, cc) = unorient((oy + r) % th, (ox + c) % tw, *o, ph, pw);
                        lat.at((gi + cc as i64) as f64, (gj + rr as i64) as f64)
                    })
                    .collect()
            })
            .collect()
    });
    // Unwrap cells that jumped a whole period so the block draws as one rectangle.
    let block_cells = block_cells.map(|mut bc| {
        let (ax, ay) = (lat.a.0 * pw as f64, lat.a.1 * pw as f64);
        let (bx, by) = (lat.b.0 * ph as f64, lat.b.1 * ph as f64);
        let anchor = bc[4][7];
        for row in bc.iter_mut() {
            for p in row.iter_mut() {
                for _ in 0..2 {
                    for (sx, sy) in [(ax, ay), (bx, by)] {
                        let d0 = (p.0 - anchor.0).hypot(p.1 - anchor.1);
                        for sign in [-1.0, 1.0] {
                            let q = (p.0 + sign * sx, p.1 + sign * sy);
                            if (q.0 - anchor.0).hypot(q.1 - anchor.1) < d0 - 1.0 {
                                *p = q;
                                break;
                            }
                        }
                    }
                }
            }
        }
        bc
    });
    let corners = [lat.at(gi as f64 - 0.5, gj as f64 - 0.5), lat.at((gi + pw as i64) as f64 - 0.5, gj as f64 - 0.5), lat.at((gi + pw as i64) as f64 - 0.5, (gj + ph as i64) as f64 - 0.5), lat.at(gi as f64 - 0.5, (gj + ph as i64) as f64 - 0.5)];
    let mut xs: Vec<f64> = corners.iter().map(|p| p.0).collect();
    let mut ys: Vec<f64> = corners.iter().map(|p| p.1).collect();
    if let Some(bc) = &block_cells {
        xs.extend(bc.iter().flatten().map(|p| p.0));
        ys.extend(bc.iter().flatten().map(|p| p.1));
    }
    let pad = 3.0 * px_mm;
    let cx0 = (xs.iter().cloned().fold(f64::MAX, f64::min) - pad).max(0.0) as usize;
    let cy0 = (ys.iter().cloned().fold(f64::MAX, f64::min) - pad).max(0.0) as usize;
    let cx1 = ((xs.iter().cloned().fold(f64::MIN, f64::max) + pad) as usize).min(w);
    let cy1 = ((ys.iter().cloned().fold(f64::MIN, f64::max) + pad) as usize).min(h);
    let view = (cx1 > cx0 + 8 && cy1 > cy0 + 8).then(|| {
        let (vw, vh) = (cx1 - cx0, cy1 - cy0);
        let mut crop = Vec::with_capacity(vw * vh * 3);
        for y in cy0..cy1 {
            crop.extend_from_slice(&rgb[(y * w + cx0) * 3..(y * w + cx1) * 3]);
        }
        let sh = |p: (f64, f64)| ((p.0 - cx0 as f64) as f32, (p.1 - cy0 as f64) as f32);
        View {
            w: vw,
            h: vh,
            rgb: crop,
            points: pts.iter().filter(|p| (p.0 as usize) >= cx0 && (p.0 as usize) < cx1 && (p.1 as usize) >= cy0 && (p.1 as usize) < cy1).map(|p| (p.0 - cx0 as f32, p.1 - cy0 as f32)).collect(),
            origin: sh(lat.o),
            across: (lat.a.0 as f32, lat.a.1 as f32),
            down: (lat.b.0 as f32, lat.b.1 as f32),
            block: block_cells.map(|bc| {
                let cells: Vec<Vec<(f32, f32)>> = bc.iter().map(|r| r.iter().map(|&p| sh(p)).collect()).collect();
                let half = |p: (f32, f32), q: (f32, f32)| (p.0 + (p.0 - q.0) * 0.5, p.1 + (p.1 - q.1) * 0.5);
                let tl = half(half(cells[0][0], cells[0][1]), cells[1][0]);
                let tr = half(half(cells[0][14], cells[0][13]), cells[1][14]);
                let br = half(half(cells[7][14], cells[7][13]), cells[6][14]);
                let bl = half(half(cells[7][0], cells[7][1]), cells[6][0]);
                Block { at: [tl, tr, br, bl], cells }
            }),
        }
    });
    let pa = lat.a.0.hypot(lat.a.1) / px_mm;
    let pb = lat.b.0.hypot(lat.b.1) / px_mm;
    Some(Scan {
        page,
        object,
        width: w,
        height: h,
        dpi,
        dots: cells.iter().flatten().count(),
        pitch_mm: ((pa * 1000.0).round() / 1000.0, (pb * 1000.0).round() / 1000.0),
        angle: (lat.a.1.atan2(lat.a.0).to_degrees() * 100.0).round() / 100.0,
        period: (pw, ph),
        repeats: present.len(),
        tile,
        docucolor,
        view,
    })
}

#[cfg(test)]
#[allow(clippy::needless_range_loop)]
mod tests {
    use super::*;

    /// Draw a DocuColor block the way the EFF describes it, for a page made in the test.
    pub(crate) fn block(serial: [u32; 4], y: u32, mo: u32, d: u32, hh: u32, mm: u32) -> Vec<Vec<bool>> {
        let mut m = vec![vec![false; 15]; 8];
        let mut put = |col: usize, v: u32| {
            for r in 1..8 {
                m[r][col - 1] = (v >> (7 - r)) & 1 == 1;
            }
        };
        put(2, mm);
        put(5, hh);
        put(6, d);
        put(7, mo);
        put(8, y % 100);
        put(10, 127);
        put(11, serial[3]);
        put(12, serial[2]);
        put(13, serial[1]);
        put(14, serial[0]);
        for r in 1..8 {
            let n = (1..15).filter(|&c| m[r][c]).count();
            m[r][0] = n % 2 == 0;
        }
        for c in 0..15 {
            let n = (1..8).filter(|&r| m[r][c]).count();
            m[0][c] = n % 2 == 0;
        }
        m
    }

    fn page(m: &[Vec<bool>], dpi: f64, turn: f64, lose: usize) -> (usize, usize, Vec<u8>) {
        let (w, h) = ((5.0 * dpi) as usize, (3.0 * dpi) as usize);
        let mut rgb = vec![247u8; w * h * 3];
        let px_mm = dpi / 25.4;
        let pitch = 1.016 * px_mm;
        let (c, s) = (turn.to_radians().cos(), turn.to_radians().sin());
        let mut k = 0usize;
        for tj in 0..((h as f64 / pitch / 12.0) as usize + 2) {
            for ti in 0..((w as f64 / pitch / 20.0) as usize + 2) {
                for r in 0..8 {
                    for col in 0..15 {
                        if !m[r][col] {
                            continue;
                        }
                        k += 1;
                        if lose > 0 && k.is_multiple_of(lose) {
                            continue;
                        }
                        let (gx, gy) = ((ti * 20 + col) as f64 * pitch + 40.0, (tj * 12 + r) as f64 * pitch + 30.0);
                        let (x, y) = (gx * c - gy * s, gx * s + gy * c);
                        for dy in -2i64..=2 {
                            for dx in -2i64..=2 {
                                let (px, py) = (x as i64 + dx, y as i64 + dy);
                                if px < 0 || py < 0 || px >= w as i64 || py >= h as i64 || (dx * dx + dy * dy) > 3 {
                                    continue;
                                }
                                let i = (py as usize * w + px as usize) * 3;
                                rgb[i + 2] = 190;
                            }
                        }
                    }
                }
            }
        }
        (w, h, rgb)
    }

    #[test]
    fn a_docucolor_block_is_read_back() {
        let m = block([21, 5, 66, 41], 2019, 3, 14, 9, 26);
        let (w, h, rgb) = page(&m, 600.0, 0.35, 17);
        let s = read(&rgb, w, h, 600.0, 1, 7).expect("grid found");
        assert_eq!(s.period, (20, 12));
        let d = s.docucolor.expect("decoded");
        assert_eq!(d.serial, "21056641");
        assert_eq!(d.printed(), "2019-03-14 09:26");
        assert_eq!(d.orientation, "upright");
        assert!(d.agreeing >= 2, "{}", d.agreeing);
        assert!(s.view.as_ref().is_some_and(|v| v.block.is_some()));
    }

    #[test]
    fn upside_down_scans_read_the_same() {
        let m = block([0, 65, 43, 21], 2005, 10, 17, 18, 50);
        let (w, h, mut rgb) = page(&m, 600.0, 0.0, 0);
        // Turn the page over: reverse the pixels.
        let n = w * h;
        for i in 0..n / 2 {
            for k in 0..3 {
                rgb.swap(i * 3 + k, (n - 1 - i) * 3 + k);
            }
        }
        let d = read(&rgb, w, h, 600.0, 1, 7).and_then(|s| s.docucolor).expect("decoded");
        assert_eq!(d.serial, "00654321");
        assert_eq!(d.printed(), "2005-10-17 18:50");
        assert_eq!(d.orientation, "upside down");
    }

    #[test]
    fn plain_paper_and_yellow_ink_have_no_grid() {
        let (w, h) = (1500, 1200);
        let mut rgb = vec![250u8; w * h * 3];
        // A highlighter stroke and scattered yellow noise.
        for y in 300..360 {
            for x in 100..1300 {
                rgb[(y * w + x) * 3 + 2] = 120;
            }
        }
        let mut seed = 12345u64;
        for _ in 0..400 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let (x, y) = ((seed >> 33) as usize % w, (seed >> 13) as usize % h);
            rgb[(y * w + x) * 3 + 2] = 200;
        }
        assert!(read(&rgb, w, h, 300.0, 1, 1).is_none());
    }

    #[test]
    fn orient_and_unorient_agree() {
        let t: Vec<Vec<(usize, usize)>> = (0..3).map(|r| (0..5).map(|c| (r, c)).collect()).collect();
        for o in 0..8 {
            let u = orient(&t, o);
            for (r, row) in u.iter().enumerate() {
                for (c, &orig) in row.iter().enumerate() {
                    assert_eq!(unorient(r, c, o, 3, 5), orig, "o={o} r={r} c={c}");
                }
            }
        }
    }
}
