//! Replaying a page's drawing commands to learn what is drawn where, in what order, and whether
//! anyone could actually see it.

use crate::doc::Pdf;
use crate::obj::{Dict, Lexer, Obj, Tok};
use crate::text::Font;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn new(a: f64, b: f64, c: f64, d: f64) -> Rect {
        Rect { x0: a.min(c), y0: b.min(d), x1: a.max(c), y1: b.max(d) }
    }
    pub fn from_points(p: &[(f64, f64)]) -> Rect {
        let mut r = Rect { x0: f64::MAX, y0: f64::MAX, x1: f64::MIN, y1: f64::MIN };
        for &(x, y) in p {
            r.x0 = r.x0.min(x);
            r.y0 = r.y0.min(y);
            r.x1 = r.x1.max(x);
            r.y1 = r.y1.max(y);
        }
        r
    }
    pub fn w(&self) -> f64 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f64 {
        self.y1 - self.y0
    }
    pub fn area(&self) -> f64 {
        self.w().max(0.0) * self.h().max(0.0)
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
    /// Share of this rectangle inside `o`.
    pub fn inside_share(&self, o: &Rect) -> f64 {
        let a = self.area();
        if a <= 0.0 {
            // Degenerate: test the centre.
            let (cx, cy) = ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0);
            return if cx >= o.x0 && cx <= o.x1 && cy >= o.y0 && cy <= o.y1 { 1.0 } else { 0.0 };
        }
        self.intersect(o).area() / a
    }
}

pub type Mat = [f64; 6];
pub const IDENT: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
pub fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

pub fn apply(m: &Mat, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

fn mat_of(o: Option<&Obj>) -> Option<Mat> {
    let a = o?.as_array()?;
    let v: Vec<f64> = a.iter().filter_map(Obj::as_f64).collect();
    (v.len() == 6).then(|| [v[0], v[1], v[2], v[3], v[4], v[5]])
}

pub fn rect_of(o: Option<&Obj>) -> Option<Rect> {
    let a = o?.as_array()?;
    let v: Vec<f64> = a.iter().filter_map(Obj::as_f64).collect();
    (v.len() == 4).then(|| Rect::new(v[0], v[1], v[2], v[3]))
}

/// One glyph as drawn.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub text: String,
    pub rect: Rect,
    /// Index into `Page::runs`.
    pub run: usize,
}

/// A text-showing operation's shared state.
#[derive(Clone, Debug)]
pub struct Run {
    pub seq: usize,
    #[allow(dead_code)]
    pub font: String,
    /// Height of the text on the page, in points.
    pub size: f64,
    /// Fill luminance 0 (black) .. 1 (white); None when unknown (patterns, ...).
    pub fill: Option<f64>,
    pub mode: u8,
    pub alpha: f64,
    /// Inside optional content that is switched off.
    pub off_layer: Option<String>,
    /// The part of the page the clipping path allowed, if any.
    pub clip: Option<Rect>,
    /// Index into `Page::fonts`.
    pub font_ix: Option<usize>,
    /// Width on the page, in points, of a glyph whose advance is one em.
    pub em: f64,
    /// Character and word spacing, in points on the page.
    pub tc: f64,
    pub tw: f64,
}

#[derive(Clone, Debug)]
pub struct Paint {
    pub seq: usize,
    pub rect: Rect,
    /// Luminance 0..1, None when unknown.
    pub fill: Option<f64>,
    pub alpha: f64,
    pub kind: PaintKind,
    pub off_layer: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PaintKind {
    /// A filled rectangle.
    Box,
    /// An image; `dark` when it is known to be (nearly) all black.
    Image { obj: Option<u32>, w: i64, h: i64, dark: bool },
    /// An annotation's appearance, drawn over the page.
    Annotation(String),
}

#[derive(Default, Debug)]
pub struct Page {
    pub runs: Vec<Run>,
    pub glyphs: Vec<Glyph>,
    pub paints: Vec<Paint>,
    pub fonts_used: HashSet<String>,
    pub images: Vec<(Option<u32>, Rect)>,
    /// The fonts the runs used.
    pub fonts: Vec<Rc<Font>>,
}

#[derive(Clone)]
struct GState {
    ctm: Mat,
    fill: Option<f64>,
    fill_n: usize,
    fill_space: Vec<u8>,
    alpha: f64,
    clip: Option<Rect>,
    // Text state
    font: Option<Rc<Font>>,
    font_name: String,
    size: f64,
    tc: f64,
    tw: f64,
    th: f64,
    tl: f64,
    rise: f64,
    mode: u8,
}

impl Default for GState {
    fn default() -> Self {
        GState { ctm: IDENT, fill: Some(0.0), fill_n: 1, fill_space: b"DeviceGray".to_vec(), alpha: 1.0, clip: None, font: None, font_name: String::new(), size: 0.0, tc: 0.0, tw: 0.0, th: 1.0, tl: 0.0, rise: 0.0, mode: 0 }
    }
}

fn lum_gray(g: f64) -> f64 {
    g.clamp(0.0, 1.0)
}
fn lum_rgb(r: f64, g: f64, b: f64) -> f64 {
    (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 1.0)
}
fn lum_cmyk(c: f64, m: f64, y: f64, k: f64) -> f64 {
    lum_rgb((1.0 - c) * (1.0 - k), (1.0 - m) * (1.0 - k), (1.0 - y) * (1.0 - k))
}

pub struct Interp<'a> {
    pdf: &'a Pdf,
    rev: usize,
    fonts: HashMap<(usize, Vec<u8>), Rc<Font>>,
    off: HashSet<u32>,
    page: Page,
    seq: usize,
    depth: usize,
}

impl<'a> Interp<'a> {
    pub fn new(pdf: &'a Pdf, rev: usize) -> Self {
        let off = off_layers(pdf, rev).into_iter().map(|(n, _)| n).collect();
        Interp { pdf, rev, fonts: HashMap::new(), off, page: Page::default(), seq: 0, depth: 0 }
    }

    /// Interpret a bare content stream (one no page points to any more) with borrowed resources.
    pub fn run_stream(mut self, data: &[u8], res: &Dict) -> Page {
        self.run(data, res, GState::default());
        self.page
    }

    pub fn run_page(mut self, page: &Dict) -> Page {
        let res = self.pdf.dict_get(self.rev, page, "Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_default();
        let mut data = Vec::new();
        if let Some(c) = self.pdf.dict_get(self.rev, page, "Contents") {
            let parts: Vec<Obj> = match &*c {
                Obj::Array(a) => a.clone(),
                _ => vec![page.get("Contents").cloned().unwrap_or(Obj::Null)],
            };
            for p in parts {
                if let Some(s) = self.pdf.resolve(self.rev, &p)
                    && let Some(st) = s.as_stream() {
                        data.extend_from_slice(self.pdf.decode(st).bytes());
                        data.push(b'\n');
                    }
            }
        }
        self.run(&data, &res, GState::default());
        self.annotations(page);
        self.page
    }

    /// Interpret a content stream; also used for annotation appearances.
    fn run(&mut self, data: &[u8], res: &Dict, gs0: GState) {
        self.depth += 1;
        if self.depth > 12 {
            self.depth -= 1;
            return;
        }
        let mut gs = gs0;
        let mut stack: Vec<GState> = Vec::new();
        let mut ops: Vec<Obj> = Vec::new();
        let mut path: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut rects: Vec<bool> = Vec::new();
        let mut tm = IDENT;
        let mut tlm = IDENT;
        let mut layers: Vec<Option<String>> = Vec::new();
        let mut pending_clip = false;
        let mut lx = Lexer::new(data, 0);
        while let Some(t) = lx.token() {
            let op = match t {
                Tok::Obj(o) => {
                    ops.push(o);
                    if ops.len() > 64 {
                        ops.remove(0);
                    }
                    continue;
                }
                Tok::Op(op) => op,
            };
            let n = |i: usize| -> f64 { ops.get(i).and_then(Obj::as_f64).unwrap_or(0.0) };
            let off_layer = layers.iter().rev().find_map(|l| l.clone());
            match op.as_slice() {
                b"q" => stack.push(gs.clone()),
                b"Q" => {
                    if let Some(g) = stack.pop() {
                        gs = g;
                    }
                }
                b"cm" if ops.len() >= 6 => {
                    let m = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    gs.ctm = mul(&m, &gs.ctm);
                }
                b"gs" => {
                    if let Some(name) = ops.first().and_then(Obj::as_name)
                        && let Some(eg) = self.resource(res, "ExtGState", name)
                            && let Some(d) = eg.as_dict()
                                && let Some(ca) = d.get("ca").and_then(Obj::as_f64) {
                                    gs.alpha = ca;
                                }
                }
                // Colour
                b"g" => {
                    gs.fill = Some(lum_gray(n(0)));
                    gs.fill_space = b"DeviceGray".to_vec();
                }
                b"rg" => {
                    gs.fill = Some(lum_rgb(n(0), n(1), n(2)));
                    gs.fill_space = b"DeviceRGB".to_vec();
                }
                b"k" => {
                    gs.fill = Some(lum_cmyk(n(0), n(1), n(2), n(3)));
                    gs.fill_space = b"DeviceCMYK".to_vec();
                }
                b"cs" => {
                    let name = ops.first().and_then(Obj::as_name).unwrap_or(b"DeviceGray").to_vec();
                    let (count, sep) = self.color_space(res, &name);
                    gs.fill_n = count;
                    gs.fill_space = if sep { b"Separation".to_vec() } else { name };
                    gs.fill = match count {
                        0 => None,
                        _ if sep => Some(0.0),
                        3 => Some(0.0),
                        4 => Some(0.0),
                        _ => Some(0.0),
                    };
                }
                b"sc" | b"scn" => {
                    let nums: Vec<f64> = ops.iter().filter_map(Obj::as_f64).collect();
                    gs.fill = if gs.fill_space == b"Separation" {
                        nums.first().map(|t| 1.0 - t.clamp(0.0, 1.0))
                    } else {
                        match nums.len() {
                            1 => Some(lum_gray(nums[0])),
                            3 => Some(lum_rgb(nums[0], nums[1], nums[2])),
                            4 => Some(lum_cmyk(nums[0], nums[1], nums[2], nums[3])),
                            _ => None,
                        }
                    };
                    let _ = gs.fill_n;
                }
                // Paths
                b"m" => path.push(vec![apply(&gs.ctm, n(0), n(1))]),
                b"l" => {
                    let p = apply(&gs.ctm, n(0), n(1));
                    match path.last_mut() {
                        Some(sp) => sp.push(p),
                        None => path.push(vec![p]),
                    }
                    rects.resize(path.len(), false);
                }
                b"c" | b"v" | b"y" => {
                    let k = if op == b"c" { 4 } else { 2 };
                    let p = apply(&gs.ctm, n(k), n(k + 1));
                    let c1 = apply(&gs.ctm, n(0), n(1));
                    if let Some(sp) = path.last_mut() {
                        sp.push(c1);
                        sp.push(p);
                    }
                    rects.resize(path.len(), false);
                }
                b"re" => {
                    let (x, y, w, h) = (n(0), n(1), n(2), n(3));
                    let pts = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].map(|(a, b)| apply(&gs.ctm, a, b));
                    path.push(pts.to_vec());
                    rects.resize(path.len() - 1, false);
                    rects.push(true);
                }
                b"h" => {}
                b"W" | b"W*" => pending_clip = true,
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"S" | b"s" | b"n" => {
                    let fills = !matches!(op.as_slice(), b"S" | b"s" | b"n");
                    if fills {
                        rects.resize(path.len(), false);
                        // A rectangle inside another in the same fill is a hole: the pair draws
                        // a frame (a table border), not a solid box.
                        let bounds: Vec<Rect> = path.iter().map(|sp| Rect::from_points(sp)).collect();
                        let nested = |i: usize| bounds.iter().enumerate().any(|(j, b)| j != i && path[j].len() >= 3 && path[i].len() >= 3 && (bounds[i].inside_share(b) > 0.99 || b.inside_share(&bounds[i]) > 0.99));
                        for (i, sp) in path.iter().enumerate() {
                            if sp.len() < 3 || nested(i) {
                                continue;
                            }
                            let r = Rect::from_points(sp);
                            let boxy = rects[i] || (sp.len() <= 8 && fills_its_box(sp));
                            if boxy && r.area() > 0.5 {
                                let r = match gs.clip {
                                    Some(c) => r.intersect(&c),
                                    None => r,
                                };
                                if r.w() > 0.0 && r.h() > 0.0 {
                                    self.seq += 1;
                                    self.page.paints.push(Paint { seq: self.seq, rect: r, fill: gs.fill, alpha: gs.alpha, kind: PaintKind::Box, off_layer: off_layer.clone() });
                                }
                            }
                        }
                    }
                    if pending_clip {
                        let all: Vec<(f64, f64)> = path.iter().flatten().copied().collect();
                        if !all.is_empty() {
                            let r = Rect::from_points(&all);
                            gs.clip = Some(match gs.clip {
                                Some(c) => c.intersect(&r),
                                None => r,
                            });
                        }
                        pending_clip = false;
                    }
                    path.clear();
                    rects.clear();
                }
                // Text
                b"BT" => {
                    tm = IDENT;
                    tlm = IDENT;
                }
                b"ET" => {}
                b"Tf" => {
                    if let Some(name) = ops.first().and_then(Obj::as_name) {
                        gs.font = self.font(res, name);
                        gs.font_name = gs.font.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| String::from_utf8_lossy(name).into_owned());
                    }
                    gs.size = n(1);
                }
                b"Tc" => gs.tc = n(0),
                b"Tw" => gs.tw = n(0),
                b"Tz" => gs.th = n(0) / 100.0,
                b"TL" => gs.tl = n(0),
                b"Ts" => gs.rise = n(0),
                b"Tr" => gs.mode = n(0) as u8,
                b"Td" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &tlm);
                    tm = tlm;
                }
                b"TD" => {
                    gs.tl = -n(1);
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, n(0), n(1)], &tlm);
                    tm = tlm;
                }
                b"Tm" if ops.len() >= 6 => {
                    tlm = [n(0), n(1), n(2), n(3), n(4), n(5)];
                    tm = tlm;
                }
                b"T*" => {
                    tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -gs.tl], &tlm);
                    tm = tlm;
                }
                b"Tj" | b"'" | b"\"" | b"TJ" => {
                    if op == b"'" || op == b"\"" {
                        if op == b"\"" {
                            gs.tw = n(0);
                            gs.tc = n(1);
                        }
                        tlm = mul(&[1.0, 0.0, 0.0, 1.0, 0.0, -gs.tl], &tlm);
                        tm = tlm;
                    }
                    let items: Vec<Obj> = match op.as_slice() {
                        b"TJ" => ops.first().and_then(Obj::as_array).map(|a| a.to_vec()).unwrap_or_default(),
                        _ => ops.last().filter(|o| matches!(o, Obj::Str(_))).cloned().into_iter().collect(),
                    };
                    self.show(&items, &mut tm, &gs, off_layer.clone());
                }
                // XObjects and inline images
                b"Do" => {
                    if let Some(name) = ops.first().and_then(Obj::as_name) {
                        self.xobject(res, name, &gs, off_layer.clone());
                    }
                }
                b"BI" => {
                    // Skip to ID, then over the binary data to EI.
                    let mut w = 0i64;
                    let mut h = 0i64;
                    let mut key: Option<Vec<u8>> = None;
                    while let Some(t) = lx.token() {
                        match t {
                            Tok::Op(o) if o == b"ID" => break,
                            Tok::Obj(Obj::Name(k)) if key.is_none() => key = Some(k),
                            Tok::Obj(v) => {
                                match key.as_deref() {
                                    Some(b"W") | Some(b"Width") => w = v.as_int().unwrap_or(0),
                                    Some(b"H") | Some(b"Height") => h = v.as_int().unwrap_or(0),
                                    _ => {}
                                }
                                key = None;
                            }
                            _ => key = None,
                        }
                    }
                    let start = lx.pos + 1;
                    let mut e = start;
                    while e + 2 < data.len() {
                        if crate::obj::is_ws(data[e]) && &data[e + 1..e + 3] == b"EI" && data.get(e + 3).is_none_or(|c| crate::obj::is_ws(*c) || crate::obj::is_delim(*c)) {
                            break;
                        }
                        e += 1;
                    }
                    lx.pos = (e + 3).min(data.len());
                    let r = unit_rect(&gs.ctm);
                    self.seq += 1;
                    self.page.images.push((None, r));
                    self.page.paints.push(Paint { seq: self.seq, rect: r, fill: None, alpha: gs.alpha, kind: PaintKind::Image { obj: None, w, h, dark: false }, off_layer: off_layer.clone() });
                }
                // Optional content
                b"BDC" => {
                    let hidden = match (ops.first().and_then(Obj::as_name), ops.get(1)) {
                        (Some(b"OC"), Some(Obj::Name(prop))) => self.oc_hidden(res, prop),
                        _ => None,
                    };
                    layers.push(hidden);
                }
                b"BMC" => layers.push(None),
                b"EMC" => {
                    layers.pop();
                }
                _ => {}
            }
            ops.clear();
        }
        self.depth -= 1;
    }

    fn show(&mut self, items: &[Obj], tm: &mut Mat, gs: &GState, off_layer: Option<String>) {
        let font = gs.font.clone().unwrap_or_else(|| Rc::new(Font::fallback(&gs.font_name)));
        let run = self.page.runs.len();
        self.seq += 1;
        // Height on the page of a 1-unit glyph box.
        let trm0 = mul(&mul(&[gs.size * gs.th, 0.0, 0.0, gs.size, 0.0, gs.rise], tm), &gs.ctm);
        let height = (trm0[2] * trm0[2] + trm0[3] * trm0[3]).sqrt();
        let em = (trm0[0] * trm0[0] + trm0[1] * trm0[1]).sqrt();
        let per = if gs.size.abs() > 1e-9 { em / gs.size.abs() } else { 0.0 };
        let font_ix = gs.font.as_ref().map(|f| match self.page.fonts.iter().position(|x| Rc::ptr_eq(x, f)) {
            Some(i) => i,
            None => {
                self.page.fonts.push(f.clone());
                self.page.fonts.len() - 1
            }
        });
        self.page.runs.push(Run { seq: self.seq, font: gs.font_name.clone(), size: height, fill: gs.fill, mode: gs.mode, alpha: gs.alpha, off_layer, clip: gs.clip, font_ix, em, tc: gs.tc * per, tw: gs.tw * per });
        self.page.fonts_used.insert(gs.font_name.clone());
        let (asc, desc) = match font.type3 {
            Some(_) => (1.0, 0.0),
            None => (0.8, -0.2),
        };
        for it in items {
            match it {
                Obj::Str(s) => {
                    for g in font.glyphs(s) {
                        let trm = mul(&mul(&[gs.size * gs.th, 0.0, 0.0, gs.size, 0.0, gs.rise], tm), &gs.ctm);
                        let w = g.advance;
                        let corners = [(0.0, desc), (w, desc), (w, asc), (0.0, asc)].map(|(x, y)| apply(&trm, x, y));
                        self.page.glyphs.push(Glyph { text: g.text, rect: Rect::from_points(&corners), run });
                        let tx = (g.advance * gs.size + gs.tc + if g.word_space { gs.tw } else { 0.0 }) * gs.th;
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                    }
                }
                o => {
                    if let Some(adj) = o.as_f64() {
                        let tx = -adj / 1000.0 * gs.size * gs.th;
                        *tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], tm);
                    }
                }
            }
        }
    }

    fn resource(&self, res: &Dict, kind: &str, name: &[u8]) -> Option<Rc<Obj>> {
        let cat = self.pdf.dict_get(self.rev, res, kind)?;
        let d = cat.as_dict()?;
        let v = d.0.iter().find(|(k, _)| k == name)?.1.clone();
        self.pdf.resolve(self.rev, &v)
    }

    fn font(&mut self, res: &Dict, name: &[u8]) -> Option<Rc<Font>> {
        let cat = self.pdf.dict_get(self.rev, res, "Font")?;
        let r = cat.as_dict()?.0.iter().find(|(k, _)| k == name)?.1.clone();
        let key = match r {
            Obj::Ref(n, _) => (n as usize, Vec::new()),
            _ => (usize::MAX, name.to_vec()),
        };
        if let Some(f) = self.fonts.get(&key) {
            return Some(f.clone());
        }
        let d = self.pdf.resolve(self.rev, &r)?;
        let f = Rc::new(Font::load(self.pdf, self.rev, d.as_dict()?));
        self.fonts.insert(key, f.clone());
        Some(f)
    }

    /// (component count, is a Separation/DeviceN tint space). Count 0 = pattern.
    fn color_space(&self, res: &Dict, name: &[u8]) -> (usize, bool) {
        match name {
            b"DeviceGray" | b"G" | b"CalGray" => return (1, false),
            b"DeviceRGB" | b"RGB" | b"CalRGB" | b"Lab" => return (3, false),
            b"DeviceCMYK" | b"CMYK" => return (4, false),
            b"Pattern" => return (0, false),
            _ => {}
        }
        let Some(cs) = self.resource(res, "ColorSpace", name) else { return (1, false) };
        match &*cs {
            Obj::Array(a) => match a.first().and_then(Obj::as_name) {
                Some(b"Separation") | Some(b"DeviceN") => (1, true),
                Some(b"ICCBased") => {
                    let n = a.get(1).and_then(|s| self.pdf.resolve(self.rev, s)).and_then(|s| s.as_dict().and_then(|d| d.int("N"))).unwrap_or(3);
                    (n as usize, false)
                }
                Some(b"Indexed") => (1, false),
                Some(b"Pattern") => (0, false),
                Some(b"CalRGB") | Some(b"Lab") => (3, false),
                _ => (1, false),
            },
            Obj::Name(n) => self.color_space(&Dict::default(), n),
            _ => (1, false),
        }
    }

    fn xobject(&mut self, res: &Dict, name: &[u8], gs: &GState, off_layer: Option<String>) {
        let Some(cat) = self.pdf.dict_get(self.rev, res, "XObject") else { return };
        let Some(r) = cat.as_dict().and_then(|d| d.0.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())) else { return };
        let num = r.as_ref().map(|x| x.0);
        let Some(o) = self.pdf.resolve(self.rev, &r) else { return };
        let Some(s) = o.as_stream() else { return };
        match s.dict.name("Subtype") {
            Some(b"Form") => {
                let m = mat_of(s.dict.get("Matrix")).unwrap_or(IDENT);
                let mut g = gs.clone();
                g.ctm = mul(&m, &gs.ctm);
                let fres = self.pdf.dict_get(self.rev, &s.dict, "Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_else(|| res.clone());
                let data = self.pdf.decode(s).bytes().to_vec();
                let hidden = s.dict.get("OC").and_then(|oc| self.oc_ref_hidden(oc));
                let before = self.page.runs.len();
                self.run(&data, &fres, g);
                if let Some(h) = hidden.or(off_layer) {
                    for r in &mut self.page.runs[before..] {
                        r.off_layer.get_or_insert(h.clone());
                    }
                }
            }
            Some(b"Image") => {
                let r = unit_rect(&gs.ctm);
                let w = s.dict.int("Width").unwrap_or(0);
                let h = s.dict.int("Height").unwrap_or(0);
                let mask = matches!(s.dict.get("ImageMask"), Some(Obj::Bool(true)));
                let dark = if mask { gs.fill.is_some_and(|f| f < 0.2) } else { image_is_dark(self.pdf, s) };
                self.seq += 1;
                self.page.images.push((num, r));
                self.page.paints.push(Paint { seq: self.seq, rect: r, fill: if dark { Some(0.0) } else { None }, alpha: gs.alpha, kind: PaintKind::Image { obj: num, w, h, dark }, off_layer });
            }
            _ => {}
        }
    }

    /// Optional content named in /Properties: the layer name if it is switched off.
    fn oc_hidden(&self, res: &Dict, prop: &[u8]) -> Option<String> {
        let cat = self.pdf.dict_get(self.rev, res, "Properties")?;
        let r = cat.as_dict()?.0.iter().find(|(k, _)| k == prop)?.1.clone();
        self.oc_ref_hidden(&r)
    }

    fn oc_ref_hidden(&self, r: &Obj) -> Option<String> {
        let num = r.as_ref()?.0;
        if self.off.contains(&num) {
            return Some(layer_name(self.pdf, self.rev, num));
        }
        // An OCMD: hidden if it lists an OFF group (the default /AnyOn policy is approximated).
        let d = self.pdf.resolve(self.rev, r)?;
        let d = d.as_dict()?;
        if d.is_type("OCMD") {
            let groups: Vec<u32> = match d.get("OCGs") {
                Some(Obj::Array(a)) => a.iter().filter_map(Obj::as_ref).map(|x| x.0).collect(),
                Some(Obj::Ref(n, _)) => vec![*n],
                _ => Vec::new(),
            };
            if !groups.is_empty() && groups.iter().all(|g| self.off.contains(g)) {
                return Some(layer_name(self.pdf, self.rev, groups[0]));
            }
        }
        None
    }

    /// Annotation appearances are drawn above the page. Interpreting them catches redaction marks
    /// and boxes drawn as annotations, the commonest "redaction" in practice.
    #[allow(clippy::unnecessary_to_owned)]
    fn annotations(&mut self, page: &Dict) {
        let Some(annots) = self.pdf.dict_get(self.rev, page, "Annots") else { return };
        let Some(list) = annots.as_array() else { return };
        for a in list.to_vec() {
            let Some(ad) = self.pdf.resolve(self.rev, &a) else { continue };
            let Some(ad) = ad.as_dict() else { continue };
            let sub = String::from_utf8_lossy(ad.name("Subtype").unwrap_or(b"?")).into_owned();
            let flags = ad.int("F").unwrap_or(0);
            if flags & 2 != 0 || flags & 32 != 0 {
                continue; // hidden or no-view: not drawn
            }
            let Some(rect) = rect_of(ad.get("Rect")) else { continue };
            let before = self.page.paints.len();
            if let Some(ap) = self.pdf.dict_get(self.rev, ad, "AP") {
                let n = ap.as_dict().and_then(|d| d.get("N")).cloned();
                let mut stream = n.and_then(|n| self.pdf.resolve(self.rev, &n));
                if let Some(s) = stream.clone()
                    && s.as_stream().is_none() {
                        // Appearance states: pick the current one.
                        let state = ad.name("AS").map(|x| x.to_vec());
                        stream = s.as_dict().and_then(|d| state.and_then(|st| d.0.iter().find(|(k, _)| *k == st).map(|(_, v)| v.clone()))).and_then(|v| self.pdf.resolve(self.rev, &v));
                    }
                if let Some(s) = stream.as_ref().and_then(|s| s.as_stream()) {
                    let bbox = rect_of(s.dict.get("BBox")).unwrap_or(rect);
                    let m = mat_of(s.dict.get("Matrix")).unwrap_or(IDENT);
                    let pts = [(bbox.x0, bbox.y0), (bbox.x1, bbox.y0), (bbox.x1, bbox.y1), (bbox.x0, bbox.y1)].map(|(x, y)| apply(&m, x, y));
                    let tb = Rect::from_points(&pts);
                    let sx = if tb.w() > 0.0 { rect.w() / tb.w() } else { 1.0 };
                    let sy = if tb.h() > 0.0 { rect.h() / tb.h() } else { 1.0 };
                    let fit = mul(&m, &[sx, 0.0, 0.0, sy, rect.x0 - tb.x0 * sx, rect.y0 - tb.y0 * sy]);
                    let res = self.pdf.dict_get(self.rev, &s.dict, "Resources").and_then(|r| r.as_dict().cloned()).unwrap_or_default();
                    let data = self.pdf.decode(s).bytes().to_vec();
                    let g = GState { ctm: fit, clip: Some(rect), ..GState::default() };
                    let runs_before = self.page.runs.len();
                    self.run(&data, &res, g);
                    // Text inside an annotation appearance (stamps, free text) is not page text.
                    self.page.runs.truncate(runs_before);
                    self.page.glyphs.retain(|gl| gl.run < runs_before);
                }
            } else if matches!(sub.as_str(), "Square" | "Redact" | "Polygon") {
                // No appearance stream: the viewer draws from /IC (interior colour).
                let ic = ad.get("IC").and_then(Obj::as_array).map(|a| a.iter().filter_map(Obj::as_f64).collect::<Vec<_>>());
                let fill = match ic.as_deref() {
                    Some([g]) => Some(lum_gray(*g)),
                    Some([r, g, b]) => Some(lum_rgb(*r, *g, *b)),
                    Some([c, m, y, k]) => Some(lum_cmyk(*c, *m, *y, *k)),
                    _ => None,
                };
                if fill.is_some() {
                    self.seq += 1;
                    self.page.paints.push(Paint { seq: self.seq, rect, fill, alpha: 1.0, kind: PaintKind::Box, off_layer: None });
                }
            }
            for p in &mut self.page.paints[before..] {
                p.kind = match &p.kind {
                    PaintKind::Box => PaintKind::Annotation(sub.clone()),
                    k => k.clone(),
                };
            }
        }
    }
}

/// A closed polygon that covers at least 90% of its bounding box acts as a box (hand-drawn
/// redaction shapes are often a hair off square).
fn fills_its_box(sp: &[(f64, f64)]) -> bool {
    let r = Rect::from_points(sp);
    if r.area() <= 0.0 {
        return false;
    }
    let mut a = 0.0;
    for i in 0..sp.len() {
        let (x0, y0) = sp[i];
        let (x1, y1) = sp[(i + 1) % sp.len()];
        a += x0 * y1 - x1 * y0;
    }
    (a / 2.0).abs() / r.area() > 0.9
}

#[cfg(test)]
fn axis_aligned(sp: &[(f64, f64)]) -> bool {
    let mut pts: Vec<(f64, f64)> = sp.to_vec();
    if pts.len() == 5 && (pts[0].0 - pts[4].0).abs() < 0.01 && (pts[0].1 - pts[4].1).abs() < 0.01 {
        pts.pop();
    }
    if pts.len() != 4 {
        return false;
    }
    (0..4).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        (a.0 - b.0).abs() < 0.01 || (a.1 - b.1).abs() < 0.01
    })
}

fn unit_rect(ctm: &Mat) -> Rect {
    let pts = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(x, y)| apply(ctm, x, y));
    Rect::from_points(&pts)
}

/// Small images that decode to nearly all black work as black boxes.
fn image_is_dark(pdf: &Pdf, s: &crate::obj::Stream) -> bool {
    let w = s.dict.int("Width").unwrap_or(0);
    let h = s.dict.int("Height").unwrap_or(0);
    let bpc = s.dict.int("BitsPerComponent").unwrap_or(8);
    if w <= 0 || h <= 0 || w * h > 1_000_000 || bpc != 8 {
        return false;
    }
    // Only plain colour spaces: in an Indexed image the bytes are palette positions, not shades.
    let plain = match s.dict.get("ColorSpace") {
        Some(Obj::Name(n)) => matches!(n.as_slice(), b"DeviceGray" | b"DeviceRGB" | b"G" | b"RGB"),
        None => true,
        _ => false,
    };
    if !plain {
        return false;
    }
    let crate::filters::Decoded::Data(d) = pdf.decode(s) else { return false };
    if d.is_empty() {
        return false;
    }
    let n = d.len() as f64;
    let mean = d.iter().map(|&b| b as f64).sum::<f64>() / n;
    let var = d.iter().map(|&b| (b as f64 - mean).powi(2)).sum::<f64>() / n;
    // A redaction block is uniform; a dark photo is not.
    if var.sqrt() > 12.0 {
        return false;
    }
    let inverted = s.dict.get("Decode").and_then(Obj::as_array).and_then(|a| a.first().and_then(Obj::as_f64)) == Some(1.0);
    if inverted { mean > 235.0 } else { mean < 20.0 }
}

/// Optional content groups switched off by default: (object number, name).
pub fn off_layers(pdf: &Pdf, rev: usize) -> Vec<(u32, String)> {
    let Some(cat) = pdf.catalog(rev) else { return Vec::new() };
    let Some(ocp) = cat.as_dict().and_then(|c| pdf.dict_get(rev, c, "OCProperties")) else { return Vec::new() };
    let Some(d) = ocp.as_dict().and_then(|o| pdf.dict_get(rev, o, "D")) else { return Vec::new() };
    let Some(off) = d.as_dict().and_then(|d| pdf.dict_get(rev, d, "OFF")) else { return Vec::new() };
    off.as_array().unwrap_or(&[]).iter().filter_map(Obj::as_ref).map(|(n, _)| (n, layer_name(pdf, rev, n))).collect()
}

pub fn layer_name(pdf: &Pdf, rev: usize, num: u32) -> String {
    pdf.get(rev, num)
        .and_then(|o| o.as_dict().and_then(|d| d.get("Name")).and_then(Obj::as_str).map(crate::text::pdf_string))
        .unwrap_or_else(|| format!("layer {num}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_compose_like_pdf() {
        // Scale then translate.
        let m = mul(&[2.0, 0.0, 0.0, 2.0, 0.0, 0.0], &[1.0, 0.0, 0.0, 1.0, 10.0, 5.0]);
        assert_eq!(apply(&m, 1.0, 1.0), (12.0, 7.0));
    }

    #[test]
    fn a_frame_is_not_a_box() {
        // Outer and inner rectangle filled together (a border), then text inside it.
        let content = b"0 g 10 10 200 100 re 12 12 196 96 re f* BT /F1 12 Tf 20 50 Td (inside the frame) Tj ET 0 g 300 10 50 20 re f";
        let pdf = crate::doc::Pdf::parse(b"%PDF-1.4\n".to_vec());
        let page = Interp::new(&pdf, 0).run_stream(content, &Dict::default());
        assert_eq!(page.paints.len(), 1, "only the solid box counts: {:?}", page.paints);
        assert!((page.paints[0].rect.x0 - 300.0).abs() < 0.01);
    }

    #[test]
    fn box_shapes() {
        assert!(axis_aligned(&[(0.0, 0.0), (5.0, 0.0), (5.0, 2.0), (0.0, 2.0)]));
        assert!(!axis_aligned(&[(0.0, 0.0), (5.0, 1.0), (5.0, 2.0), (0.0, 2.0)]));
        // The Mueller report's boxes: one corner 0.19 pt off.
        assert!(fills_its_box(&[(0.0, 0.0), (426.0, 0.0), (426.0, 14.79), (0.0, 14.603), (0.0, 0.0)]));
        // A triangle is not a box.
        assert!(!fills_its_box(&[(0.0, 0.0), (10.0, 0.0), (0.0, 10.0)]));
    }
}
