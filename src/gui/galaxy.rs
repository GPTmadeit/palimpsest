//! Many documents as a star map: each file a star, each shared fingerprint a strand of light.
//! Stars are born as files are read, and a small physics simulation pulls related documents
//! into constellations.

use crate::constellation::{self, Link, LinkKind, Print};
use eframe::egui;
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use super::app::{AMBER, BG, CARD, CARD_HI, CYAN, DIM, FAINT, GREEN, INK, PANEL, RED, VIOLET, clip, ease_out, fade, mix};

pub enum Msg {
    Reading(usize, String),
    Star(Box<Print>, Vec<Link>),
    Done,
}

pub enum Action {
    Open(PathBuf),
    Home,
}

pub struct Galaxy {
    pub prints: Vec<Print>,
    pub links: Vec<Link>,
    pos: Vec<Vec2>,
    vel: Vec<Vec2>,
    born: Vec<f64>,
    rx: Receiver<Msg>,
    pub total: usize,
    reading: Option<(usize, String)>,
    done: bool,
    selected: Option<usize>,
    hover: Option<usize>,
    drag: Option<usize>,
    pan: Vec2,
    zoom: f32,
    t0: f64,
    paths: Vec<PathBuf>,
    /// The camera frames all the stars until someone pans or zooms by hand.
    auto: bool,
}

pub fn kind_color(k: LinkKind) -> Color32 {
    match k {
        LinkKind::SameDocument => Color32::from_rgb(255, 120, 200),
        LinkKind::SameFile => VIOLET,
        LinkKind::SameImage => AMBER,
        LinkKind::SamePrinter => super::printer::YELLOW,
        LinkKind::FontSession => CYAN,
        LinkKind::Passage => GREEN,
        LinkKind::Person => Color32::from_rgb(150, 160, 190),
    }
}

fn star_color(p: &Print) -> Color32 {
    if p.failed.is_some() {
        FAINT
    } else if p.recovered > 0 {
        AMBER
    } else if p.hidden > 0 {
        CYAN
    } else if p.measured > 0 || p.ghosts > 0 {
        VIOLET
    } else if !p.printers.is_empty() {
        super::printer::YELLOW
    } else {
        Color32::from_rgb(214, 222, 240)
    }
}

fn hash(i: u64) -> u64 {
    let mut x = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^ (x >> 29)
}

impl Galaxy {
    pub fn spawn(paths: Vec<PathBuf>, ctx: egui::Context, now: f64) -> Galaxy {
        let (tx, rx) = channel();
        let list = paths.clone();
        std::thread::spawn(move || {
            let mut prints: Vec<Print> = Vec::new();
            for (i, p) in list.iter().enumerate() {
                let _ = tx.send(Msg::Reading(i, p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                ctx.request_repaint();
                prints.push(constellation::read(p));
                let links = constellation::links_to(&prints, i);
                if tx.send(Msg::Star(Box::new(prints[i].clone()), links)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            let _ = tx.send(Msg::Done);
            ctx.request_repaint();
        });
        Galaxy { prints: Vec::new(), links: Vec::new(), pos: Vec::new(), vel: Vec::new(), born: Vec::new(), rx, total: paths.len(), reading: None, done: false, selected: None, hover: None, drag: None, pan: Vec2::ZERO, zoom: 1.0, t0: now, paths, auto: true }
    }

    fn poll(&mut self, now: f64) {
        for m in self.rx.try_iter().collect::<Vec<_>>() {
            match m {
                Msg::Reading(i, n) => self.reading = Some((i, n)),
                Msg::Star(p, links) => {
                    let i = self.prints.len();
                    // Born near what it links to, or on a spiral if alone.
                    let anchor = links.iter().map(|l| l.a).find(|&a| a < self.pos.len());
                    let h = hash(i as u64);
                    let jitter = vec2((h % 1000) as f32 / 1000.0 - 0.5, ((h >> 10) % 1000) as f32 / 1000.0 - 0.5) * 60.0;
                    let at = match anchor {
                        Some(a) => self.pos[a] + jitter,
                        None => {
                            let ang = i as f32 * 2.39996;
                            let r = 60.0 + 26.0 * (i as f32).sqrt() * 2.0;
                            vec2(ang.cos(), ang.sin()) * r
                        }
                    };
                    self.pos.push(at);
                    self.vel.push(Vec2::ZERO);
                    self.born.push(now);
                    self.prints.push(*p);
                    self.links.extend(links);
                }
                Msg::Done => {
                    self.done = true;
                    self.reading = None;
                }
            }
        }
    }

    /// One step of the layout: stars repel, links pull, everything drifts to the middle.
    fn simulate(&mut self, dt: f32) {
        let n = self.pos.len();
        if n == 0 {
            return;
        }
        let mut force = vec![Vec2::ZERO; n];
        for i in 0..n {
            for j in (i + 1)..n {
                let d = self.pos[i] - self.pos[j];
                let dist2 = d.length_sq().max(25.0);
                let f = d / dist2.sqrt() * (2600.0 / dist2).min(40.0);
                force[i] += f;
                force[j] -= f;
            }
        }
        // One spring per linked pair, as strong as their strongest link plus a little per extra.
        let mut pairs: BTreeMap<(usize, usize), f32> = BTreeMap::new();
        for l in &self.links {
            let e = pairs.entry((l.a, l.b)).or_insert(0.0);
            *e = e.max(l.kind.strength()) + 0.05;
        }
        for ((a, b), s) in pairs {
            if a >= n || b >= n {
                continue;
            }
            let d = self.pos[b] - self.pos[a];
            let len = d.length().max(0.01);
            let rest = 70.0 + 90.0 * (1.0 - s.min(1.0));
            let f = d / len * (len - rest) * 0.06 * s;
            force[a] += f;
            force[b] -= f;
        }
        let linked: Vec<bool> = (0..n).map(|i| self.links.iter().any(|l| l.a == i || l.b == i)).collect();
        for i in 0..n {
            force[i] -= self.pos[i] * if linked[i] { 0.004 } else { 0.0025 };
            if Some(i) == self.drag {
                self.vel[i] = Vec2::ZERO;
                continue;
            }
            self.vel[i] = (self.vel[i] + force[i] * dt * 60.0) * 0.82;
            let v = self.vel[i];
            self.pos[i] += v.clamp(vec2(-30.0, -30.0), vec2(30.0, 30.0)) * dt * 60.0 * 0.5;
        }
    }

    /// The whole screen. Returns what the app should do next.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        self.poll(now);
        self.simulate(dt);
        let mut action = None;
        egui::Panel::left("galaxy-side").resizable(true).default_size(360.0).frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(16, 14))).show(ui, |ui| {
            if let Some(a) = self.side(ui, now) {
                action = Some(a);
            }
        });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            if let Some(a) = self.sky(ui, now) {
                action = Some(a);
            }
        });
        ctx.request_repaint();
        action
    }

    fn side(&mut self, ui: &mut egui::Ui, now: f64) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.button("‹ Home").clicked() {
                action = Some(Action::Home);
            }
            ui.label(egui::RichText::new("constellation").size(18.0).color(VIOLET).strong());
        });
        ui.add_space(8.0);
        let groups = constellation::clusters(self.prints.len(), &self.links);
        let joined = groups.iter().filter(|g| g.len() > 1).count();
        let since = (now - self.t0) as f32;
        let roll = |n: usize| (n as f32 * ease_out(since / 1.5)).round() as usize;
        ui.label(egui::RichText::new(format!("{} documents", roll(self.prints.len()))).size(26.0).color(INK).strong());
        let pairs: std::collections::BTreeSet<(usize, usize)> = self.links.iter().map(|l| (l.a, l.b)).collect();
        ui.label(egui::RichText::new(format!("{} related pairs  ·  {} constellations", pairs.len(), joined)).size(13.0).color(DIM));
        // Progress while files are read.
        if !self.done {
            let k = self.prints.len() as f32 / self.total.max(1) as f32;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
            ui.painter().rect_filled(r, 3, CARD);
            ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * k, r.height())), 3, VIOLET);
            if let Some((i, n)) = &self.reading {
                ui.label(egui::RichText::new(format!("reading {} of {}: {}", i + 1, self.total, clip(n, 34))).size(11.5).color(DIM));
            }
        }
        ui.add_space(10.0);
        // Legend.
        for k in [LinkKind::SameDocument, LinkKind::SameFile, LinkKind::SameImage, LinkKind::SamePrinter, LinkKind::FontSession, LinkKind::Passage, LinkKind::Person] {
            let n = self.links.iter().filter(|l| l.kind == k).count();
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(22.0, 12.0), Sense::hover());
                ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(2.5, if n > 0 { kind_color(k) } else { FAINT }));
                ui.label(egui::RichText::new(format!("{}  ({n})", k.label())).size(12.0).color(if n > 0 { INK } else { FAINT }));
            });
        }
        ui.horizontal_wrapped(|ui| {
            for (c, t) in [(AMBER, "text recovered"), (CYAN, "hidden text"), (VIOLET, "redactions measured"), (super::printer::YELLOW, "printer dots")] {
                let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, c);
                ui.label(egui::RichText::new(t).size(11.5).color(DIM));
            }
        });
        ui.add_space(8.0);
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            match self.selected {
                Some(i) if i < self.prints.len() => {
                    if let Some(a) = self.details(ui, i) {
                        action = Some(a);
                    }
                }
                _ => {
                    ui.label(egui::RichText::new("Click a star to see what ties it to the others. Double-click to open it. Drag stars around; scroll to zoom.").size(12.5).color(DIM));
                    ui.add_space(6.0);
                    for (gi, g) in groups.iter().filter(|g| g.len() > 1).enumerate() {
                        ui.label(egui::RichText::new(format!("CONSTELLATION {}  ·  {} documents", gi + 1, g.len())).size(11.5).color(VIOLET).strong());
                        for &i in g {
                            if self.star_row(ui, i) {
                                self.selected = Some(i);
                            }
                        }
                        ui.add_space(6.0);
                    }
                    let alone: Vec<usize> = groups.iter().filter(|g| g.len() == 1).map(|g| g[0]).collect();
                    if !alone.is_empty() {
                        ui.label(egui::RichText::new(format!("ALONE  ·  {}", alone.len())).size(11.5).color(DIM).strong());
                        for i in alone {
                            if self.star_row(ui, i) {
                                self.selected = Some(i);
                            }
                        }
                    }
                }
            }
        });
        action
    }

    fn star_row(&self, ui: &mut egui::Ui, i: usize) -> bool {
        let p = &self.prints[i];
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        ui.painter().rect_filled(r, 5, fade(CARD_HI, h));
        ui.painter().circle_filled(pos2(r.left() + 10.0, r.center().y), 4.0, star_color(p));
        ui.painter().text(pos2(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, clip(&p.name, 40), FontId::proportional(12.5), if p.failed.is_some() { FAINT } else { INK });
        resp.clicked()
    }

    fn details(&mut self, ui: &mut egui::Ui, i: usize) -> Option<Action> {
        let mut action = None;
        let p = self.prints[i].clone();
        ui.horizontal(|ui| {
            if ui.small_button("‹ all").clicked() {
                self.selected = None;
            }
        });
        ui.label(egui::RichText::new(&p.name).size(16.0).color(star_color(&p)).strong());
        let title = p.title.trim_matches(['\'', '"', ' ']);
        if !title.is_empty() && !title.eq_ignore_ascii_case("untitled") {
            ui.label(egui::RichText::new(format!("“{}”", clip(title, 80))).size(12.5).color(INK));
        }
        if let Some(f) = &p.failed {
            ui.label(egui::RichText::new(f).size(12.5).color(RED));
        } else {
            let mut facts = vec![format!("{} pages", p.pages), format!("{} versions", p.versions), super::app::human(p.bytes)];
            if !p.created.is_empty() {
                facts.push(format!("created {}", p.created));
            }
            ui.label(egui::RichText::new(facts.join("  ·  ")).size(12.0).color(DIM));
            if !p.people.is_empty() {
                ui.label(egui::RichText::new(format!("people: {}", p.people.join(", "))).size(12.0).color(DIM));
            }
            if !p.tools.is_empty() {
                ui.label(egui::RichText::new(format!("made with: {}", clip(&p.tools.join(" › "), 90))).size(12.0).color(DIM));
            }
            let mut found = Vec::new();
            if p.recovered > 0 {
                found.push(format!("{} recovered", p.recovered));
            }
            if p.hidden > 0 {
                found.push(format!("{} hidden", p.hidden));
            }
            if p.measured > 0 {
                found.push(format!("{} redactions measured", p.measured));
            }
            if p.ghosts > 0 {
                found.push(format!("{} ghost letters", p.ghosts));
            }
            for (serial, when) in &p.printers {
                found.push(format!("printer {serial}, {when}"));
            }
            if !found.is_empty() {
                ui.label(egui::RichText::new(found.join("  ·  ")).size(12.5).color(star_color(&p)));
            }
            if ui.button(egui::RichText::new("Open this document  ›").color(AMBER)).clicked() {
                action = Some(Action::Open(self.paths[i].clone()));
            }
        }
        ui.add_space(8.0);
        let mut by_other: BTreeMap<usize, Vec<&Link>> = BTreeMap::new();
        for l in self.links.iter().filter(|l| l.a == i || l.b == i) {
            by_other.entry(if l.a == i { l.b } else { l.a }).or_default().push(l);
        }
        if by_other.is_empty() {
            ui.label(egui::RichText::new("Nothing ties this document to the others.").size(12.5).color(DIM));
        }
        let mut go = None;
        for (o, ls) in by_other {
            let other = &self.prints[o];
            egui::Frame::new().fill(CARD).corner_radius(8).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if ui.add(egui::Label::new(egui::RichText::new(format!("with  {}", clip(&other.name, 40))).size(13.0).color(INK)).sense(Sense::click())).clicked() {
                    go = Some(o);
                }
                for l in ls {
                    ui.horizontal_wrapped(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 10.0), Sense::hover());
                        ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(2.5, kind_color(l.kind)));
                        ui.label(egui::RichText::new(l.kind.label()).size(12.0).color(kind_color(l.kind)));
                    });
                    ui.label(egui::RichText::new(clip(&l.detail, 160)).size(11.5).color(DIM));
                }
            });
            ui.add_space(4.0);
        }
        if let Some(o) = go {
            self.selected = Some(o);
        }
        action
    }

    fn sky(&mut self, ui: &mut egui::Ui, now: f64) -> Option<Action> {
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.scope_id().with("sky"), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0, BG);
        // Background stars that twinkle, drifting slowly with the pan.
        for k in 0..260u64 {
            let h = hash(k + 7);
            let x = rect.left() + ((h % 10_000) as f32 / 10_000.0 * rect.width() + self.pan.x * 0.08).rem_euclid(rect.width());
            let y = rect.top() + (((h >> 16) % 10_000) as f32 / 10_000.0 * rect.height() + self.pan.y * 0.08).rem_euclid(rect.height());
            let tw = ((now * (0.6 + (h >> 40) as f64 % 7.0 * 0.2) + k as f64).sin() * 0.5 + 0.5) as f32;
            let size = 0.5 + ((h >> 32) % 3) as f32 * 0.35;
            p.circle_filled(pos2(x, y), size, fade(Color32::from_rgb(150, 160, 200), 0.15 + 0.35 * tw));
        }
        // Frame everything, gently, while nobody has taken the camera.
        if self.auto && !self.pos.is_empty() {
            let (mut lo, mut hi) = (self.pos[0], self.pos[0]);
            for v in &self.pos {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
            let size = (hi - lo) + vec2(220.0, 200.0);
            let z = (rect.width() / size.x).min(rect.height() / size.y).clamp(0.35, 2.4);
            let k = 0.06;
            self.zoom += (z - self.zoom) * k;
            let want = -((lo + hi) / 2.0) * self.zoom;
            self.pan += (want - self.pan) * k;
        }
        let center = rect.center() + self.pan;
        // Zoom around the pointer.
        if resp.hovered() {
            let (scroll, zd, ptr) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta(), i.pointer.hover_pos()));
            let f = zd * (scroll * 0.002).exp();
            if (f - 1.0).abs() > 1e-4
                && let Some(ptr) = ptr {
                    let before = (ptr - center) / self.zoom;
                    self.zoom = (self.zoom * f).clamp(0.2, 5.0);
                    self.auto = false;
                    let after = (ptr - center) / self.zoom;
                    self.pan += (after - before) * self.zoom;
                }
        }
        let center = rect.center() + self.pan;
        let zoom = self.zoom;
        let to_screen = |v: Vec2| -> Pos2 { center + v * zoom };
        // Which star is under the pointer.
        let ptr = ui.input(|i| i.pointer.hover_pos());
        let radius = |p: &Print| 5.0 + 2.6 * ((p.pages.max(1)) as f32).ln();
        self.hover = ptr.and_then(|m| (0..self.pos.len()).filter(|&i| (to_screen(self.pos[i]) - m).length() < radius(&self.prints[i]) * self.zoom.sqrt() + 8.0).min_by(|&a, &b| (to_screen(self.pos[a]) - m).length().total_cmp(&(to_screen(self.pos[b]) - m).length())));
        if resp.drag_started() {
            self.drag = self.hover;
        }
        if resp.dragged() {
            match self.drag {
                Some(i) => self.pos[i] += resp.drag_delta() / self.zoom,
                None => {
                    self.pan += resp.drag_delta();
                    self.auto = false;
                }
            }
        }
        if resp.drag_stopped() {
            self.drag = None;
        }
        let mut action = None;
        if resp.clicked() {
            self.selected = self.hover;
        }
        if resp.double_clicked() && self.hover.is_none() {
            self.auto = true;
        }
        if resp.double_clicked()
            && let Some(i) = self.hover
                && self.prints[i].failed.is_none() {
                    action = Some(Action::Open(self.paths[i].clone()));
                }
        // Strands: one per linked pair, coloured by the strongest tie, with light running along.
        let mut pairs: BTreeMap<(usize, usize), Vec<LinkKind>> = BTreeMap::new();
        for l in &self.links {
            pairs.entry((l.a, l.b)).or_default().push(l.kind);
        }
        let focus = self.selected.or(self.hover);
        for ((a, b), mut kinds) in pairs {
            if a >= self.pos.len() || b >= self.pos.len() {
                continue;
            }
            kinds.sort();
            kinds.dedup();
            let grow = ease_out(((now - self.born[a.max(b)]) / 0.9) as f32);
            let (pa, pb) = (to_screen(self.pos[a]), to_screen(self.pos[b]));
            let pb = pa + (pb - pa) * grow;
            let lit = focus.is_none_or(|f| f == a || f == b);
            let alpha = if lit { 0.85 } else { 0.12 };
            // Parallel strands, one per kind of tie.
            let dir = (pb - pa).normalized();
            let normal = vec2(-dir.y, dir.x);
            for (k, kind) in kinds.iter().enumerate() {
                let off = normal * ((k as f32 - (kinds.len() - 1) as f32 / 2.0) * 3.0);
                let c = kind_color(*kind);
                p.line_segment([pa + off, pb + off], Stroke::new(if *kind == LinkKind::Person { 1.0 } else { 1.6 }, fade(c, alpha * kind.strength().max(0.4))));
                if lit && grow >= 1.0 {
                    for s in 0..2 {
                        let t = ((now * 0.35 + (hash((a * 131 + b * 17 + k + s * 7) as u64) % 1000) as f64 / 1000.0) % 1.0) as f32;
                        let q = pa + off + (pb - pa) * t;
                        p.circle_filled(q, 2.2, fade(c, 0.9));
                        p.circle_filled(q, 5.0, fade(c, 0.15));
                    }
                }
            }
        }
        // Stars.
        for i in 0..self.pos.len() {
            let pr = &self.prints[i];
            let c = star_color(pr);
            let age = (now - self.born[i]) as f32;
            let k = ease_out(age / 0.6);
            let at = to_screen(self.pos[i]);
            let r = radius(pr) * self.zoom.sqrt() * (0.3 + 0.7 * k);
            let lit = focus.is_none_or(|f| f == i || self.links.iter().any(|l| (l.a == f && l.b == i) || (l.b == f && l.a == i)));
            let a = if lit { 1.0 } else { 0.35 };
            // Birth: a ring that expands and fades.
            if age < 1.2 {
                let rk = age / 1.2;
                p.circle_stroke(at, r + rk * 40.0, Stroke::new(2.0 * (1.0 - rk), fade(c, (1.0 - rk) * 0.8)));
            }
            let tw = ((now * 1.7 + i as f64 * 1.3).sin() * 0.5 + 0.5) as f32;
            let findings = pr.recovered + pr.hidden + pr.measured + pr.ghosts + pr.printers.len() > 0;
            for (g, s) in [(3.2, 0.05), (2.2, 0.09), (1.5, 0.16)] {
                p.circle_filled(at, r * g * if findings { 1.0 + 0.15 * tw } else { 1.0 }, fade(c, s * a * k));
            }
            p.circle_filled(at, r, fade(mix(c, Color32::WHITE, 0.35), a * k));
            if findings {
                // Spikes, like a bright star in a photograph.
                let len = r * (2.4 + 0.6 * tw);
                for d in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                    p.line_segment([at - d * len, at + d * len], Stroke::new(1.0, fade(c, 0.55 * a * k)));
                }
            }
            if self.selected == Some(i) {
                p.circle_stroke(at, r + 6.0 + tw * 2.0, Stroke::new(1.5, fade(INK, 0.9)));
            }
            let show_label = self.zoom > 0.7 || self.hover == Some(i) || self.selected == Some(i);
            if show_label {
                p.text(at + vec2(0.0, r + 6.0), Align2::CENTER_TOP, clip(&pr.name, 26), FontId::proportional(11.0), fade(if self.hover == Some(i) { INK } else { DIM }, a * k));
            }
        }
        // Hover card.
        if let (Some(i), Some(m)) = (self.hover, ptr) {
            let pr = &self.prints[i];
            let mut lines = vec![pr.name.clone()];
            let title = pr.title.trim_matches(['\'', '"', ' ']);
            if !title.is_empty() && !title.eq_ignore_ascii_case("untitled") {
                lines.push(clip(title, 48));
            }
            if let Some(f) = &pr.failed {
                lines.push(f.clone());
            } else {
                lines.push(format!("{} pages  ·  {} versions{}", pr.pages, pr.versions, if pr.created.is_empty() { String::new() } else { format!("  ·  {}", pr.created) }));
                let ties = self.links.iter().filter(|l| l.a == i || l.b == i).count();
                lines.push(format!("{ties} ties  ·  click for details, double-click to open"));
            }
            let text = lines.join("\n");
            let g = p.layout(text, FontId::proportional(12.0), INK, 340.0);
            let box_r = Rect::from_min_size(m + vec2(16.0, 12.0), g.size() + vec2(18.0, 12.0));
            p.rect_filled(box_r, 8, fade(PANEL, 0.95));
            p.rect_stroke(box_r, 8, Stroke::new(1.0, fade(star_color(pr), 0.6)), StrokeKind::Inside);
            p.galley(box_r.min + vec2(9.0, 6.0), g, INK);
        }
        if self.prints.is_empty() {
            p.text(rect.center(), Align2::CENTER_CENTER, "reading the first document…", FontId::proportional(15.0), DIM);
        }
        p.text(rect.right_bottom() + vec2(-14.0, -12.0), Align2::RIGHT_BOTTOM, "drag a star to move it  ·  drag the sky to pan  ·  scroll to zoom  ·  double-click the sky to frame all", FontId::proportional(11.0), FAINT);
        action
    }
}
