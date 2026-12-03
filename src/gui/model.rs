//! The window's view of a file: a worker thread owns the parsed PDF and hands the window plain
//! data, a report up front and page scenes on request.

use eframe::egui;
use crate::analysis::{self, Report};
use crate::content::{PaintKind, Rect};
use crate::doc::Pdf;
use crate::filters::Decoded;
use crate::hidden::{self, Kind};
use crate::obj::Obj;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub struct Glyph {
    pub text: String,
    pub rect: Rect,
    /// Fill luminance 0..1.
    pub lum: f32,
    pub kind: Option<Kind>,
    /// Part of a reported finding: lit up in x-ray.
    pub lit: bool,
    /// Never painted by a viewer (render mode 3/7, or fully transparent).
    pub invisible: bool,
    pub seq: usize,
}

pub struct Paint {
    pub rect: Rect,
    pub lum: Option<f32>,
    pub alpha: f32,
    pub seq: usize,
    /// Hides text: these fade away in x-ray mode.
    pub covers: bool,
    #[allow(dead_code)]
    pub annotation: bool,
}

pub struct Picture {
    pub rect: Rect,
    pub seq: usize,
    pub pixels: Option<Arc<egui::ColorImage>>,
    pub covers: bool,
}

pub struct Line {
    pub text: String,
    /// (glyph index, char range in `text`).
    pub glyphs: Vec<(usize, std::ops::Range<usize>)>,
}

pub struct PageView {
    pub rev: usize,
    pub index: usize,
    /// The visible page.
    pub page: Rect,
    /// Everything drawn, including what lies off the page.
    pub extent: Rect,
    pub glyphs: Vec<Glyph>,
    pub paints: Vec<Paint>,
    pub pictures: Vec<Picture>,
    pub lines: Vec<Line>,
    pub ocr: bool,
}

pub struct Loaded {
    pub name: String,
    pub bytes: usize,
    pub version: String,
    pub objects: usize,
    pub notes: Vec<String>,
    pub pages_per_rev: Vec<usize>,
    pub locked: bool,
    pub report: Option<Report>,
}

pub enum Req {
    Page(usize, usize),
    Extract(PathBuf),
    SaveRevision(usize, PathBuf),
}

pub enum Msg {
    Progress(String, f32),
    Ready(Box<Loaded>),
    Failed(String),
    Page(Arc<PageView>),
    Saved(Result<PathBuf, String>),
}

pub struct Worker {
    pub tx: Sender<Req>,
    pub rx: Receiver<Msg>,
}

pub fn spawn(name: String, data: Vec<u8>, password: String, ctx: egui::Context) -> Worker {
    let (tx, req_rx) = channel::<Req>();
    let (msg_tx, rx) = channel::<Msg>();
    std::thread::spawn(move || {
        let send = |m: Msg| {
            let _ = msg_tx.send(m);
            ctx.request_repaint();
        };
        let mut data = data;
        if data.starts_with(&[0x1f, 0x8b]) {
            let mut out = Vec::new();
            if std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(&data[..]), &mut out).is_ok() {
                data = out;
            }
        }
        if data.len() < 8 || crate::obj::find(&data[..data.len().min(1024)], b"%PDF-").is_none() {
            send(Msg::Failed(format!("{name} doesn't look like a PDF (no %PDF- header in the first 1 KB)")));
            return;
        }
        send(Msg::Progress("reading the file's layers".into(), 0.02));
        let pdf = Pdf::parse_with_password(data, password.as_bytes());
        let locked = pdf.locked();
        let report = if locked {
            None
        } else {
            let path = std::path::Path::new(&name);
            Some(analysis::analyse_with(&pdf, path, &|stage, f| send(Msg::Progress(stage.to_string(), 0.05 + f * 0.95))))
        };
        let loaded = Loaded {
            name: name.clone(),
            bytes: pdf.data.len(),
            version: pdf.version.clone(),
            objects: pdf.bodies.len(),
            notes: pdf.notes.clone(),
            pages_per_rev: (0..pdf.revs.len()).map(|r| pdf.pages(r).len()).collect(),
            locked,
            report,
        };
        send(Msg::Ready(Box::new(loaded)));
        while let Ok(req) = req_rx.recv() {
            match req {
                Req::Page(rev, index) => {
                    if let Some(v) = page_view(&pdf, rev, index) {
                        send(Msg::Page(Arc::new(v)));
                    }
                }
                Req::Extract(dir) => {
                    let rep = analysis::analyse(&pdf, std::path::Path::new(&name));
                    let r = analysis::write_extract(&pdf, &rep, &dir).map(|_| dir.clone()).map_err(|e| format!("{e:#}"));
                    send(Msg::Saved(r));
                }
                Req::SaveRevision(rev, path) => {
                    let r = std::fs::write(&path, pdf.revision_bytes(rev)).map(|_| path.clone()).map_err(|e| e.to_string());
                    send(Msg::Saved(r));
                }
            }
        }
    });
    Worker { tx, rx }
}

pub fn page_view(pdf: &Pdf, rev: usize, index: usize) -> Option<PageView> {
    let pages = pdf.pages(rev);
    let (_, dict) = pages.get(index)?;
    let scan = hidden::scan_page(pdf, rev, index + 1, dict);
    let page = hidden::page_box(pdf, rev, dict);
    let p = &scan.page;
    let glyphs: Vec<Glyph> = p
        .glyphs
        .iter()
        .zip(&scan.kinds)
        .zip(&scan.reported)
        .map(|((g, k), lit)| {
            let run = &p.runs[g.run];
            Glyph { text: g.text.clone(), rect: g.rect, lum: run.fill.unwrap_or(0.0) as f32, kind: k.clone(), lit: *lit, invisible: matches!(run.mode, 3 | 7) || run.alpha < 0.05, seq: run.seq }
        })
        .collect();
    // Which paints hide text: anything drawn after a covered glyph and over it.
    let covered: Vec<&Glyph> = glyphs.iter().filter(|g| matches!(g.kind, Some(Kind::Covered | Kind::CoveredLabel | Kind::WhitedOut | Kind::UnderImage))).collect();
    let under: Vec<&Glyph> = glyphs.iter().filter(|g| matches!(g.kind, Some(Kind::Highlighted))).collect();
    let mut paints = Vec::new();
    let mut pictures = Vec::new();
    for pt in &p.paints {
        let covers = covered.iter().any(|g| g.seq < pt.seq && g.rect.inside_share(&pt.rect) > 0.5) || under.iter().any(|g| g.seq > pt.seq && g.rect.inside_share(&pt.rect) > 0.5);
        match &pt.kind {
            PaintKind::Image { obj, dark, .. } => {
                let pixels = if *dark { None } else { obj.and_then(|n| decode_image(pdf, rev, n)).map(Arc::new) };
                if *dark {
                    paints.push(Paint { rect: pt.rect, lum: Some(0.0), alpha: pt.alpha as f32, seq: pt.seq, covers, annotation: false });
                } else {
                    pictures.push(Picture { rect: pt.rect, seq: pt.seq, pixels, covers });
                }
            }
            PaintKind::Box => paints.push(Paint { rect: pt.rect, lum: pt.fill.map(|f| f as f32), alpha: pt.alpha as f32, seq: pt.seq, covers, annotation: false }),
            PaintKind::Annotation(_) => paints.push(Paint { rect: pt.rect, lum: pt.fill.map(|f| f as f32), alpha: pt.alpha as f32, seq: pt.seq, covers, annotation: true }),
        }
    }
    let mut extent = page;
    for g in &glyphs {
        if g.rect.w() < 5000.0 && g.rect.h() < 5000.0 && g.rect.x0.is_finite() && g.rect.y0.is_finite() {
            extent = Rect::new(extent.x0.min(g.rect.x0), extent.y0.min(g.rect.y0), extent.x1.max(g.rect.x1), extent.y1.max(g.rect.y1));
        }
    }
    // Keep the view sane if something is placed absurdly far away.
    let pad = page.w().max(page.h());
    extent = Rect::new(extent.x0.max(page.x0 - pad), extent.y0.max(page.y0 - pad), extent.x1.min(page.x1 + pad), extent.y1.min(page.y1 + pad));
    let lines = crate::layout::lines(p, &|_| true)
        .into_iter()
        .map(|l| {
            let mut text = String::new();
            let mut gl = Vec::new();
            let mut prev: Option<usize> = None;
            for &i in &l.glyphs {
                let g = &p.glyphs[i];
                if let Some(pi) = prev {
                    let pg = &p.glyphs[pi];
                    let h = g.rect.h().max(pg.rect.h()).max(0.1);
                    if g.rect.x0 - pg.rect.x1 > h * 0.18 && !text.ends_with(' ') && !g.text.starts_with(' ') {
                        text.push(' ');
                    }
                }
                let start = text.chars().count();
                text.push_str(&g.text);
                gl.push((i, start..text.chars().count()));
                prev = Some(i);
            }
            Line { text, glyphs: gl }
        })
        .collect();
    Some(PageView { rev, index, page, extent, glyphs, paints, pictures, lines, ocr: scan.ocr })
}

const MAX_SIDE: u32 = 1400;

/// An image XObject as pixels, scaled down to keep memory in check.
fn decode_image(pdf: &Pdf, rev: usize, num: u32) -> Option<egui::ColorImage> {
    let o = pdf.get(rev, num)?;
    let s = o.as_stream()?;
    let d = &s.dict;
    let w = d.int("Width")?.max(1) as usize;
    let h = d.int("Height")?.max(1) as usize;
    if matches!(d.get("ImageMask"), Some(Obj::Bool(true))) {
        return None;
    }
    match pdf.decode(s) {
        Decoded::Image(bytes, f) if f == "DCTDecode" || f == "DCT" => {
            let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?;
            let img = if img.width().max(img.height()) > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
            let rgba = img.to_rgba8();
            Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
        }
        Decoded::Data(raw) | Decoded::Partial(raw, _) => {
            let bpc = d.int("BitsPerComponent").unwrap_or(8) as usize;
            let cs = d.get("ColorSpace").and_then(|c| pdf.resolve(rev, c));
            // (components, palette for Indexed)
            let (comps, palette): (usize, Option<(usize, Vec<u8>)>) = match cs.as_deref() {
                Some(Obj::Name(n)) if n == b"DeviceRGB" || n == b"CalRGB" => (3, None),
                Some(Obj::Name(n)) if n == b"DeviceCMYK" => (4, None),
                Some(Obj::Array(a)) => match a.first().and_then(Obj::as_name) {
                    Some(b"ICCBased") => (a.get(1).and_then(|x| pdf.resolve(rev, x)).and_then(|x| x.as_dict().and_then(|d| d.int("N"))).unwrap_or(3) as usize, None),
                    Some(b"Indexed") => {
                        let base = a.get(1).and_then(|x| pdf.resolve(rev, x));
                        let bn = match base.as_deref() {
                            Some(Obj::Name(n)) if n == b"DeviceGray" => 1,
                            Some(Obj::Name(n)) if n == b"DeviceCMYK" => 4,
                            Some(Obj::Array(b)) if b.first().and_then(Obj::as_name) == Some(b"ICCBased") => b.get(1).and_then(|x| pdf.resolve(rev, x)).and_then(|x| x.as_dict().and_then(|d| d.int("N"))).unwrap_or(3) as usize,
                            _ => 3,
                        };
                        let lut = match a.get(3).and_then(|x| pdf.resolve(rev, x)).as_deref() {
                            Some(Obj::Str(s)) => s.clone(),
                            Some(Obj::Stream(st)) => pdf.decode(st).bytes().to_vec(),
                            _ => Vec::new(),
                        };
                        (1, Some((bn, lut)))
                    }
                    Some(b"CalRGB") | Some(b"Lab") => (3, None),
                    _ => (1, None),
                },
                _ => (1, None),
            };
            if bpc != 8 && bpc != 1 && !(palette.is_some() && matches!(bpc, 2 | 4)) {
                return None;
            }
            let row_bits = w * comps * bpc;
            let row_bytes = row_bits.div_ceil(8);
            if raw.len() < row_bytes * h / 2 {
                return None;
            }
            let step = (w.max(h) as f32 / MAX_SIDE as f32).ceil().max(1.0) as usize;
            let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
            let mut px = Vec::with_capacity(ow * oh * 4);
            let sample = |row: &[u8], i: usize| -> u8 {
                match bpc {
                    8 => *row.get(i).unwrap_or(&0),
                    _ => {
                        let bit = i * bpc;
                        let b = *row.get(bit / 8).unwrap_or(&0);
                        let v = (b >> (8 - bpc - bit % 8)) & ((1u16 << bpc) - 1) as u8;
                        if palette.is_some() { v } else { (v as u32 * 255 / ((1u32 << bpc) - 1)) as u8 }
                    }
                }
            };
            let decode_inverted = d.get("Decode").and_then(Obj::as_array).and_then(|a| a.first().and_then(Obj::as_f64)) == Some(1.0);
            for y in (0..h).step_by(step) {
                let row = raw.get(y * row_bytes..(y + 1) * row_bytes).unwrap_or(&[]);
                for x in (0..w).step_by(step) {
                    let rgb = if let Some((bn, lut)) = &palette {
                        let idx = sample(row, x) as usize * bn;
                        let c = |k: usize| *lut.get(idx + k).unwrap_or(&0);
                        match bn {
                            1 => [c(0); 3],
                            4 => cmyk(c(0), c(1), c(2), c(3)),
                            _ => [c(0), c(1), c(2)],
                        }
                    } else {
                        match comps {
                            1 => {
                                let v = sample(row, x);
                                let v = if decode_inverted { 255 - v } else { v };
                                [v; 3]
                            }
                            3 => [sample(row, x * 3), sample(row, x * 3 + 1), sample(row, x * 3 + 2)],
                            4 => cmyk(sample(row, x * 4), sample(row, x * 4 + 1), sample(row, x * 4 + 2), sample(row, x * 4 + 3)),
                            _ => [sample(row, x * comps); 3],
                        }
                    };
                    px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                }
            }
            Some(egui::ColorImage::from_rgba_unmultiplied([ow, oh], &px))
        }
        _ => None,
    }
}

fn cmyk(c: u8, m: u8, y: u8, k: u8) -> [u8; 3] {
    let k = 255 - k as u32;
    [((255 - c as u32) * k / 255) as u8, ((255 - m as u32) * k / 255) as u8, ((255 - y as u32) * k / 255) as u8]
}
