//! The Printer tab: a scan's yellow tracking dots brought out under a sweeping blue lamp, the grid
//! they sit on, and the DocuColor block read column by column.

use crate::dots::{DocuColor, Scan, View};
use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::collections::HashMap;

use super::app::{BG, CARD, CARD_HI, DIM, FAINT, INK, PANEL, ease_out, fade, mix};

pub(super) const YELLOW: Color32 = Color32::from_rgb(255, 222, 64);
const LAMP: Color32 = Color32::from_rgb(70, 120, 255);
const NIGHT: Color32 = Color32::from_rgb(8, 12, 26);

/// What each DocuColor column holds, per the EFF.
const COLUMNS: [&str; 15] = ["row parity", "minute", "unused", "unused", "hour", "day", "month", "year", "unused", "separator (all dots)", "serial, last 2 digits", "serial", "serial", "serial, first 2 digits", "unknown, fixed per printer"];

#[derive(Default)]
pub(super) struct Printer {
    /// Per scan: (the crop as scanned, the crop under the blue lamp).
    tex: HashMap<usize, (egui::TextureHandle, egui::TextureHandle)>,
    pub lamp: bool,
    /// Column of the matrix under the pointer, per scan.
    hover: HashMap<usize, usize>,
}

impl Printer {
    pub fn new() -> Printer {
        Printer { lamp: true, ..Default::default() }
    }
    pub fn clear(&mut self) {
        self.tex.clear();
        self.hover.clear();
    }
}

fn textures(ctx: &egui::Context, i: usize, v: &View) -> (egui::TextureHandle, egui::TextureHandle) {
    let mut plain = Vec::with_capacity(v.w * v.h * 4);
    let mut lamp = Vec::with_capacity(v.w * v.h * 4);
    // Paper's own tint, so the lamp shows what stands out from it.
    let mut ys: Vec<i32> = v.rgb.as_chunks::<3>().0.iter().step_by(7).map(|p| (p[0].min(p[1]) as i32) - p[2] as i32).collect();
    ys.sort_unstable();
    let base = ys.get(ys.len() / 2).copied().unwrap_or(0);
    for p in v.rgb.as_chunks::<3>().0 {
        plain.extend_from_slice(&[p[0], p[1], p[2], 255]);
        let lum = (p[0] as f32 + p[1] as f32 + p[2] as f32) / (3.0 * 255.0);
        let y = (((p[0].min(p[1]) as i32 - p[2] as i32 - base) as f32) / 38.0).clamp(0.0, 1.0);
        let y = y.powf(0.8);
        let ink = 0.25 + 0.75 * lum;
        let c = |n: u8, t: u8| -> u8 { (n as f32 * ink * (1.0 - y) + t as f32 * y).clamp(0.0, 255.0) as u8 };
        lamp.extend_from_slice(&[c(NIGHT.r(), 255), c(NIGHT.g(), 226), c(NIGHT.b(), 70), 255]);
    }
    let a = ctx.load_texture(format!("dots-plain-{i}"), egui::ColorImage::from_rgba_unmultiplied([v.w, v.h], &plain), egui::TextureOptions::LINEAR);
    let b = ctx.load_texture(format!("dots-lamp-{i}"), egui::ColorImage::from_rgba_unmultiplied([v.w, v.h], &lamp), egui::TextureOptions::LINEAR);
    (a, b)
}

/// Returns a page to show, when asked.
pub(super) fn tab(p: &mut Printer, ui: &mut egui::Ui, scans: &[Scan], since: f32, now: f64) -> Option<usize> {
    let mut go = None;
    ui.label(egui::RichText::new("Colour laser printers and copiers add a faint grid of yellow dots to every page: a code for the machine and the moment it printed. A colour scan of the page keeps them.").size(12.5).color(DIM));
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let txt = if p.lamp { "blue lamp: on" } else { "blue lamp: off" };
        if ui.add(egui::Button::new(egui::RichText::new(txt).color(if p.lamp { LAMP } else { DIM })).fill(CARD)).clicked() {
            p.lamp = !p.lamp;
        }
    });
    ui.add_space(6.0);
    for (i, s) in scans.iter().enumerate() {
        let k = ease_out((since - i as f32 * 0.15) / 0.5);
        let t = since - i as f32 * 0.4;
        if scan_card(p, ui, i, s, k, t, now) {
            go = Some(s.page);
        }
        ui.add_space(12.0);
    }
    if since < 9.0 {
        ui.ctx().request_repaint();
    }
    go
}

fn scan_card(p: &mut Printer, ui: &mut egui::Ui, i: usize, s: &Scan, k: f32, t: f32, now: f64) -> bool {
    let mut go = false;
    let title = format!("page {}  ·  image {}  ·  {}×{} at {:.0} dpi", s.page, s.object, s.width, s.height, s.dpi);
    ui.label(egui::RichText::new(title).size(11.5).color(fade(DIM, k)));
    let Some(v) = &s.view else { return false };
    let (plain, lamp) = p.tex.entry(i).or_insert_with(|| textures(ui.ctx(), i, v)).clone();
    let avail = ui.available_width();
    let scale = (avail / v.w as f32).min(2.5);
    let (r, resp) = ui.allocate_exact_size(vec2(v.w as f32 * scale, v.h as f32 * scale), Sense::hover());
    let painter = ui.painter_at(r.expand(2.0));
    let at = |q: (f32, f32)| pos2(r.left() + q.0 * scale, r.top() + q.1 * scale);
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let alpha = |c: Color32| fade(c, k);
    painter.image(plain.id(), r, uv, alpha(Color32::WHITE));
    // The blue lamp sweeps across, then stays on (or off, if switched off).
    let sweep = if p.lamp { ease_out(((t - 0.5) / 1.6).clamp(0.0, 1.0)) } else { 0.0 };
    if sweep > 0.0 {
        let x = r.left() + r.width() * sweep;
        let lit = Rect::from_min_max(r.min, pos2(x, r.bottom()));
        let u = Rect::from_min_max(pos2(0.0, 0.0), pos2(sweep, 1.0));
        painter.image(lamp.id(), lit, u, alpha(Color32::WHITE));
        if sweep < 1.0 {
            for j in 0..14 {
                let w = j as f32 * 2.0;
                painter.rect_filled(Rect::from_min_max(pos2(x - w, r.top()), pos2(x - w + 2.0, r.bottom())), 0.0, fade(LAMP, (1.0 - j as f32 / 14.0) * 0.35));
            }
            painter.line_segment([pos2(x, r.top()), pos2(x, r.bottom())], Stroke::new(2.0, fade(Color32::from_rgb(170, 200, 255), 0.9)));
        }
    }
    let lit = |q: Pos2| p.lamp && q.x <= r.left() + r.width() * sweep;
    // The grid fades in once the lamp has passed.
    let g = ease_out(((t - 2.0) / 0.8).clamp(0.0, 1.0));
    if g > 0.0 {
        let (ax, ay) = v.across;
        let (bx, by) = v.down;
        let span = (v.w.max(v.h) as f32 / ax.hypot(ay).max(1.0)) as i32 + 2;
        let (fi, fj) = {
            // Grid coordinates of the crop's corner, to start the lines from.
            let det = ax * by - ay * bx;
            let (dx, dy) = (-v.origin.0, -v.origin.1);
            (((dx * by - dy * bx) / det).floor() as i32, ((ax * dy - ay * dx) / det).floor() as i32)
        };
        let line_col = fade(if p.lamp { LAMP } else { FAINT }, 0.28 * g * k);
        for n in -1..=span {
            let i = (fi + n) as f32 - 0.5;
            let a = (v.origin.0 + i * ax + (fj as f32 - 1.5) * bx, v.origin.1 + i * ay + (fj as f32 - 1.5) * by);
            let b = (a.0 + (span as f32 + 3.0) * bx, a.1 + (span as f32 + 3.0) * by);
            painter.line_segment([at(a), at(b)], Stroke::new(1.0, line_col));
            let j = (fj + n) as f32 - 0.5;
            let a = (v.origin.0 + (fi as f32 - 1.5) * ax + j * bx, v.origin.1 + (fi as f32 - 1.5) * ay + j * by);
            let b = (a.0 + (span as f32 + 3.0) * ax, a.1 + (span as f32 + 3.0) * ay);
            painter.line_segment([at(a), at(b)], Stroke::new(1.0, line_col));
        }
        // Each dot gets a ring, popping in from left to right.
        for d in &v.points {
            let q = at(*d);
            let delay = (q.x - r.left()) / r.width().max(1.0) * 0.6;
            let a = ease_out(((t - 2.2 - delay) / 0.35).clamp(0.0, 1.0));
            if a > 0.0 && lit(q) {
                let pulse = 1.0 + 0.15 * ((now as f32 * 3.0 + q.x * 0.05).sin());
                painter.circle_stroke(q, (2.0 + 4.0 * (1.0 - a)) * pulse * scale.max(0.6), Stroke::new(1.0, fade(YELLOW, 0.75 * a * k)));
            }
        }
    }
    // The DocuColor block: outline drawn round, then its cells.
    let hovered_col = p.hover.get(&i).copied();
    if let (Some(b), Some(d)) = (&v.block, &s.docucolor) {
        let o = ease_out(((t - 3.0) / 0.9).clamp(0.0, 1.0));
        if o > 0.0 {
            let pts: Vec<Pos2> = b.at.iter().map(|q| at(*q)).collect();
            let total = 4.0 * o;
            for e in 0..4 {
                let part = (total - e as f32).clamp(0.0, 1.0);
                if part <= 0.0 {
                    break;
                }
                let (a, c) = (pts[e], pts[(e + 1) % 4]);
                painter.line_segment([a, a + (c - a) * part], Stroke::new(2.0, fade(YELLOW, k)));
            }
            for (rr, row) in b.cells.iter().enumerate() {
                for (cc, q) in row.iter().enumerate() {
                    let a = ease_out(((t - 3.6 - (rr * 15 + cc) as f32 * 0.008) / 0.3).clamp(0.0, 1.0));
                    if a <= 0.0 {
                        continue;
                    }
                    let q = at(*q);
                    let on = d.matrix[rr][cc];
                    let hot = hovered_col == Some(cc);
                    let rad = (0.28 * v.across.0.hypot(v.across.1) * scale).max(2.0);
                    if on {
                        painter.circle_filled(q, rad * if hot { 1.35 } else { 1.0 }, fade(YELLOW, a * k * if hot { 1.0 } else { 0.55 }));
                    } else if hot {
                        painter.circle_stroke(q, rad, Stroke::new(1.0, fade(INK, 0.6 * a * k)));
                    }
                }
            }
        }
    }
    if resp.hovered() {
        ui.ctx().request_repaint();
    }
    ui.add_space(8.0);
    match &s.docucolor {
        Some(d) => {
            if let Some(c) = matrix(ui, d, t, k) {
                p.hover.insert(i, c);
            } else {
                p.hover.remove(&i);
            }
            readout(ui, d, s, t, k);
        }
        None => unknown(ui, s, t, k),
    }
    ui.add_space(4.0);
    if ui.add(egui::Button::new(egui::RichText::new(format!("Show page {}  ›", s.page)).color(YELLOW)).fill(CARD)).clicked() {
        go = true;
    }
    go
}

/// The 15×8 block as a diagram; hovering a column explains it. Returns the hovered column.
fn matrix(ui: &mut egui::Ui, d: &DocuColor, t: f32, k: f32) -> Option<usize> {
    let w = ui.available_width().min(520.0);
    let cell = (w - 54.0) / 15.0;
    let h = cell * 8.0 + 44.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let painter = ui.painter_at(r);
    painter.rect_filled(r, 8.0, fade(PANEL, k));
    let x0 = r.left() + 48.0;
    let y0 = r.top() + 8.0;
    let hover = resp.hover_pos().and_then(|p| {
        let c = ((p.x - x0) / cell).floor();
        ((0.0..15.0).contains(&c) && p.y >= y0 && p.y <= y0 + cell * 8.0 + 30.0).then_some(c as usize)
    });
    for rr in 0..8 {
        let label = if rr == 0 { "par".to_string() } else { (1 << (7 - rr)).to_string() };
        painter.text(pos2(x0 - 8.0, y0 + (rr as f32 + 0.5) * cell), Align2::RIGHT_CENTER, label, FontId::monospace(10.0), fade(FAINT, k));
    }
    for c in 0..15 {
        let a = ease_out(((t - 4.2 - c as f32 * 0.07) / 0.35).clamp(0.0, 1.0));
        let hot = hover == Some(c);
        if hot {
            painter.rect_filled(Rect::from_min_size(pos2(x0 + c as f32 * cell, y0 - 4.0), vec2(cell, cell * 8.0 + 34.0)), 4.0, fade(CARD_HI, k));
        }
        for rr in 0..8 {
            let q = pos2(x0 + (c as f32 + 0.5) * cell, y0 + (rr as f32 + 0.5) * cell);
            let on = d.matrix[rr][c];
            let parity = rr == 0 || c == 0;
            if on {
                let col = if parity { mix(YELLOW, DIM, 0.45) } else { YELLOW };
                painter.circle_filled(q, cell * 0.3 * a.max(0.15), fade(col, k * a.max(0.25)));
            } else {
                painter.circle_filled(q, 1.5, fade(FAINT, k));
            }
        }
        let val = d.column(c + 1);
        let shown = match c + 1 {
            1 | 3 | 4 | 9 | 10 => String::new(),
            _ => format!("{:02}", (val as f32 * a) as u32),
        };
        painter.text(pos2(x0 + (c as f32 + 0.5) * cell, y0 + cell * 8.0 + 14.0), Align2::CENTER_CENTER, shown, FontId::monospace(11.0), fade(if hot { YELLOW } else { INK }, k * a.max(0.2)));
    }
    if let Some(c) = hover {
        let val = d.column(c + 1);
        resp.on_hover_text(format!("column {}: {} = {}", c + 1, COLUMNS[c], val));
    }
    hover
}

fn readout(ui: &mut egui::Ui, d: &DocuColor, s: &Scan, t: f32, k: f32) {
    let a = ease_out(((t - 5.4) / 0.6).clamp(0.0, 1.0));
    let type_in = |txt: &str, start: f32| -> String {
        let n = (((t - start) / 0.04).max(0.0) as usize).min(txt.chars().count());
        txt.chars().take(n).collect()
    };
    egui::Frame::new().fill(fade(BG, k)).corner_radius(8.0).inner_margin(12.0).stroke(Stroke::new(1.0, fade(YELLOW, 0.35 * a * k))).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new("PRINTER SERIAL").size(10.5).color(fade(DIM, k)));
        ui.label(egui::RichText::new(type_in(&d.serial, 5.4)).size(28.0).monospace().color(fade(YELLOW, k)));
        ui.add_space(2.0);
        ui.label(egui::RichText::new("PRINTED").size(10.5).color(fade(DIM, k)));
        ui.label(egui::RichText::new(type_in(&d.printed(), 5.8)).size(20.0).monospace().color(fade(INK, k)));
        ui.add_space(6.0);
        let notes = [
            format!("{} of {} copies on the page match on their own{}", d.agreeing, s.repeats, if d.corrected > 0 { format!("; {} dot put right by parity", d.corrected) } else { String::new() }),
            format!("{:.2} × {:.2} mm grid, read {}{}", s.pitch_mm.0, s.pitch_mm.1, d.orientation, if s.angle.abs() >= 0.05 { format!(", scan turned {:.2}°", s.angle) } else { String::new() }),
            "the time is the printer's own clock (zone unknown); the serial may be 6 digits (drop the first two)".to_string(),
            "Xerox DocuColor layout, as decoded by the EFF in 2005".to_string(),
        ];
        for (j, n) in notes.iter().enumerate() {
            let b = ease_out(((t - 6.2 - j as f32 * 0.12) / 0.4).clamp(0.0, 1.0));
            ui.label(egui::RichText::new(format!("• {n}")).size(11.5).color(fade(DIM, k * b)));
        }
    });
}

fn unknown(ui: &mut egui::Ui, s: &Scan, t: f32, k: f32) {
    let a = ease_out(((t - 3.0) / 0.6).clamp(0.0, 1.0));
    ui.label(egui::RichText::new(format!("A pattern of {}×{} grid places repeats {} times across this scan, on a {:.2} × {:.2} mm grid. It is not the DocuColor layout; other makers' codes have not been published, so palimpsest shows it but does not read it.", s.period.0, s.period.1, s.repeats, s.pitch_mm.0, s.pitch_mm.1)).size(12.0).color(fade(DIM, k * a)));
    let cols = s.period.0.max(1);
    let w = ui.available_width().min(520.0);
    let cell = (w / cols as f32).min(18.0);
    let (r, _) = ui.allocate_exact_size(vec2(cell * cols as f32, cell * s.period.1 as f32), Sense::hover());
    let painter = ui.painter_at(r);
    painter.rect_stroke(r, 4.0, Stroke::new(1.0, fade(CARD_HI, k)), StrokeKind::Outside);
    for (rr, row) in s.tile.iter().enumerate() {
        for (cc, v) in row.iter().enumerate() {
            if *v > 0.05 {
                let q = pos2(r.left() + (cc as f32 + 0.5) * cell, r.top() + (rr as f32 + 0.5) * cell);
                painter.circle_filled(q, cell * 0.32, fade(YELLOW, k * a * v.clamp(0.2, 1.0)));
            }
        }
    }
}
