//! The window: a home screen, an animated analysis, and an x-ray page view with the findings
//! beside it.

use eframe::egui;
use super::model::{self, Loaded, Msg, PageView, Req, Worker};
use crate::hidden::Kind;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

// ── Palette ─────────────────────────────────────────────────────────────────────────────────
pub(super) const BG: Color32 = Color32::from_rgb(14, 15, 19);
pub(super) const PANEL: Color32 = Color32::from_rgb(22, 24, 30);
pub(super) const CARD: Color32 = Color32::from_rgb(30, 33, 41);
pub(super) const CARD_HI: Color32 = Color32::from_rgb(40, 44, 55);
pub(super) const INK: Color32 = Color32::from_rgb(226, 222, 212);
pub(super) const DIM: Color32 = Color32::from_rgb(132, 136, 148);
pub(super) const FAINT: Color32 = Color32::from_rgb(70, 74, 86);
pub(super) const AMBER: Color32 = Color32::from_rgb(255, 176, 46);
pub(super) const CYAN: Color32 = Color32::from_rgb(64, 214, 230);
pub(super) const RED: Color32 = Color32::from_rgb(255, 92, 92);
pub(super) const GREEN: Color32 = Color32::from_rgb(98, 214, 132);
pub(super) const VIOLET: Color32 = Color32::from_rgb(170, 128, 255);
const PAPER: Color32 = Color32::from_rgb(246, 243, 234);
const FILM: Color32 = Color32::from_rgb(16, 26, 38);

pub(super) fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) / 2.0 }
}
pub(super) fn fade(c: Color32, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * a) as u8)
}
pub(super) fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}
fn gray(l: f32) -> Color32 {
    let v = (l.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(v, v, v)
}

#[derive(Clone, Copy, PartialEq)]
struct Cam {
    cx: f64,
    cy: f64,
    zoom: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Findings,
    Versions,
    Leftovers,
    Traces,
    Timeline,
    Oracle,
    Printer,
}

enum Screen {
    Home,
    Loading { name: String, stage: String, frac: f32, shown: f32, t0: f64 },
    Ready,
    Failed(String),
    Galaxy,
}

/// What to show once a page arrives: a rectangle to fly to, or words to find.
#[derive(Clone)]
enum Target {
    Rect([f64; 4]),
    Words(String),
}

pub struct App {
    screen: Screen,
    worker: Option<Worker>,
    source: Option<(String, Vec<u8>)>,
    password: String,
    loaded: Option<Box<Loaded>>,
    pages: HashMap<(usize, usize), Arc<PageView>>,
    pending: HashSet<(usize, usize)>,
    arrived: HashMap<(usize, usize), f64>,
    textures: HashMap<(usize, usize, usize), egui::TextureHandle>,
    rev: usize,
    page: usize,
    rev_changed: f64,
    xray: bool,
    tab: Tab,
    cam: Option<Cam>,
    cam_from: Option<Cam>,
    cam_to: Option<Cam>,
    cam_t0: f64,
    focus: Option<([f64; 4], f64)>,
    want: Option<(usize, usize, Target)>,
    selected: Option<usize>,
    ready_t0: f64,
    tab_t0: f64,
    toast: Option<(String, f64, bool)>,
    started: f64,
    pages_per_rev: Vec<usize>,
    xray_was: bool,
    xray_t0: f64,
    /// Names typed into the Oracle tab, and what they fit.
    suspects: String,
    suspects_seen: String,
    suspect_fits: Vec<Vec<crate::oracle::Fit>>,
    /// Per measured redaction: when its reel last started spinning, and which fit it lands on.
    reels: HashMap<usize, (f64, usize)>,
    /// Many documents as a star map, kept while one of them is open.
    galaxy: Option<super::galaxy::Galaxy>,
    printer: super::printer::Printer,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        let mut v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = BG;
        v.override_text_color = Some(INK);
        v.widgets.inactive.bg_fill = CARD;
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.hovered.weak_bg_fill = CARD_HI;
        v.widgets.active.weak_bg_fill = CARD_HI;
        v.selection.bg_fill = fade(AMBER, 0.35);
        v.selection.stroke = Stroke::new(1.0, AMBER);
        ctx.set_visuals(v);
        ctx.all_styles_mut(|s| {
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.animation_time = 0.18;
        });
        let mut app = App {
            screen: Screen::Home,
            worker: None,
            source: None,
            password: String::new(),
            loaded: None,
            pages: HashMap::new(),
            pending: HashSet::new(),
            arrived: HashMap::new(),
            textures: HashMap::new(),
            rev: 0,
            page: 0,
            rev_changed: 0.0,
            xray: false,
            tab: Tab::Findings,
            cam: None,
            cam_from: None,
            cam_to: None,
            cam_t0: 0.0,
            focus: None,
            want: None,
            selected: None,
            ready_t0: 0.0,
            tab_t0: 0.0,
            toast: None,
            started: 0.0,
            pages_per_rev: Vec::new(),
            xray_was: false,
            xray_t0: 0.0,
            suspects: String::new(),
            suspects_seen: String::new(),
            suspect_fits: Vec::new(),
            reels: HashMap::new(),
            galaxy: None,
            printer: super::printer::Printer::new(),
        };
        if files.len() > 1 || files.first().is_some_and(|f| f.is_dir()) {
            app.constellation(ctx, &files);
        } else if let Some(f) = files.into_iter().next() {
            match std::fs::read(&f) {
                Ok(d) => app.open(ctx, f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), d),
                Err(e) => app.screen = Screen::Failed(format!("couldn't read {}: {e}", f.display())),
            }
        }
        app
    }

    fn open(&mut self, ctx: &egui::Context, name: String, data: Vec<u8>) {
        let now = ctx.input(|i| i.time);
        self.source = Some((name.clone(), data.clone()));
        self.worker = Some(model::spawn(name.clone(), data, self.password.clone(), ctx.clone()));
        self.screen = Screen::Loading { name, stage: "opening".into(), frac: 0.0, shown: 0.0, t0: now };
        self.loaded = None;
        self.pages.clear();
        self.pending.clear();
        self.arrived.clear();
        self.textures.clear();
        self.printer.clear();
        self.rev = 0;
        self.page = 0;
        self.cam = None;
        self.cam_to = None;
        self.focus = None;
        self.want = None;
        self.selected = None;
        self.xray = false;
        self.tab = Tab::Findings;
        self.suspects_seen.clear();
        self.suspect_fits.clear();
        self.reels.clear();
    }

    /// Read many documents and show how they are related.
    fn constellation(&mut self, ctx: &egui::Context, args: &[PathBuf]) {
        let files = crate::constellation::gather(args);
        if files.is_empty() {
            self.screen = Screen::Failed("no PDFs found there".into());
            return;
        }
        let now = ctx.input(|i| i.time);
        self.galaxy = Some(super::galaxy::Galaxy::spawn(files, ctx.clone(), now));
        self.screen = Screen::Galaxy;
    }

    /// Re-run the typed suspects against every measured redaction when the list changes.
    fn refresh_suspects(&mut self, rep: &crate::analysis::Report, now: f64) {
        if self.suspects == self.suspects_seen && self.suspect_fits.len() == rep.oracle.slots.len() {
            return;
        }
        self.suspects_seen = self.suspects.clone();
        let pool: Vec<(String, String)> = self.suspects.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).map(|l| (l.to_string(), "your list".to_string())).collect();
        self.suspect_fits = rep.oracle.slots.iter().map(|s| crate::oracle::fit(s, &pool, 12).0).collect();
        for (i, f) in self.suspect_fits.iter().enumerate() {
            if !f.is_empty() {
                self.reels.insert(i, (now, 0));
            }
        }
    }

    /// What a measured redaction's reel can land on, best first, and whether it means anything:
    /// your own names and recovered text always; the general search only when few names fit.
    fn choices(&self, i: usize, s: &crate::oracle::Slot) -> Vec<crate::oracle::Fit> {
        reel_choices(self.suspect_fits.get(i).map(|v| v.as_slice()).unwrap_or(&[]), s)
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some(w) = &self.worker else { return };
        let msgs: Vec<Msg> = w.rx.try_iter().collect();
        for m in msgs {
            match m {
                Msg::Progress(stage, f) => {
                    if let Screen::Loading { stage: s, frac, .. } = &mut self.screen {
                        *s = stage;
                        *frac = f;
                    }
                }
                Msg::Failed(e) => self.screen = Screen::Failed(e),
                Msg::Ready(l) => {
                    let last = l.pages_per_rev.len().saturating_sub(1);
                    self.rev = last;
                    self.pages_per_rev = l.pages_per_rev.clone();
                    self.loaded = Some(l);
                    self.screen = Screen::Ready;
                    self.ready_t0 = now;
                    self.tab_t0 = now;
                    self.rev_changed = now;
                }
                Msg::Page(v) => {
                    let key = (v.rev, v.index);
                    self.pending.remove(&key);
                    self.arrived.insert(key, now);
                    self.pages.insert(key, v);
                }
                Msg::Saved(r) => {
                    self.toast = Some(match r {
                        Ok(p) => (format!("saved to {}", p.display()), now, true),
                        Err(e) => (format!("couldn't save: {e}"), now, false),
                    });
                }
            }
        }
    }

    fn request(&mut self, rev: usize, page: usize) {
        let key = (rev, page);
        if self.pages.contains_key(&key) || self.pending.contains(&key) {
            return;
        }
        if let Some(w) = &self.worker {
            let _ = w.tx.send(Req::Page(rev, page));
            self.pending.insert(key);
        }
    }

    fn pages_in(&self, rev: usize) -> usize {
        self.pages_per_rev.get(rev).copied().unwrap_or(0)
    }

    fn go(&mut self, now: f64, rev: usize, page: usize, target: Option<Target>) {
        if rev != self.rev {
            self.rev_changed = now;
        }
        let page_changed = page != self.page || rev != self.rev;
        self.rev = rev;
        self.page = page.min(self.pages_in(rev).saturating_sub(1));
        if page_changed && target.is_none() {
            self.cam_to = None;
            self.cam = None; // refit on arrival
        }
        self.focus = None;
        self.want = target.map(|t| (rev, self.page, t));
    }

    fn fly_to(&mut self, now: f64, to: Cam) {
        self.cam_from = self.cam;
        self.cam_to = Some(to);
        self.cam_t0 = now;
    }
}

// ── The frame ───────────────────────────────────────────────────────────────────────────────

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.started == 0.0 {
            self.started = ctx.input(|i| i.time).max(0.0001);
        }
        self.poll(&ctx);
        // Files dropped on the window.
        let dropped: Vec<egui::DroppedFileHandle> = ctx.input(|i| i.raw.dropped_files.clone());
        let paths: Vec<PathBuf> = dropped.iter().map(|f| f.path().to_path_buf()).collect();
        if dropped.len() > 1 || paths.first().is_some_and(|p| p.is_dir()) {
            self.constellation(&ctx, &paths);
        } else if let Some(f) = dropped.into_iter().next() {
            let name = f.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "dropped.pdf".into());
            match f.bytes() {
                Ok(d) => self.open(&ctx, name, d),
                Err(e) => self.screen = Screen::Failed(format!("couldn't read {name}: {e}")),
            }
        }
        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0, BG);
        match &self.screen {
            Screen::Home => self.home(ui),
            Screen::Loading { .. } => self.loading(ui),
            Screen::Failed(e) => {
                let e = e.clone();
                self.failed(ui, &e)
            }
            Screen::Ready => self.ready(ui),
            Screen::Galaxy => {
                let action = self.galaxy.as_mut().and_then(|g| g.ui(ui));
                match action {
                    Some(super::galaxy::Action::Home) => {
                        self.screen = Screen::Home;
                        self.started = ctx.input(|i| i.time);
                    }
                    Some(super::galaxy::Action::Open(path)) => match std::fs::read(&path) {
                        Ok(d) => self.open(&ctx, path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), d),
                        Err(e) => self.toast = Some((format!("couldn't read {}: {e}", path.display()), ctx.input(|i| i.time), false)),
                    },
                    None => {}
                }
            }
        }
        self.draw_toast(ui);
    }
}

impl App {
    // ── Home ────────────────────────────────────────────────────────────────────────────────

    fn home(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let t = (now - self.started) as f32;
        let r = ui.max_rect();
        let p = ui.painter().clone();
        manuscript_backdrop(&p, r, t, 0.55);
        // Title, letter by letter, rising out of the page.
        let title = "palimpsest";
        let size = (r.width() / 9.0).clamp(42.0, 96.0);
        let font = FontId::proportional(size);
        let widths: Vec<f32> = title.chars().map(|c| ctx.fonts_mut(|f| f.glyph_width(&font, c))).collect();
        let total: f32 = widths.iter().sum::<f32>() + size * 0.08 * (title.len() as f32 - 1.0);
        let mut x = r.center().x - total / 2.0;
        let y = r.top() + r.height() * 0.30;
        for (i, c) in title.chars().enumerate() {
            let k = ease_out((t - 0.15 - i as f32 * 0.07) / 0.6);
            let col = mix(fade(AMBER, k), fade(INK, k), ease_out((t - 1.2 - i as f32 * 0.05) / 0.8));
            p.text(pos2(x, y + (1.0 - k) * 28.0), Align2::LEFT_CENTER, c, font.clone(), col);
            x += widths[i] + size * 0.08;
        }
        let k = ease_out((t - 1.0) / 0.8);
        p.text(pos2(r.center().x, y + size * 0.72), Align2::CENTER_CENTER, "PDF archaeology  ·  what was removed is still there", FontId::proportional(17.0), fade(DIM, k));
        // Drop zone with marching ants.
        let zone = Rect::from_center_size(pos2(r.center().x, r.top() + r.height() * 0.62), vec2((r.width() * 0.5).clamp(320.0, 560.0), 170.0));
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let resp = ui.interact(zone, ui.scope_id().with("zone"), Sense::click());
        let glow = ctx.animate_bool_with_time(ui.scope_id().with("zglow"), hovering || resp.hovered(), 0.25);
        let zk = ease_out((t - 1.3) / 0.7);
        p.rect_filled(zone, 18, fade(mix(PANEL, CARD_HI, glow), zk * 0.9));
        dashed_rect(&p, zone.shrink(1.0), 18.0, t * 22.0, Stroke::new(1.5 + glow, fade(mix(FAINT, AMBER, glow), zk)));
        let icon_y = zone.center().y - 28.0 + (t * 2.2).sin() * 3.0;
        page_icon(&p, pos2(zone.center().x, icon_y), 22.0, fade(mix(DIM, AMBER, glow), zk), t);
        p.text(pos2(zone.center().x, zone.center().y + 24.0), Align2::CENTER_CENTER, if hovering { "let go to dig in" } else { "drop a PDF here" }, FontId::proportional(20.0), fade(INK, zk));
        p.text(pos2(zone.center().x, zone.center().y + 50.0), Align2::CENTER_CENTER, "or click to choose one", FontId::proportional(14.0), fade(DIM, zk));
        if resp.clicked() {
            self.pick_file(&ctx);
        }
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Demo and password.
        let below = zone.bottom() + 34.0;
        let demo = Rect::from_center_size(pos2(zone.center().x, below), vec2(240.0, 34.0));
        let dr = ui.interact(demo, ui.scope_id().with("demo"), Sense::click());
        let dh = ctx.animate_bool_with_time(ui.scope_id().with("demoh"), dr.hovered(), 0.15);
        p.rect_filled(demo, 17, fade(mix(CARD, CARD_HI, dh), zk));
        p.text(demo.center(), Align2::CENTER_CENTER, "try it on a sample document  ›", FontId::proportional(14.0), fade(mix(DIM, AMBER, dh), zk));
        if dr.clicked() {
            self.open(&ctx, "sample: internal review.pdf".into(), include_bytes!("../../tests/fixtures/incremental.pdf").to_vec());
        }
        let many = Rect::from_center_size(pos2(zone.center().x, below + 42.0), vec2(300.0, 34.0));
        let mr = ui.interact(many, ui.scope_id().with("many"), Sense::click());
        let mh = ctx.animate_bool_with_time(ui.scope_id().with("manyh"), mr.hovered(), 0.15);
        p.rect_filled(many, 17, fade(mix(CARD, CARD_HI, mh), zk));
        p.text(many.center(), Align2::CENTER_CENTER, "✦  a folder of PDFs: see how they're related", FontId::proportional(14.0), fade(mix(DIM, VIOLET, mh), zk));
        if mr.clicked()
            && let Some(dir) = rfd::FileDialog::new().set_title("A folder of PDFs").pick_folder() {
                self.constellation(&ctx, &[dir]);
            }
        let pw = Rect::from_center_size(pos2(zone.center().x, below + 88.0), vec2(240.0, 26.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(pw), |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.password).hint_text("password (only if the file needs one)").password(true).desired_width(240.0));
        });
        p.text(pos2(r.center().x, r.bottom() - 18.0), Align2::CENTER_CENTER, format!("v{}  ·  nothing leaves this computer", env!("CARGO_PKG_VERSION")), FontId::proportional(12.0), fade(FAINT, zk));
        ctx.request_repaint();
    }

    fn pick_file(&mut self, ctx: &egui::Context) {
        if let Some(path) = rfd::FileDialog::new().add_filter("PDF", &["pdf", "PDF", "gz"]).add_filter("Any file", &["*"]).pick_file() {
            match std::fs::read(&path) {
                Ok(d) => self.open(ctx, path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), d),
                Err(e) => self.screen = Screen::Failed(format!("couldn't read {}: {e}", path.display())),
            }
        }
    }

    // ── Loading ─────────────────────────────────────────────────────────────────────────────

    fn loading(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        let Screen::Loading { name, stage, frac, shown, t0 } = &mut self.screen else { return };
        *shown += (*frac - *shown) * (1.0 - (-dt * 6.0).exp());
        let t = (now - *t0) as f32;
        let r = ui.max_rect();
        let p = ui.painter().clone();
        manuscript_backdrop(&p, r, (now - self.started) as f32, 0.25);
        // A page being read: lines appear, a scan beam sweeps it.
        let ph = (r.height() * 0.5).clamp(220.0, 420.0);
        let page = Rect::from_center_size(pos2(r.center().x, r.center().y - 30.0), vec2(ph * 0.773, ph));
        p.rect_filled(page.translate(vec2(6.0, 8.0)), 6, Color32::from_black_alpha(90));
        p.rect_filled(page, 6, PAPER);
        let lines = 22;
        for i in 0..lines {
            let y = page.top() + 30.0 + i as f32 * (page.height() - 60.0) / lines as f32;
            let seed = ((i * 7919) % 13) as f32 / 13.0;
            let len = (0.45 + 0.5 * seed) * (page.width() - 60.0);
            let appear = ease_out(t * 1.6 - i as f32 * 0.07);
            let x0 = page.left() + 30.0;
            p.line_segment([pos2(x0, y), pos2(x0 + len * appear, y)], Stroke::new(3.0, Color32::from_gray(200)));
            // Some lines are "redacted": a bar that the beam turns amber.
            if i % 5 == 2 {
                let bx = x0 + len * 0.3;
                let bw = len * 0.45 * appear;
                let beam_y = page.top() + ((t * 0.45).fract()) * page.height();
                let lit = ((y - beam_y).abs() < 26.0) as i32 as f32;
                p.rect_filled(Rect::from_min_size(pos2(bx, y - 5.0), vec2(bw, 10.0)), 2, mix(Color32::from_gray(25), AMBER, lit * 0.85));
            }
        }
        let beam_y = page.top() + ((t * 0.45).fract()) * page.height();
        for k in 0..14 {
            let a = (1.0 - k as f32 / 14.0) * 0.22;
            p.rect_filled(Rect::from_min_max(pos2(page.left(), beam_y - k as f32 * 3.0), pos2(page.right(), beam_y - k as f32 * 3.0 + 3.0)), 0, fade(CYAN, a));
        }
        p.line_segment([pos2(page.left() - 8.0, beam_y), pos2(page.right() + 8.0, beam_y)], Stroke::new(2.0, CYAN));
        // Progress.
        let bar = Rect::from_center_size(pos2(r.center().x, page.bottom() + 46.0), vec2(page.width() * 1.4, 6.0));
        p.rect_filled(bar, 3, CARD);
        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * shown.clamp(0.0, 1.0), bar.height())), 3, AMBER);
        p.text(pos2(r.center().x, bar.bottom() + 22.0), Align2::CENTER_CENTER, format!("{}  ·  {}", name, stage), FontId::proportional(15.0), DIM);
        ctx.request_repaint();
    }

    fn failed(&mut self, ui: &mut egui::Ui, e: &str) {
        let r = ui.max_rect();
        let p = ui.painter().clone();
        p.text(pos2(r.center().x, r.center().y - 30.0), Align2::CENTER_CENTER, "couldn't read that", FontId::proportional(28.0), RED);
        p.text(pos2(r.center().x, r.center().y + 10.0), Align2::CENTER_CENTER, e, FontId::proportional(15.0), DIM);
        let b = Rect::from_center_size(pos2(r.center().x, r.center().y + 60.0), vec2(160.0, 34.0));
        if ui.put(b, egui::Button::new("back")).clicked() {
            self.screen = Screen::Home;
        }
    }

    // ── Ready ───────────────────────────────────────────────────────────────────────────────

    fn ready(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let Some(loaded) = self.loaded.take() else { return };
        if loaded.locked {
            self.locked(ui, &loaded);
            self.loaded = Some(loaded);
            return;
        }
        self.keys(&ctx, now);
        let panel_k = ease_out(((now - self.ready_t0) / 0.6) as f32);
        egui::Panel::top("top").frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::symmetric(14, 8))).show(ui, |ui| self.top_bar(ui, &loaded, now));
        egui::Panel::left("side")
            .resizable(true)
            .default_size(380.0)
            .frame(egui::Frame::new().fill(PANEL).inner_margin(egui::Margin::same(0)))
            .show(ui, |ui| {
                ui.set_opacity(panel_k);
                self.side(ui, &loaded, now)
            });
        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas(ui, &loaded, now));
        self.loaded = Some(loaded);
        // Keep animating while anything moves.
        if now - self.ready_t0 < 3.0 || self.reels.values().any(|(t, _)| now - t < 4.0) || self.cam_to.is_some() || self.focus.is_some() || self.xray || now - self.rev_changed < 1.0 || !self.pending.is_empty() || self.arrived.values().any(|t| now - t < 1.2) || now - self.tab_t0 < 1.5 {
            ctx.request_repaint();
        }
    }

    fn keys(&mut self, ctx: &egui::Context, now: f64) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let (x, left, right, up, down, f) = ctx.input(|i| (i.key_pressed(egui::Key::X), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::OpenBracket), i.key_pressed(egui::Key::CloseBracket), i.key_pressed(egui::Key::F)));
        if x {
            self.xray = !self.xray;
        }
        if left && self.page > 0 {
            self.go(now, self.rev, self.page - 1, None);
        }
        if right && self.page + 1 < self.pages_in(self.rev) {
            self.go(now, self.rev, self.page + 1, None);
        }
        if up && self.rev > 0 {
            self.go(now, self.rev - 1, self.page, None);
        }
        let nrev = self.pages_per_rev.len().max(1);
        if down && self.rev + 1 < nrev {
            self.go(now, self.rev + 1, self.page, None);
        }
        if f {
            self.cam = None;
            self.cam_to = None;
        }
    }

    fn locked(&mut self, ui: &mut egui::Ui, l: &Loaded) {
        let ctx = ui.ctx().clone();
        let r = ui.max_rect();
        let p = ui.painter().clone();
        manuscript_backdrop(&p, r, (ctx.input(|i| i.time) - self.started) as f32, 0.3);
        p.text(pos2(r.center().x, r.center().y - 70.0), Align2::CENTER_CENTER, "locked with a password", FontId::proportional(28.0), AMBER);
        p.text(pos2(r.center().x, r.center().y - 30.0), Align2::CENTER_CENTER, format!("{}  ·  {} versions inside, their contents encrypted", l.name, l.pages_per_rev.len()), FontId::proportional(15.0), DIM);
        let row = Rect::from_center_size(pos2(r.center().x, r.center().y + 20.0), vec2(340.0, 30.0));
        let mut go = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
            ui.horizontal(|ui| {
                let te = ui.add(egui::TextEdit::singleline(&mut self.password).hint_text("password").password(true).desired_width(220.0));
                if te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                if ui.button("unlock").clicked() {
                    go = true;
                }
                if ui.button("back").clicked() {
                    self.screen = Screen::Home;
                }
            });
        });
        if go
            && let Some((name, data)) = self.source.clone() {
                self.open(&ctx, name, data);
            }
        ctx.request_repaint();
    }

    fn top_bar(&mut self, ui: &mut egui::Ui, l: &Loaded, now: f64) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("palimpsest").size(19.0).color(AMBER).strong());
            ui.add_space(10.0);
            ui.label(egui::RichText::new(&l.name).size(15.0).color(INK));
            ui.label(egui::RichText::new(format!("{}  ·  PDF {}  ·  {} objects", human(l.bytes), l.version, l.objects)).size(13.0).color(DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Export everything…").on_hover_text("Earlier versions as PDFs, recovered text, leftovers, attachments and a JSON report").clicked()
                    && let Some(dir) = rfd::FileDialog::new().set_title("Choose a folder for the dig").pick_folder() {
                        let stem = l.name.trim_end_matches(".pdf").trim_end_matches(".PDF");
                        let out = dir.join(format!("{}-palimpsest", crate::analysis::safe_name(stem)));
                        if let Some(w) = &self.worker {
                            let _ = w.tx.send(Req::Extract(out));
                            self.toast = Some(("digging everything out…".into(), now, true));
                        }
                    }
                if ui.button("Open…").clicked() {
                    let ctx = ui.ctx().clone();
                    self.pick_file(&ctx);
                }
                if ui.button("‹ Home").clicked() {
                    self.screen = Screen::Home;
                    self.started = now;
                }
                if self.galaxy.is_some() && ui.button(egui::RichText::new("‹ Constellation").color(VIOLET)).clicked() {
                    self.screen = Screen::Galaxy;
                }
            });
        });
    }

    // ── Side panel ──────────────────────────────────────────────────────────────────────────

    fn side(&mut self, ui: &mut egui::Ui, l: &Loaded, now: f64) {
        let rep = l.report.as_ref().unwrap();
        let since = (now - self.ready_t0) as f32;
        // Verdict with counters that roll up.
        let n_rec = rep.recovered.len();
        let n_hid = rep.hidden.iter().filter(|h| h.kind != Kind::CoveredLabel).count();
        let n_lab = rep.hidden.len() - n_hid;
        let nver = rep.revisions.len();
        let roll = |n: usize, delay: f32| -> usize { (n as f32 * ease_out((since - delay) / 1.1)).round() as usize };
        egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
            let n_slots = rep.oracle.slots.len();
            let n_ghost: usize = rep.oracle.ghosts.iter().map(|g| g.letters.len()).sum();
            let (headline, col) = if n_rec > 0 {
                (format!("{} recovered", roll(n_rec, 0.2)), AMBER)
            } else if n_hid > 0 {
                (format!("{} hidden", roll(n_hid, 0.2)), CYAN)
            } else if n_slots > 0 || n_ghost > 0 {
                (if n_slots > 0 { format!("{} measured", roll(n_slots, 0.2)) } else { format!("{} ghost letters", roll(n_ghost, 0.2)) }, VIOLET)
            } else if !rep.dots.scans.is_empty() {
                ("the printer signed it".to_string(), super::printer::YELLOW)
            } else if n_lab > 0 {
                ("only old labels under boxes".to_string(), VIOLET)
            } else {
                ("nothing hidden found".to_string(), GREEN)
            };
            ui.label(egui::RichText::new(headline).size(30.0).color(col).strong());
            let sub = if n_rec > 0 {
                "passages someone tried to remove".to_string()
            } else if n_hid == 0 && (n_slots > 0 || n_ghost > 0) {
                "redacted properly, but the holes still have a size and the fonts remember letters".to_string()
            } else if n_hid == 0 && !rep.dots.scans.is_empty() {
                "a colour laser printer's yellow tracking dots survive in the scan".to_string()
            } else if n_lab > 0 && n_hid == 0 {
                "the redactions were relabelled; the content was removed properly".to_string()
            } else if n_hid > 0 {
                "text in the document that no reader sees".to_string()
            } else {
                "no covered, removed or leftover text".to_string()
            };
            ui.label(egui::RichText::new(sub).size(13.0).color(DIM));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                stat(ui, roll(nver, 0.4), "versions", if nver > 1 { AMBER } else { DIM });
                stat(ui, roll(n_hid, 0.5), "hidden", if n_hid > 0 { CYAN } else { DIM });
                stat(ui, roll(rep.leftovers.len(), 0.6), "leftovers", if rep.leftovers.is_empty() { DIM } else { VIOLET });
                if n_slots > 0 || n_ghost > 0 {
                    stat(ui, roll(n_slots, 0.65), "measured", VIOLET);
                    stat(ui, roll(n_ghost, 0.7), "ghost letters", VIOLET);
                } else if !rep.dots.scans.is_empty() {
                    stat(ui, roll(rep.dots.scans.iter().map(|s| s.dots).sum(), 0.7), "tracking dots", super::printer::YELLOW);
                } else {
                    stat(ui, roll(rep.traces.timeline.len(), 0.7), "dated events", DIM);
                }
            });
            for n in l.notes.iter().take(3) {
                ui.label(egui::RichText::new(format!("• {n}")).size(12.0).color(DIM));
            }
        });
        // Tabs with a sliding underline.
        let mut tabs = vec![(Tab::Findings, "Findings"), (Tab::Oracle, "Oracle")];
        if !rep.dots.scans.is_empty() {
            tabs.push((Tab::Printer, "Printer"));
        }
        tabs.extend([(Tab::Versions, "Versions"), (Tab::Leftovers, "Leftovers"), (Tab::Traces, "Traces"), (Tab::Timeline, "Timeline")]);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        // Each tab as wide as its name needs, sharing out the row.
        let weights: Vec<f32> = tabs.iter().map(|(_, l)| l.len() as f32 + 3.0).collect();
        let unit = row.width() / weights.iter().sum::<f32>();
        let mut sel_x = 0.0;
        let mut sel_w = 0.0;
        let mut x = row.left();
        for (i, (t, label)) in tabs.iter().enumerate() {
            let w = weights[i] * unit;
            let rr = Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
            x += w;
            let resp = ui.interact(rr, ui.scope_id().with(("tab", i)), Sense::click());
            let on = self.tab == *t;
            let h = ui.ctx().animate_bool_with_time(ui.scope_id().with(("tabh", i)), resp.hovered() || on, 0.15);
            ui.painter().text(rr.center(), Align2::CENTER_CENTER, *label, FontId::proportional(13.0), mix(DIM, if *t == Tab::Oracle && !(rep.oracle.slots.is_empty() && rep.oracle.ghosts.is_empty()) { VIOLET } else if *t == Tab::Printer { super::printer::YELLOW } else { INK }, h));
            if resp.clicked() && !on {
                self.tab = *t;
                self.tab_t0 = now;
            }
            if on {
                sel_x = rr.left();
                sel_w = rr.width();
            }
        }
        let ux = ui.ctx().animate_value_with_time(ui.scope_id().with("tabline"), sel_x, 0.25);
        let uw = ui.ctx().animate_value_with_time(ui.scope_id().with("tabw"), sel_w, 0.25);
        ui.painter().rect_filled(Rect::from_min_size(pos2(ux + 6.0, row.bottom() - 3.0), vec2((uw - 12.0).max(4.0), 3.0)), 2, match self.tab {
            Tab::Oracle => VIOLET,
            Tab::Printer => super::printer::YELLOW,
            _ => AMBER,
        });
        ui.painter().line_segment([pos2(row.left(), row.bottom()), pos2(row.right(), row.bottom())], Stroke::new(1.0, CARD));
        let tab_since = (now - self.tab_t0) as f32;
        let mut go_page = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| match self.tab {
                Tab::Findings => self.findings(ui, rep, tab_since, now),
                Tab::Versions => self.versions(ui, l, rep, tab_since, now),
                Tab::Leftovers => leftovers(ui, rep, tab_since),
                Tab::Traces => traces(ui, rep, tab_since),
                Tab::Timeline => timeline(ui, rep, tab_since),
                Tab::Oracle => self.oracle_tab(ui, rep, tab_since, now),
                Tab::Printer => {
                    if let Some(page) = super::printer::tab(&mut self.printer, ui, &rep.dots.scans, tab_since, now) {
                        let last = rep.revisions.len().saturating_sub(1);
                        go_page = Some((last, page - 1));
                    }
                }
            });
        });
        if let Some((r, page)) = go_page {
            self.go(now, r, page, None);
        }
    }

    fn findings(&mut self, ui: &mut egui::Ui, rep: &crate::analysis::Report, since: f32, now: f64) {
        let mut idx = 0usize;
        if rep.recovered.is_empty() && rep.hidden.is_empty() {
            if !rep.dots.scans.is_empty() && rep.oracle.slots.is_empty() && rep.oracle.ghosts.is_empty() {
                empty_note(ui, "No text was covered, removed, hidden or left behind. But the page was printed on a colour laser printer, and the scan kept the faint yellow dots it adds: a code for the machine and the moment.");
                ui.add_space(8.0);
                if ui.button(egui::RichText::new("Read them in the Printer tab  ›").color(super::printer::YELLOW)).clicked() {
                    self.tab = Tab::Printer;
                    self.tab_t0 = now;
                }
            } else if rep.oracle.slots.is_empty() && rep.oracle.ghosts.is_empty() {
                empty_note(ui, "Nothing covered, removed, hidden or left behind was found in this file.");
            } else {
                empty_note(ui, "Nothing was left under the redactions: they were applied properly. But each hole keeps the width of what was in it, and the fonts still carry its letters.");
                ui.add_space(8.0);
                if ui.button(egui::RichText::new("Measure them in the Oracle tab  ›").color(VIOLET)).clicked() {
                    self.tab = Tab::Oracle;
                    self.tab_t0 = now;
                }
            }
        }
        let mut clicked: Option<(usize, usize, Option<Target>, usize)> = None;
        if !rep.recovered.is_empty() {
            section_title(ui, "RECOVERED", AMBER);
        }
        for (i, r) in rep.recovered.iter().enumerate() {
            let k = ease_out((since - idx as f32 * 0.045) / 0.45);
            idx += 1;
            let sel = self.selected == Some(i);
            let where_ = if r.page > 0 { format!("page {}  ·  {}", r.page, r.how) } else { r.how.clone() };
            if card(ui, k, sel, AMBER, &where_, &r.context, &r.detail).clicked() {
                let target = match (r.rect, r.page) {
                    (Some(rc), _) => Some(Target::Rect(rc)),
                    (None, p) if p > 0 => Some(Target::Words(r.text.clone())),
                    _ => None,
                };
                if r.page > 0 {
                    clicked = Some((r.rev, r.page - 1, target, i));
                } else {
                    self.tab = Tab::Leftovers;
                    self.tab_t0 = now;
                }
            }
        }
        if !rep.hidden.is_empty() {
            ui.add_space(6.0);
            section_title(ui, "HIDDEN IN PLAIN SIGHT", CYAN);
        }
        let last = rep.revisions.len().saturating_sub(1);
        for (j, h) in rep.hidden.iter().enumerate() {
            let k = ease_out((since - idx as f32 * 0.045) / 0.45);
            idx += 1;
            let i = rep.recovered.len() + j;
            let col = if h.kind == Kind::CoveredLabel { VIOLET } else { CYAN };
            if card(ui, k, self.selected == Some(i), col, &format!("page {}  ·  {}", h.page, h.kind.label()), &h.context, &h.detail).clicked() {
                clicked = Some((last, h.page - 1, Some(Target::Rect([h.rect.x0, h.rect.y0, h.rect.x1, h.rect.y1])), i));
            }
        }
        if let Some((rev, page, target, i)) = clicked {
            self.selected = Some(i);
            if target.is_some() {
                self.xray = true;
            }
            self.go(now, rev, page, target);
        }
        if since < 3.0 {
            ui.ctx().request_repaint();
        }
    }

    fn oracle_tab(&mut self, ui: &mut egui::Ui, rep: &crate::analysis::Report, since: f32, now: f64) {
        let o = &rep.oracle;
        if o.slots.is_empty() && o.ghosts.is_empty() {
            empty_note(ui, "No properly applied redaction sits on a line of text here, and no embedded font carries letters that nothing draws.");
            return;
        }
        ui.label(egui::RichText::new("A redaction applied properly removes the text but not its width: the words either side keep their places, and every letter of a font has its own width. And a font embedded as a subset keeps the letters the document used when it was written.").size(12.5).color(DIM));
        ui.add_space(8.0);
        section_title(ui, "SUSPECTS", VIOLET);
        ui.add(egui::TextEdit::multiline(&mut self.suspects).hint_text("names you suspect, one per line").desired_rows(3).desired_width(f32::INFINITY));
        self.refresh_suspects(rep, now);
        let tried = self.suspects.lines().filter(|l| !l.trim().is_empty()).count();
        if tried > 0 {
            let hits: usize = self.suspect_fits.iter().map(|f| f.len()).sum();
            ui.label(egui::RichText::new(format!("{tried} tried  ·  {hits} fit a hole")).size(11.5).color(if hits > 0 { VIOLET } else { DIM }));
        }
        let mut idx = 0usize;
        if !o.ghosts.is_empty() {
            ui.add_space(10.0);
            section_title(ui, "GHOST LETTERS", VIOLET);
            for g in &o.ghosts {
                let k = ease_out((since - idx as f32 * 0.06) / 0.5);
                idx += 1;
                ghost_card(ui, g, k, now);
            }
        }
        if !o.slots.is_empty() {
            ui.add_space(10.0);
            section_title(ui, "MEASURED REDACTIONS", VIOLET);
        }
        let last = rep.revisions.len().saturating_sub(1);
        let mut go = None;
        for (i, s) in o.slots.iter().enumerate() {
            let k = ease_out((since - idx as f32 * 0.045) / 0.45);
            idx += 1;
            let choices = self.choices(i, s);
            let how = if s.by_gap { "exact" } else { "from the box" };
            let title = format!("page {}  ·  {:.2} pt ({how})  ·  about {}–{} letters", s.page, s.width, s.letters.0, s.letters.1);
            let blocks = "_".repeat(((s.letters.0 + s.letters.1) / 2).clamp(2, 18));
            let context = format!("{} ⟦{blocks}⟧ {}", s.before, s.after);
            let detail = if !choices.is_empty() {
                let f = &choices[0];
                format!("fits: {}  ({:+.2} pt, {})", f.text, f.width - s.width, f.source)
            } else if s.matched > 0 {
                format!("{} of {} names fit: the width alone can't choose", s.matched, s.tried)
            } else if s.by_gap {
                format!("{} font  ·  type suspects above to test them", s.font)
            } else {
                "a box is only roughly the text's size: type suspects above".to_string()
            };
            if card(ui, k, false, VIOLET, &title, &context, &detail).clicked() {
                go = Some((i, s.page - 1, s.rect));
            }
        }
        if let Some((i, page, rc)) = go {
            self.xray = true;
            self.go(now, last, page, Some(Target::Rect(rc)));
            self.reels.insert(i, (now + 0.6, self.reels.get(&i).map(|r| r.1).unwrap_or(0)));
        }
        if since < 3.0 {
            ui.ctx().request_repaint();
        }
    }

    fn versions(&mut self, ui: &mut egui::Ui, l: &Loaded, rep: &crate::analysis::Report, since: f32, now: f64) {
        if rep.revisions.len() == 1 {
            empty_note(ui, "This file was saved once: there are no earlier versions inside it.");
        }
        let mut go_to = None;
        for (i, r) in rep.revisions.iter().enumerate() {
            let k = ease_out((since - i as f32 * 0.08) / 0.5);
            let on = self.rev == i;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::click());
            let rect = rect.translate(vec2((1.0 - k) * 40.0, 0.0));
            let h = ui.ctx().animate_bool_with_time(ui.scope_id().with(("verh", i)), resp.hovered() || on, 0.15);
            let p = ui.painter();
            // Spine and dot.
            let cx = rect.left() + 14.0;
            if i + 1 < rep.revisions.len() {
                p.line_segment([pos2(cx, rect.center().y), pos2(cx, rect.bottom() + 8.0)], Stroke::new(2.0, fade(FAINT, k)));
            }
            if i > 0 {
                p.line_segment([pos2(cx, rect.top() - 4.0), pos2(cx, rect.center().y)], Stroke::new(2.0, fade(FAINT, k)));
            }
            let dot = if on { AMBER } else if !r.removed.is_empty() { RED } else { DIM };
            p.circle_filled(pos2(cx, rect.center().y), 6.0 + 2.0 * h, fade(dot, k));
            let body = Rect::from_min_max(pos2(rect.left() + 30.0, rect.top() + 2.0), pos2(rect.right(), rect.bottom() - 4.0));
            p.rect_filled(body, 8, fade(mix(CARD, CARD_HI, h), k));
            if on {
                p.rect_stroke(body, 8, Stroke::new(1.5, fade(AMBER, k)), StrokeKind::Inside);
            }
            let when = crate::analysis::when_of(&r.info);
            p.text(body.left_top() + vec2(12.0, 10.0), Align2::LEFT_TOP, format!("Version {}", r.n), FontId::proportional(15.0), fade(INK, k));
            p.text(body.right_top() + vec2(-12.0, 11.0), Align2::RIGHT_TOP, when, FontId::proportional(12.0), fade(DIM, k));
            let mut what = Vec::new();
            if r.n == 1 {
                what.push(format!("the original  ·  {} pages", r.pages));
            } else {
                if !r.removed.is_empty() {
                    what.push(format!("{} removed", r.removed.len()));
                }
                if !r.added.is_empty() {
                    what.push(format!("{} added", r.added.len()));
                }
                if !r.pages_removed.is_empty() {
                    what.push(format!("deleted page {}", r.pages_removed.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")));
                }
                for (key, a, b) in &r.info_changes {
                    if key != "ModDate" {
                        what.push(format!("{key}: {} › {}", if a.is_empty() { "—" } else { a }, if b.is_empty() { "—" } else { b }));
                    }
                }
                if what.is_empty() {
                    what.push(format!("{} objects changed, no text change", r.objects_changed + r.objects_new));
                }
            }
            if let Some(s) = &r.signed {
                what.push(format!("signed by {}", if s.name.is_empty() { "someone" } else { &s.name }));
            }
            let chars = ((body.width() - 24.0) / 6.6) as usize;
            p.text(body.left_top() + vec2(12.0, 34.0), Align2::LEFT_TOP, clip(&what.join("  ·  "), chars.max(10)), FontId::proportional(12.5), fade(if r.removed.is_empty() { DIM } else { RED }, k));
            if resp.clicked() {
                go_to = Some(i);
            }
            resp.context_menu(|ui| {
                if ui.button("Save this version as a PDF…").clicked() {
                    let stem = l.name.trim_end_matches(".pdf");
                    if let Some(path) = rfd::FileDialog::new().set_file_name(format!("{}-version-{}.pdf", crate::analysis::safe_name(stem), r.n)).save_file()
                        && let Some(w) = &self.worker {
                            let _ = w.tx.send(Req::SaveRevision(i, path));
                        }
                    ui.close();
                }
            });
            ui.add_space(4.0);
        }
        if rep.revisions.len() > 1 {
            ui.label(egui::RichText::new("Click a version to see its pages. Right-click to save it as its own PDF. Removed words show in red, added ones in green.").size(12.0).color(DIM));
        }
        if let Some(i) = go_to {
            self.go(now, i, self.page, None);
        }
    }

    // ── Canvas ──────────────────────────────────────────────────────────────────────────────

    fn canvas(&mut self, ui: &mut egui::Ui, l: &Loaded, now: f64) {
        let rect = ui.max_rect();
        let resp = ui.interact(rect, ui.scope_id().with("canvas"), Sense::click_and_drag());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0, BG);
        // Subtle grid.
        let step = 24.0;
        let mut gy = rect.top() + step / 2.0;
        while gy < rect.bottom() {
            let mut gx = rect.left() + step / 2.0;
            while gx < rect.right() {
                p.circle_filled(pos2(gx, gy), 0.9, Color32::from_rgb(30, 33, 40));
                gx += step;
            }
            gy += step;
        }
        let npages = self.pages_in(self.rev);
        if npages == 0 {
            p.text(rect.center(), Align2::CENTER_CENTER, "this version has no pages", FontId::proportional(16.0), DIM);
            return;
        }
        self.page = self.page.min(npages - 1);
        self.request(self.rev, self.page);
        // Prefetch neighbours.
        if self.page + 1 < npages {
            self.request(self.rev, self.page + 1);
        }
        let key = (self.rev, self.page);
        let Some(view) = self.pages.get(&key).cloned() else {
            spinner(&p, rect.center(), now);
            self.controls(ui, rect, l, now);
            return;
        };
        let fit = fit_cam(&view, rect, self.xray);
        if self.cam.is_none() {
            self.cam = Some(fit);
        }
        // X-ray takes in what lies off the page; leaving it goes back to the page.
        if self.xray != self.xray_was {
            self.xray_was = self.xray;
            self.xray_t0 = now;
            if self.focus.is_none() && self.want.is_none() && (view.extent.w() > view.page.w() + 1.0 || view.extent.h() > view.page.h() + 1.0) {
                self.fly_to(now, fit);
            }
        }
        // A pending fly-to target.
        if let Some((r, pg, t)) = self.want.clone()
            && r == self.rev && pg == self.page {
                let target = match t {
                    Target::Rect(rc) => Some(rc),
                    Target::Words(w) => find_words(&view, &w),
                };
                if let Some(rc) = target {
                    // Frame the passage with room around it, never closer than 2.6x the fit.
                    let w = ((rc[2] - rc[0]) * 1.8).max(view.page.w() * 0.45);
                    let h = ((rc[3] - rc[1]) * 6.0).max(80.0);
                    let zoom = ((rect.width() as f64 / w).min((rect.height() - 140.0) as f64 / h) as f32).clamp(fit.zoom, fit.zoom * 2.6);
                    let half = (rect.width() / 2.0 / zoom) as f64;
                    let cx = ((rc[0] + rc[2]) / 2.0).clamp(view.page.x0 + half.min(view.page.w() / 2.0), view.page.x1 - half.min(view.page.w() / 2.0));
                    let to = Cam { cx, cy: (rc[1] + rc[3]) / 2.0, zoom };
                    if self.cam.is_none() {
                        self.cam = Some(fit);
                    }
                    self.fly_to(now, to);
                    self.focus = Some((rc, now));
                }
                self.want = None;
            }
        // Camera animation.
        if let (Some(from), Some(to)) = (self.cam_from.or(self.cam), self.cam_to) {
            let k = ease_in_out(((now - self.cam_t0) / 0.75) as f32);
            let lz = (from.zoom.ln() + (to.zoom.ln() - from.zoom.ln()) * k).exp();
            self.cam = Some(Cam { cx: from.cx + (to.cx - from.cx) * k as f64, cy: from.cy + (to.cy - from.cy) * k as f64, zoom: lz });
            if k >= 1.0 {
                self.cam_to = None;
                self.cam_from = None;
            }
        }
        // Pan and zoom.
        let mut cam = self.cam.unwrap_or(fit);
        if resp.dragged() {
            let d = resp.drag_delta();
            cam.cx -= (d.x / cam.zoom) as f64;
            cam.cy += (d.y / cam.zoom) as f64;
            self.cam_to = None;
        }
        if resp.hovered() {
            let (scroll, zoom_delta, pointer) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            let factor = zoom_delta * (scroll.y * 0.0025).exp();
            if (factor - 1.0).abs() > 1e-4
                && let Some(ptr) = pointer {
                    let before = to_page(cam, rect, ptr);
                    cam.zoom = (cam.zoom * factor).clamp(fit.zoom * 0.3, fit.zoom * 30.0);
                    let after = to_page(cam, rect, ptr);
                    cam.cx += before.0 - after.0;
                    cam.cy += before.1 - after.1;
                    self.cam_to = None;
                }
        }
        if resp.double_clicked() {
            self.fly_to(now, fit);
        }
        self.cam = Some(cam);
        // Animation clocks.
        let xr = ui.ctx().animate_bool_with_time(ui.scope_id().with("xray"), self.xray, 0.6);
        let arrived = self.arrived.get(&key).copied().unwrap_or(now);
        let sweep = ease_in_out(((now - arrived) / 0.8) as f32);
        let appear = ease_out(((now - self.rev_changed.max(arrived - 0.0)) / 0.45) as f32);
        let pulse = ((now * 3.2).sin() * 0.5 + 0.5) as f32;
        let diff = page_diff(l, &view);
        draw_page(&p, ui.ctx(), &mut self.textures, &view, cam, rect, xr, sweep, appear, pulse, &diff);
        // Measured redactions on this page: calipers and a reel of names.
        if let Some(rep) = &l.report
            && self.rev + 1 == l.pages_per_rev.len() {
                let start0 = arrived.max(self.xray_t0) + 0.5;
                let clicked_at = if resp.clicked() { resp.interact_pointer_pos() } else { None };
                for (i, s) in rep.oracle.slots.iter().enumerate().filter(|(_, s)| s.page == self.page + 1) {
                    let sr = Rect::from_two_pos(to_screen(cam, rect, s.rect[0], s.rect[3]), to_screen(cam, rect, s.rect[2], s.rect[1]));
                    let choices = self.choices(i, s);
                    if let Some(ptr) = clicked_at
                        && sr.expand(4.0).contains(ptr) {
                            let next = self.reels.get(&i).map(|r| r.1 + 1).unwrap_or(1);
                            self.reels.insert(i, (now, if choices.is_empty() { 0 } else { next % choices.len() }));
                            self.xray = true;
                        }
                    let (t0, pick) = self.reels.get(&i).map(|(t, c)| (t.max(start0), *c)).unwrap_or((start0, 0));
                    draw_slot(&p, sr, s, i, xr, (now - t0) as f32, &choices, pick, now);
                }
            }
        // Focus ring.
        if let Some((rc, t0)) = self.focus {
            let age = (now - t0) as f32;
            let a = to_screen(cam, rect, rc[0], rc[3]);
            let b = to_screen(cam, rect, rc[2], rc[1]);
            let r = Rect::from_two_pos(a, b).expand(6.0);
            let k = ease_out((age - 0.6) / 0.5);
            for ring in 0..3 {
                let rk = ((age - 0.7 - ring as f32 * 0.25) / 1.2).clamp(0.0, 1.0);
                if rk > 0.0 && rk < 1.0 {
                    p.rect_stroke(r.expand(rk * 26.0), 10, Stroke::new(2.0, fade(AMBER, (1.0 - rk) * 0.8)), StrokeKind::Outside);
                }
            }
            p.rect_stroke(r, 6, Stroke::new(2.0, fade(AMBER, k)), StrokeKind::Outside);
            if age > 4.0 {
                self.focus = None;
            }
        }
        // Banner for pages that a later version deletes.
        if let Some(rep) = &l.report
            && let Some(next) = rep.revisions.get(self.rev + 1)
                && next.pages_removed.contains(&(self.page + 1)) {
                    banner(&p, rect, &format!("this page is deleted in version {}: it survives only here", next.n), RED);
                }
        if view.ocr && xr < 0.5 {
            banner(&p, rect, "scanned page with a hidden text layer for search (normal)", DIM);
        }
        self.controls(ui, rect, l, now);
    }

    fn controls(&mut self, ui: &mut egui::Ui, rect: Rect, l: &Loaded, now: f64) {
        let nrev = l.pages_per_rev.len();
        let npages = self.pages_in(self.rev);
        let bar_w = (rect.width() - 40.0).min(760.0);
        let bar = Rect::from_center_size(pos2(rect.center().x, rect.bottom() - 40.0), vec2(bar_w, 50.0));
        let p = ui.painter_at(rect);
        p.rect_filled(bar.translate(vec2(0.0, 4.0)), 25, Color32::from_black_alpha(80));
        p.rect_filled(bar, 25, fade(PANEL, 0.96));
        p.rect_stroke(bar, 25, Stroke::new(1.0, CARD_HI), StrokeKind::Inside);
        ui.scope_builder(egui::UiBuilder::new().max_rect(bar.shrink2(vec2(16.0, 8.0))), |ui| {
            ui.horizontal_centered(|ui| {
                // Pages.
                if ui.add_enabled(self.page > 0, egui::Button::new(egui::RichText::new("‹").size(20.0)).frame(false)).clicked() {
                    self.go(now, self.rev, self.page - 1, None);
                }
                let mut pg = self.page + 1;
                let dv = ui.add(egui::DragValue::new(&mut pg).range(1..=npages.max(1)).prefix("page ").suffix(format!(" / {}", npages.max(1))).speed(0.05));
                dv.on_hover_text("Drag, or click and type a page number");
                if pg != self.page + 1 {
                    self.go(now, self.rev, pg - 1, None);
                }
                if ui.add_enabled(self.page + 1 < npages, egui::Button::new(egui::RichText::new("›").size(20.0)).frame(false)).clicked() {
                    self.go(now, self.rev, self.page + 1, None);
                }
                ui.separator();
                // Versions scrubber.
                if nrev > 1 {
                    ui.label(egui::RichText::new("version").color(DIM));
                    let w = (bar_w - 430.0).clamp(80.0, 260.0);
                    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click_and_drag());
                    let pp = ui.painter();
                    let y = r.center().y;
                    pp.line_segment([pos2(r.left() + 8.0, y), pos2(r.right() - 8.0, y)], Stroke::new(2.0, CARD_HI));
                    let xs: Vec<f32> = (0..nrev).map(|i| r.left() + 8.0 + (r.width() - 16.0) * i as f32 / (nrev - 1) as f32).collect();
                    let removed: Vec<bool> = l.report.as_ref().map(|rep| rep.revisions.iter().map(|v| !v.removed.is_empty() || !v.pages_removed.is_empty()).collect()).unwrap_or_default();
                    for (i, x) in xs.iter().enumerate() {
                        pp.circle_filled(pos2(*x, y), 4.0, if removed.get(i).copied().unwrap_or(false) { RED } else { DIM });
                    }
                    let knob = ui.ctx().animate_value_with_time(ui.scope_id().with("knob"), xs[self.rev], 0.3);
                    pp.circle_filled(pos2(knob, y), 9.0, AMBER);
                    pp.text(pos2(knob, y), Align2::CENTER_CENTER, format!("{}", self.rev + 1), FontId::proportional(11.0), BG);
                    if let Some(ptr) = resp.interact_pointer_pos()
                        && (resp.clicked() || resp.dragged()) {
                            let i = xs.iter().enumerate().min_by(|a, b| (a.1 - ptr.x).abs().total_cmp(&(b.1 - ptr.x).abs())).map(|(i, _)| i).unwrap_or(0);
                            if i != self.rev {
                                self.go(now, i, self.page, None);
                            }
                        }
                    ui.label(egui::RichText::new(format!("{}/{}", self.rev + 1, nrev)).color(DIM));
                    ui.separator();
                }
                // X-ray switch.
                let (r, resp) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
                let k = ui.ctx().animate_bool_with_time(ui.scope_id().with("xsw"), self.xray, 0.25);
                let pp = ui.painter();
                pp.rect_filled(r, 12, mix(CARD_HI, AMBER, k));
                pp.circle_filled(pos2(r.left() + 12.0 + k * 20.0, r.center().y), 9.0, mix(DIM, BG, k));
                if resp.clicked() {
                    self.xray = !self.xray;
                }
                let lab = ui.label(egui::RichText::new("x-ray").color(mix(DIM, AMBER, k)));
                if lab.clicked() {
                    self.xray = !self.xray;
                }
                resp.on_hover_text("Peel covering boxes away and light up hidden text  (X)");
                ui.separator();
                if ui.add(egui::Button::new("fit").frame(false)).on_hover_text("Fit the page  (F, or double-click)").clicked() {
                    self.cam = None;
                    self.cam_to = None;
                }
            });
        });
    }

    fn draw_toast(&mut self, ui: &mut egui::Ui) {
        let Some((msg, t0, ok)) = self.toast.clone() else { return };
        let now = ui.ctx().input(|i| i.time);
        let age = (now - t0) as f32;
        let k = ease_out(age / 0.35) * (1.0 - ease_out((age - 4.0) / 0.4));
        if age > 4.5 {
            self.toast = None;
            return;
        }
        let r = ui.max_rect();
        let w = (msg.len() as f32 * 7.6 + 40.0).min(r.width() - 40.0);
        let tr = Rect::from_center_size(pos2(r.center().x, r.bottom() - 100.0 + (1.0 - k) * 30.0), vec2(w, 38.0));
        let p = ui.painter();
        p.rect_filled(tr, 19, fade(CARD_HI, k));
        p.rect_stroke(tr, 19, Stroke::new(1.0, fade(if ok { GREEN } else { RED }, k)), StrokeKind::Inside);
        p.text(tr.center(), Align2::CENTER_CENTER, clip(&msg, 110), FontId::proportional(14.0), fade(INK, k));
        ui.ctx().request_repaint();
    }
}

// ── Page drawing ────────────────────────────────────────────────────────────────────────────

struct Diff {
    /// Glyphs removed in the next version (red), added in this one (green).
    removed: HashSet<usize>,
    added: HashSet<usize>,
}

fn tokens_with_ranges(s: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let st = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        out.push((chars[st..i].iter().collect(), st..i));
    }
    out
}

/// Glyphs that make up `words` (in order) somewhere on the page.
fn mark_words(view: &PageView, words: &str, out: &mut HashSet<usize>) -> Option<[f64; 4]> {
    let want: Vec<&str> = words.split_whitespace().collect();
    if want.is_empty() {
        return None;
    }
    for line in &view.lines {
        let toks = tokens_with_ranges(&line.text);
        for s in 0..toks.len() {
            if s + want.len() <= toks.len() && (0..want.len()).all(|k| toks[s + k].0 == want[k]) {
                let range = toks[s].1.start..toks[s + want.len() - 1].1.end;
                let mut bb: Option<[f64; 4]> = None;
                for (gi, cr) in &line.glyphs {
                    if cr.start < range.end && cr.end > range.start {
                        out.insert(*gi);
                        let r = view.glyphs[*gi].rect;
                        bb = Some(match bb {
                            None => [r.x0, r.y0, r.x1, r.y1],
                            Some(b) => [b[0].min(r.x0), b[1].min(r.y0), b[2].max(r.x1), b[3].max(r.y1)],
                        });
                    }
                }
                return bb;
            }
        }
    }
    None
}

fn find_words(view: &PageView, words: &str) -> Option<[f64; 4]> {
    mark_words(view, words, &mut HashSet::new())
}

fn page_diff(l: &Loaded, view: &PageView) -> Diff {
    let mut d = Diff { removed: HashSet::new(), added: HashSet::new() };
    let Some(rep) = &l.report else { return d };
    if let Some(next) = rep.revisions.get(view.rev + 1) {
        for c in next.removed.iter().filter(|c| c.page == view.index + 1) {
            mark_words(view, &c.words, &mut d.removed);
        }
    }
    if view.rev > 0
        && let Some(cur) = rep.revisions.get(view.rev) {
            for c in cur.added.iter().filter(|c| c.page == view.index + 1) {
                mark_words(view, &c.words, &mut d.added);
            }
        }
    d
}

/// Text as drawn: dark ink turns light on the x-ray film; light text stays light.
fn ink(lum: f32, xr: f32) -> Color32 {
    if lum < 0.5 { mix(gray(lum), gray(0.86 - lum * 0.6), xr) } else { gray(lum) }
}

/// Fills on the film: light ones melt into it, dark ones stay dark bars.
fn fill(lum: f32, xr: f32) -> Color32 {
    if lum > 0.5 { mix(gray(lum), FILM, xr) } else { mix(gray(lum), Color32::from_rgb(6, 9, 13), xr) }
}

fn fit_cam(v: &PageView, r: Rect, xray: bool) -> Cam {
    let e = if xray { v.extent } else { v.page };
    let avail = vec2(r.width() - 60.0, r.height() - 130.0);
    let zoom = ((avail.x as f64 / e.w().max(1.0)).min(avail.y as f64 / e.h().max(1.0)) as f32).max(0.05);
    Cam { cx: (e.x0 + e.x1) / 2.0, cy: (e.y0 + e.y1) / 2.0 - 30.0 / zoom as f64, zoom }
}

fn to_screen(c: Cam, r: Rect, x: f64, y: f64) -> Pos2 {
    pos2(r.center().x + ((x - c.cx) as f32) * c.zoom, r.center().y - ((y - c.cy) as f32) * c.zoom)
}

fn to_page(c: Cam, r: Rect, p: Pos2) -> (f64, f64) {
    (c.cx + ((p.x - r.center().x) / c.zoom) as f64, c.cy - ((p.y - r.center().y) / c.zoom) as f64)
}

fn srect(c: Cam, r: Rect, pr: &crate::content::Rect) -> Rect {
    Rect::from_two_pos(to_screen(c, r, pr.x0, pr.y1), to_screen(c, r, pr.x1, pr.y0))
}

#[allow(clippy::too_many_arguments)]
fn draw_page(p: &egui::Painter, ctx: &egui::Context, textures: &mut HashMap<(usize, usize, usize), egui::TextureHandle>, v: &PageView, cam: Cam, r: Rect, xr: f32, sweep: f32, appear: f32, pulse: f32, diff: &Diff) {
    let paper = srect(cam, r, &v.page);
    // Shadow and paper.
    for k in 1..6 {
        p.rect_filled(paper.translate(vec2(0.0, k as f32 * 2.0)).expand(k as f32), 4, Color32::from_black_alpha(18));
    }
    p.rect_filled(paper, 2, fade(mix(PAPER, FILM, xr * 0.94), 0.35 + 0.65 * appear));
    if xr > 0.01 {
        // Film grain lines, like a lightbox.
        let step = 6.0;
        let mut y = paper.top();
        while y < paper.bottom() {
            p.line_segment([pos2(paper.left(), y), pos2(paper.right(), y)], Stroke::new(1.0, fade(Color32::from_rgb(28, 40, 54), xr * 0.25)));
            y += step;
        }
    }
    // Off-page area is shown in x-ray mode as a dashed frame.
    if xr > 0.01 && (v.extent.w() > v.page.w() + 1.0 || v.extent.h() > v.page.h() + 1.0) {
        let ext = srect(cam, r, &v.extent).expand(12.0);
        dashed_rect(p, ext, 6.0, 0.0, Stroke::new(1.0, fade(CYAN, xr * 0.6)));
        p.text(ext.left_top() + vec2(6.0, -14.0), Align2::LEFT_CENTER, "outside the page", FontId::proportional(11.0), fade(CYAN, xr));
    }
    // The page is revealed by a sweep from top to bottom as it arrives.
    let reveal_y = paper.top() + (paper.height() + 40.0) * sweep;
    let visible = |sr: &Rect| -> bool { sr.top() < reveal_y && sr.right() >= r.left() && sr.left() <= r.right() && sr.bottom() >= r.top() && sr.top() <= r.bottom() };
    let a = appear;
    // Draw in painting order.
    enum Item {
        G(usize),
        P(usize),
        I(usize),
    }
    let mut items: Vec<(usize, u8, Item)> = Vec::with_capacity(v.glyphs.len() + v.paints.len() + v.pictures.len());
    items.extend(v.pictures.iter().enumerate().map(|(i, x)| (x.seq, 0, Item::I(i))));
    items.extend(v.paints.iter().enumerate().map(|(i, x)| (x.seq, 1, Item::P(i))));
    items.extend(v.glyphs.iter().enumerate().map(|(i, x)| (x.seq, 2, Item::G(i))));
    items.sort_by_key(|(s, o, _)| (*s, *o));
    let mut late: Vec<usize> = Vec::new();
    let mut word: Vec<usize> = Vec::new();
    for (_, _, it) in &items {
        if !matches!(it, Item::G(_)) && !word.is_empty() {
            draw_word(p, cam, r, v, &word, Some(ink(v.glyphs[word[0]].lum, xr)), a, &visible);
            word.clear();
        }
        match it {
            Item::I(i) => {
                let pic = &v.pictures[*i];
                let sr = srect(cam, r, &pic.rect);
                if !visible(&sr) {
                    continue;
                }
                let alpha = a * if pic.covers { 1.0 - 0.8 * xr } else { 1.0 - 0.6 * xr };
                match &pic.pixels {
                    Some(img) => {
                        let key = (v.rev, v.index, *i);
                        let tex = textures.entry(key).or_insert_with(|| ctx.load_texture(format!("img-{}-{}-{}", v.rev, v.index, i), (**img).clone(), egui::TextureOptions::LINEAR));
                        p.image(tex.id(), sr, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), fade(Color32::WHITE, alpha));
                    }
                    None => {
                        p.rect_filled(sr, 0, fade(Color32::from_gray(214), alpha));
                        p.line_segment([sr.left_top(), sr.right_bottom()], Stroke::new(1.0, fade(Color32::from_gray(180), alpha)));
                        p.line_segment([sr.right_top(), sr.left_bottom()], Stroke::new(1.0, fade(Color32::from_gray(180), alpha)));
                    }
                }
                if pic.covers && xr > 0.01 {
                    p.rect_stroke(sr, 0, Stroke::new(1.5, fade(RED, xr)), StrokeKind::Outside);
                }
            }
            Item::P(i) => {
                let pt = &v.paints[*i];
                let sr = srect(cam, r, &pt.rect);
                if !visible(&sr) {
                    continue;
                }
                let Some(lum) = pt.lum else { continue };
                let base = pt.alpha.clamp(0.0, 1.0) * a;
                let alpha = if pt.covers { base * (1.0 - 0.86 * xr) } else { base };
                p.rect_filled(sr, 0, fade(fill(lum, xr), alpha));
                if pt.covers && xr > 0.01 {
                    // The peeled box: an outline that marches.
                    dashed_rect(p, sr, 0.0, pulse * 8.0, Stroke::new(1.2, fade(RED, xr * 0.9)));
                }
            }
            Item::G(i) => {
                let g = &v.glyphs[*i];
                if g.invisible && !g.lit {
                    continue; // e.g. the search layer of a scanned page
                }
                if diff.removed.contains(i) || diff.added.contains(i) {
                    late.push(*i);
                    continue;
                }
                if g.kind.is_some() {
                    if g.lit {
                        late.push(*i);
                    }
                    if !matches!(g.kind, Some(Kind::Covered | Kind::CoveredLabel | Kind::Highlighted | Kind::WhitedOut | Kind::UnderImage | Kind::MarkedNotApplied)) {
                        continue; // genuinely not drawn by a viewer
                    }
                }
                if g.lit && xr > 0.0 {
                    // Lit text is drawn again on top; underneath it fades out with the x-ray.
                    if !word.is_empty() {
                        draw_word(p, cam, r, v, &word, Some(ink(v.glyphs[word[0]].lum, xr)), a, &visible);
                        word.clear();
                    }
                    draw_word(p, cam, r, v, &[*i], Some(ink(g.lum, xr)), a * (1.0 - xr), &visible);
                    continue;
                }
                if !word.is_empty() && !continues(v, *word.last().unwrap(), *i) {
                    draw_word(p, cam, r, v, &word, Some(ink(v.glyphs[word[0]].lum, xr)), a, &visible);
                    word.clear();
                }
                word.push(*i);
            }
        }
    }
    if !word.is_empty() {
        draw_word(p, cam, r, v, &word, Some(ink(v.glyphs[word[0]].lum, xr)), a, &visible);
    }
    // Hidden, removed and added text on top, lit up: one glow per word.
    struct Group {
        idx: Vec<usize>,
        col: Color32,
        strength: f32,
        removed: bool,
        added: bool,
    }
    let mut groups: Vec<Group> = Vec::new();
    for &i in &late {
        let g = &v.glyphs[i];
        let (col, strength) = match &g.kind {
            Some(Kind::Covered | Kind::Highlighted | Kind::MarkedNotApplied | Kind::WhitedOut | Kind::UnderImage) => (AMBER, xr),
            Some(Kind::CoveredLabel) => (VIOLET, xr),
            Some(_) => (CYAN, xr),
            None if diff.removed.contains(&i) => (RED, 1.0),
            None => (GREEN, 1.0),
        };
        if strength < 0.01 {
            continue;
        }
        let removed = g.kind.is_none() && diff.removed.contains(&i);
        let added = g.kind.is_none() && diff.added.contains(&i);
        match groups.last_mut() {
            Some(gr) if gr.col == col && i == gr.idx.last().unwrap() + 1 && same_line(v, *gr.idx.last().unwrap(), i) => gr.idx.push(i),
            _ => groups.push(Group { idx: vec![i], col, strength, removed, added }),
        }
    }
    for gr in &groups {
        let bb = gr.idx.iter().map(|&i| srect(cam, r, &v.glyphs[i].rect)).reduce(|x, y| x.union(y)).unwrap();
        if !visible(&bb) {
            continue;
        }
        let k = gr.strength * a;
        p.rect_filled(bb.expand(3.0 + pulse * 2.5), 4, fade(gr.col, 0.10 * k));
        p.rect_filled(bb.expand(1.0), 3, fade(gr.col, 0.14 * k));
        let tiny = bb.height() < 4.0;
        // Covered text that sits under visible text (a label printed over it) floats up into a tag.
        let lift = matches!(v.glyphs[gr.idx[0]].kind, Some(Kind::Covered | Kind::CoveredLabel | Kind::Highlighted | Kind::WhitedOut | Kind::UnderImage))
            && v.glyphs.iter().enumerate().any(|(j, o)| o.kind.is_none() && !o.text.trim().is_empty() && !gr.idx.contains(&j) && srect(cam, r, &o.rect).intersects(bb.shrink(1.0)));
        if lift && !tiny {
            let text: String = gr.idx.iter().map(|&i| v.glyphs[i].text.as_str()).collect::<String>().trim().to_string();
            let size = (bb.height() * 0.72).clamp(9.0, 22.0);
            let galley = p.layout_no_wrap(text, FontId::proportional(size), fade(gr.col, k));
            let rise = ease_out(xr) * (bb.height() * 1.25 + 6.0);
            let tag = Rect::from_min_size(pos2(bb.left(), bb.top() - rise - galley.size().y * 0.15), galley.size() + vec2(12.0, 4.0));
            p.line_segment([pos2(tag.left() + 8.0, tag.bottom()), pos2(bb.left() + 8.0, bb.top())], Stroke::new(1.0, fade(gr.col, k)));
            p.rect_filled(tag, 5, fade(Color32::from_rgb(12, 16, 22), 0.92 * k));
            p.rect_stroke(tag, 5, Stroke::new(1.0, fade(gr.col, k)), StrokeKind::Inside);
            p.galley(tag.min + vec2(6.0, 2.0), galley, fade(gr.col, k));
            continue;
        }
        if tiny {
            p.rect_filled(bb.expand(1.0), 0, fade(gr.col, k));
        } else {
            let lum = 0.95;
            let words: Vec<Vec<usize>> = gr.idx.iter().fold(Vec::new(), |mut acc: Vec<Vec<usize>>, &i| {
                match acc.last_mut() {
                    Some(w) if continues(v, *w.last().unwrap(), i) => w.push(i),
                    _ => acc.push(vec![i]),
                }
                acc
            });
            for w in &words {
                draw_word(p, cam, r, v, w, Some(mix(gray(lum), gr.col, gr.strength)), a, &visible);
            }
        }
        if gr.removed {
            let y = bb.center().y;
            p.line_segment([pos2(bb.left(), y), pos2(bb.right(), y)], Stroke::new(1.6, fade(RED, 0.9 * a)));
        }
        if gr.added {
            p.line_segment([pos2(bb.left(), bb.bottom()), pos2(bb.right(), bb.bottom())], Stroke::new(1.6, fade(GREEN, 0.9 * a)));
        }
    }
    // Callouts for text too small to read: a magnifier label beside each run.
    if xr > 0.05 {
        let mut done: Vec<Rect> = Vec::new();
        for line in &v.lines {
            let tiny: Vec<usize> = line.glyphs.iter().map(|(g, _)| *g).filter(|g| matches!(v.glyphs[*g].kind, Some(Kind::Tiny))).collect();
            if tiny.is_empty() {
                continue;
            }
            let bb = tiny.iter().map(|&g| srect(cam, r, &v.glyphs[g].rect)).reduce(|a, b| a.union(b)).unwrap();
            if done.iter().any(|d| d.intersects(bb)) {
                continue;
            }
            done.push(bb);
            let text: String = tiny.iter().map(|&g| v.glyphs[g].text.as_str()).collect();
            let at = pos2(bb.right() + 24.0, bb.center().y - 14.0);
            p.line_segment([bb.right_center(), at + vec2(0.0, 10.0)], Stroke::new(1.0, fade(CYAN, xr)));
            let galley = p.layout_no_wrap(clip(&text, 80), FontId::proportional(12.0), fade(BG, xr));
            let box_r = Rect::from_min_size(at, galley.size() + vec2(12.0, 6.0));
            p.rect_filled(box_r, 4, fade(CYAN, xr));
            p.galley(at + vec2(6.0, 3.0), galley, fade(BG, xr));
        }
    }
    // The sweep line.
    if sweep < 1.0 {
        let y = reveal_y.min(paper.bottom());
        for k in 0..10 {
            p.rect_filled(Rect::from_min_max(pos2(paper.left(), y - k as f32 * 3.0 - 3.0), pos2(paper.right(), y - k as f32 * 3.0)), 0, fade(CYAN, 0.18 * (1.0 - k as f32 / 10.0)));
        }
        p.line_segment([pos2(paper.left() - 6.0, y), pos2(paper.right() + 6.0, y)], Stroke::new(2.0, CYAN));
    }
}

fn same_line(v: &PageView, a: usize, b: usize) -> bool {
    let (ga, gb) = (&v.glyphs[a], &v.glyphs[b]);
    let h = ga.rect.h().max(gb.rect.h()).max(0.1);
    (ga.rect.y0 - gb.rect.y0).abs() < h * 0.3 && gb.rect.x0 - ga.rect.x1 < h * 2.0
}

/// Is glyph `b` the next letter of the same word as `a`?
fn continues(v: &PageView, a: usize, b: usize) -> bool {
    if b != a + 1 {
        return false;
    }
    let (ga, gb) = (&v.glyphs[a], &v.glyphs[b]);
    let h = ga.rect.h().max(gb.rect.h()).max(0.1);
    ga.seq == gb.seq && !ga.text.trim().is_empty() && !gb.text.trim().is_empty() && (ga.rect.y0 - gb.rect.y0).abs() < h * 0.2 && gb.rect.x0 - ga.rect.x1 < h * 0.25 && gb.rect.x0 >= ga.rect.x0
}

/// Draw a run of glyphs as one word, sized to the height of the glyphs and squeezed to the
/// width they take on the page.
#[allow(clippy::too_many_arguments)]
fn draw_word(p: &egui::Painter, cam: Cam, r: Rect, v: &PageView, idx: &[usize], col: Option<Color32>, a: f32, visible: &dyn Fn(&Rect) -> bool) {
    let first = &v.glyphs[idx[0]];
    let mut bb = srect(cam, r, &first.rect);
    let mut text = String::new();
    for &i in idx {
        bb = bb.union(srect(cam, r, &v.glyphs[i].rect));
        text.push_str(&v.glyphs[i].text);
    }
    let text = text.trim();
    if text.is_empty() || !visible(&bb) {
        return;
    }
    let col = col.unwrap_or_else(|| gray(first.lum));
    let size = bb.height() * 0.78;
    if size < 3.0 {
        p.rect_filled(Rect::from_min_size(pos2(bb.left(), bb.center().y - 0.5), vec2(bb.width() * 0.9, 1.0)), 0, fade(col, a * 0.45));
        return;
    }
    let size = size.min(400.0);
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(size), fade(col, a));
    let fit = if galley.size().x > 0.5 { (bb.width() / galley.size().x).clamp(0.7, 1.12) } else { 1.0 };
    let galley = if (fit - 1.0).abs() > 0.03 { p.layout_no_wrap(text.to_string(), FontId::proportional(size * fit), fade(col, a)) } else { galley };
    let baseline = bb.top() + bb.height() * 0.8;
    p.galley(pos2(bb.left(), baseline - galley.size().y * 0.8), galley, fade(col, a));
}

/// A measured redaction in x-ray: a violet void, calipers that open to its width, and a reel
/// of names that spins and lands on what fits (or on blank letter slots when nothing can be
/// told apart).
#[allow(clippy::too_many_arguments)]
fn draw_slot(p: &egui::Painter, sr: Rect, s: &crate::oracle::Slot, i: usize, xr: f32, t: f32, choices: &[crate::oracle::Fit], pick: usize, now: f64) {
    if xr < 0.01 || sr.width() < 2.0 {
        return;
    }
    let a = xr;
    let glow = ((now * 2.4).sin() * 0.5 + 0.5) as f32;
    p.rect_filled(sr.expand(2.0), 3, fade(Color32::from_rgb(26, 12, 44), a));
    p.rect_stroke(sr.expand(2.0), 3, Stroke::new(1.0 + glow * 0.6, fade(VIOLET, a * (0.6 + 0.4 * glow))), StrokeKind::Outside);
    // Calipers.
    let ck = ease_out(t / 0.6);
    let y = sr.top() - 9.0;
    let half = sr.width() / 2.0 * ck + 2.0;
    let cx = sr.center().x;
    let st = Stroke::new(1.2, fade(VIOLET, a));
    p.line_segment([pos2(cx - half, y), pos2(cx + half, y)], st);
    for x in [cx - half, cx + half] {
        p.line_segment([pos2(x, y - 4.0), pos2(x, sr.top() - 1.0)], st);
    }
    let lk = ease_out((t - 0.35) / 0.4);
    pill(p, pos2(cx, y - 4.0), Align2::CENTER_BOTTOM, &format!("{:.2} pt  ·  {}–{} letters", s.width, s.letters.0, s.letters.1), VIOLET, a * lk);
    // The reel.
    let target = choices.get(pick % choices.len().max(1)).map(|f| f.text.clone());
    let rolls = 16usize;
    let spin = 2.2f32;
    let first: Vec<&str> = crate::oracle::FIRST.split_whitespace().collect();
    let lastn: Vec<&str> = crate::oracle::LAST.split_whitespace().collect();
    let name_at = |k: usize| -> String {
        if k + 1 == rolls {
            return target.clone().unwrap_or_default();
        }
        if let Some(f) = choices.get((k * 7 + i) % (choices.len() + 3)) {
            return f.text.clone();
        }
        let h = (k as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (i as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        format!("{} {}", first[(h % first.len() as u64) as usize], lastn[((h >> 20) % lastn.len() as u64) as usize])
    };
    let rk = ease_out(((t - 0.4) / spin).clamp(0.0, 1.0));
    let pos = rk * (rolls - 1) as f32;
    let landed = rk >= 0.999;
    let clip = p.with_clip_rect(sr.intersect(p.clip_rect()));
    let h = sr.height();
    let draw_name = |txt: &str, dy: f32, col: Color32| {
        if txt.is_empty() {
            return;
        }
        let mut size = (h * 0.74).max(4.0);
        let gw = clip.layout_no_wrap(txt.to_string(), FontId::proportional(size), col).size().x;
        if gw > sr.width() * 0.96 {
            size *= sr.width() * 0.96 / gw;
        }
        clip.text(pos2(sr.center().x, sr.center().y + dy), Align2::CENTER_CENTER, txt, FontId::proportional(size), col);
    };
    if t > 0.4 {
        let k0 = pos.floor() as usize;
        let frac = pos - pos.floor();
        if landed {
            match &target {
                Some(txt) => {
                    clip.rect_filled(sr, 2, fade(VIOLET, a * 0.10 * (0.5 + glow)));
                    draw_name(txt, 0.0, fade(mix(VIOLET, Color32::WHITE, 0.35 + 0.25 * glow), a));
                }
                None => {
                    // Blank letter slots, as many as fit.
                    let n = ((s.letters.0 + s.letters.1) / 2).clamp(1, 40);
                    let cw = sr.width() / n as f32;
                    for j in 0..n {
                        let x = sr.left() + cw * (j as f32 + 0.5);
                        let wob = ((now * 3.0 + j as f64 * 0.7).sin() * 0.5 + 0.5) as f32;
                        clip.line_segment([pos2(x - cw * 0.32, sr.bottom() - h * 0.22), pos2(x + cw * 0.32, sr.bottom() - h * 0.22)], Stroke::new(1.5, fade(VIOLET, a * (0.45 + 0.4 * wob))));
                    }
                }
            }
        } else {
            let blur = mix(DIM, VIOLET, rk);
            draw_name(&name_at(k0), -frac * h, fade(blur, a * (1.0 - frac * 0.6)));
            draw_name(&name_at((k0 + 1).min(rolls - 1)), (1.0 - frac) * h, fade(blur, a * (0.4 + frac * 0.6)));
        }
    }
    // What it means, under the box.
    if landed {
        let bk = ease_out((t - 0.4 - spin) / 0.4);
        let line = match choices.get(pick % choices.len().max(1)) {
            Some(f) => {
                let ghosts = if f.ghosts > 0 { format!("  ·  uses {} ghost letters", f.ghosts) } else { String::new() };
                let more = if choices.len() > 1 { format!("  ·  {}/{} (click)", pick % choices.len() + 1, choices.len()) } else { String::new() };
                format!("{:+.2} pt  ·  {}{ghosts}{more}", f.width - s.width, f.source)
            }
            None if s.matched > 0 => format!("{} of {} names fit: the width can't choose", s.matched, s.tried),
            None => "type suspects in the Oracle tab".to_string(),
        };
        let line = if s.sole && !s.ghosts.is_empty() {
            let g: String = s.ghosts.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
            format!("{line}\nthe font's only redaction: it must contain {g}")
        } else {
            line
        };
        pill(p, pos2(sr.center().x, sr.bottom() + 6.0), Align2::CENTER_TOP, &line, VIOLET, a * bk);
    }
}

/// Your own fits first, then the general search's only when few enough fit to mean something.
fn reel_choices(mine: &[crate::oracle::Fit], s: &crate::oracle::Slot) -> Vec<crate::oracle::Fit> {
    let mut out: Vec<crate::oracle::Fit> = mine.to_vec();
    for f in &s.fits {
        let reason = f.source == "your list" || f.source.starts_with("recovered") || s.matched <= 25;
        if reason && !out.iter().any(|x| x.text == f.text) {
            out.push(f.clone());
        }
    }
    out
}

/// Small text on a dark rounded backing, so it reads over the page.
fn pill(p: &egui::Painter, at: Pos2, align: Align2, text: &str, col: Color32, a: f32) {
    if a <= 0.01 {
        return;
    }
    let g = p.layout(text.to_string(), FontId::proportional(11.0), fade(col, a), 600.0);
    let size = g.size() + vec2(14.0, 6.0);
    let r = align.anchor_size(at, size);
    p.rect_filled(r, 6, fade(Color32::from_rgb(18, 14, 30), a * 0.92));
    p.rect_stroke(r, 6, Stroke::new(1.0, fade(col, a * 0.35)), StrokeKind::Inside);
    p.galley(r.min + vec2(7.0, 3.0), g, col);
}

/// A font's letters as tiles; the ones nothing draws glow and float.
fn ghost_card(ui: &mut egui::Ui, g: &crate::oracle::Ghost, k: f32, now: f64) {
    let w = ui.available_width();
    let tile = vec2(22.0, 26.0);
    let per_row = (((w - 24.0) / (tile.x + 4.0)).floor() as usize).max(1);
    let rows = g.carried.len().div_ceil(per_row).max(1);
    let h = 52.0 + rows as f32 * (tile.y + 4.0) + 8.0;
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let rect = rect.translate(vec2((1.0 - k) * 36.0, 0.0));
    let p = ui.painter();
    p.rect_filled(rect, 10, fade(CARD, k));
    p.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, fade(VIOLET, k));
    p.text(rect.left_top() + vec2(14.0, 10.0), Align2::LEFT_TOP, clip(&g.font, 40), FontId::proportional(13.0), fade(INK, k));
    let pages = if g.pages.len() <= 4 { g.pages.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ") } else { format!("{}–{}", g.pages[0], g.pages[g.pages.len() - 1]) };
    p.text(rect.left_top() + vec2(14.0, 28.0), Align2::LEFT_TOP, format!("{} of {} letters drawn by nothing  ·  page {pages}", g.letters.len(), g.carried.len()), FontId::proportional(11.0), fade(DIM, k));
    for (j, c) in g.carried.iter().enumerate() {
        let (row, col) = (j / per_row, j % per_row);
        let ghost = g.letters.contains(c);
        let bob = if ghost { ((now * 2.0 + j as f64 * 0.9).sin() * 2.0) as f32 } else { 0.0 };
        let tr = Rect::from_min_size(rect.left_top() + vec2(14.0 + col as f32 * (tile.x + 4.0), 50.0 + row as f32 * (tile.y + 4.0) + bob), tile);
        if ghost {
            let pulse = ((now * 2.4 + j as f64).sin() * 0.5 + 0.5) as f32;
            p.rect_filled(tr.expand(2.0 + pulse * 2.0), 6, fade(VIOLET, k * 0.18));
            p.rect_filled(tr, 5, fade(Color32::from_rgb(52, 30, 86), k));
            p.rect_stroke(tr, 5, Stroke::new(1.2, fade(VIOLET, k)), StrokeKind::Inside);
            p.text(tr.center(), Align2::CENTER_CENTER, c, FontId::proportional(15.0), fade(Color32::WHITE, k));
        } else {
            p.rect_filled(tr, 5, fade(BG, k * 0.6));
            p.text(tr.center(), Align2::CENTER_CENTER, c, FontId::proportional(13.0), fade(FAINT, k));
        }
    }
    ui.ctx().request_repaint();
    ui.add_space(6.0);
}

// ── Side panel pieces ───────────────────────────────────────────────────────────────────────

fn stat(ui: &mut egui::Ui, n: usize, label: &str, col: Color32) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(n.to_string()).size(20.0).color(col).strong());
        ui.label(egui::RichText::new(label).size(11.0).color(DIM));
    });
    ui.add_space(6.0);
}

fn section_title(ui: &mut egui::Ui, t: &str, col: Color32) {
    ui.label(egui::RichText::new(t).size(11.5).color(col).strong());
    ui.add_space(2.0);
}

fn empty_note(ui: &mut egui::Ui, t: &str) {
    ui.add_space(10.0);
    ui.label(egui::RichText::new(t).size(13.0).color(DIM));
}

/// A finding card that slides in; ⟦marked⟧ text is lit in `col`.
fn card(ui: &mut egui::Ui, k: f32, selected: bool, col: Color32, title: &str, context: &str, detail: &str) -> egui::Response {
    let w = ui.available_width();
    let font = FontId::proportional(13.5);
    let mut job = egui::text::LayoutJob::default();
    let mut lit = false;
    for part in context.split_inclusive(['⟦', '⟧']) {
        let (txt, end) = match part.chars().last() {
            Some('⟦') => (&part[..part.len() - '⟦'.len_utf8()], Some(true)),
            Some('⟧') => (&part[..part.len() - '⟧'.len_utf8()], Some(false)),
            _ => (part, None),
        };
        let fmt = if lit {
            egui::TextFormat { font_id: font.clone(), color: fade(col, k), background: fade(col, 0.14 * k), ..Default::default() }
        } else {
            egui::TextFormat { font_id: font.clone(), color: fade(DIM, k), ..Default::default() }
        };
        job.append(&clip_keep(txt, 400), 0.0, fmt);
        if let Some(open) = end {
            lit = open;
        }
    }
    job.wrap.max_width = w - 28.0;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let h = 30.0 + galley.size().y + 22.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let rect = rect.translate(vec2((1.0 - k) * 36.0, 0.0));
    let hov = ui.ctx().animate_bool_with_time(resp.id.with("h"), resp.hovered() || selected, 0.15);
    let p = ui.painter();
    p.rect_filled(rect, 10, fade(mix(CARD, CARD_HI, hov), k));
    p.rect_filled(Rect::from_min_size(rect.min, vec2(3.0, rect.height())), CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, fade(col, k));
    if selected {
        p.rect_stroke(rect, 10, Stroke::new(1.0, fade(col, k)), StrokeKind::Inside);
    }
    p.text(rect.left_top() + vec2(14.0, 10.0), Align2::LEFT_TOP, title, FontId::proportional(12.0), fade(col, k));
    p.galley(rect.left_top() + vec2(14.0, 28.0), galley, DIM);
    p.text(rect.left_bottom() + vec2(14.0, -12.0), Align2::LEFT_CENTER, clip(detail, 70), FontId::proportional(11.0), fade(FAINT, k));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.add_space(6.0);
    resp
}

fn leftovers(ui: &mut egui::Ui, rep: &crate::analysis::Report, since: f32) {
    if rep.leftovers.is_empty() {
        empty_note(ui, "Every object in the file is used by the document: nothing was left behind.");
        return;
    }
    ui.label(egui::RichText::new("Objects still in the file that nothing in the document uses: replaced content, removed pages, images and old metadata. Viewers never show them.").size(12.0).color(DIM));
    ui.add_space(6.0);
    for (i, o) in rep.leftovers.iter().enumerate() {
        let k = ease_out((since - i as f32 * 0.05) / 0.45);
        let body = if o.text.is_empty() { String::new() } else { o.text.iter().take(8).cloned().collect::<Vec<_>>().join("\n") };
        let title = format!("object {}  ·  {}  ·  {}", o.num, o.what, human(o.bytes));
        card(ui, k, false, VIOLET, &title, &body, match o.why {
            crate::orphans::Why::Unreferenced => "still listed in the file, but unused",
            crate::orphans::Why::Unlisted => "not listed anywhere: dead bytes",
        });
    }
}

fn traces(ui: &mut egui::Ui, rep: &crate::analysis::Report, since: f32) {
    let t = &rep.traces;
    let mut rows: Vec<(String, String)> = Vec::new();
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
        rows.push(("author".into(), authors.join("  ›  ")));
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
        for v in x.fields.get("xmp:CreatorTool").into_iter().chain(x.history.iter().map(|h| &h.2)) {
            if !v.is_empty() && !tools.contains(v) {
                tools.push(v.clone());
            }
        }
    }
    if !tools.is_empty() {
        rows.push(("software".into(), tools.join("  ·  ")));
    }
    for (k, a, b) in &t.disagreements {
        rows.push(("mismatch".into(), format!("{k}: \"{a}\" in the document info, \"{b}\" in XMP")));
    }
    for n in t.notes.iter().filter(|n| !n.text.is_empty()) {
        rows.push(("comment".into(), format!("p{} {} by {}: \"{}\"", n.page, n.kind, if n.author.is_empty() { "unsigned" } else { &n.author }, n.text)));
    }
    for (name, v, hidden) in &t.fields {
        rows.push(("form field".into(), format!("{name} = \"{v}\"{}", if *hidden { " (hidden)" } else { "" })));
    }
    for a in &t.attachments {
        rows.push(("attachment".into(), format!("{} ({})", a.name, human(a.size))));
    }
    for p in &t.photos {
        let gps = p.gps.map(|(la, lo)| format!("  ·  GPS {la:.5}, {lo:.5}")).unwrap_or_default();
        rows.push(("photo".into(), format!("{}{}{}", if p.camera.is_empty() { "camera unknown" } else { &p.camera }, if p.taken.is_empty() { String::new() } else { format!("  ·  taken {}", p.taken) }, gps)));
    }
    for (pg, u) in t.links.iter().take(30) {
        rows.push(("link".into(), format!("p{pg} {u}")));
    }
    for (w, c) in &t.scripts {
        rows.push(("script".into(), format!("{w}: {}", clip(c, 160))));
    }
    if !t.off_layers.is_empty() {
        rows.push(("layers off".into(), t.off_layers.join(", ")));
    }
    if t.thumbnails > 0 {
        rows.push(("thumbnails".into(), format!("{} pages carry a stored thumbnail", t.thumbnails)));
    }
    for (app, bytes) in &t.piece_info {
        rows.push(("private data".into(), format!("{app} kept {} of its own data inside", human(*bytes))));
    }
    if let Some((a, b)) = &t.id {
        rows.push(("file ID".into(), if a == b { format!("{a} (unchanged)") } else { format!("{a} › {b}") }));
    }
    if rows.is_empty() {
        empty_note(ui, "No people, software or other traces recorded.");
    }
    for (i, (k, v)) in rows.iter().enumerate() {
        let a = ease_out((since - i as f32 * 0.04) / 0.4);
        ui.horizontal_wrapped(|ui| {
            ui.set_opacity(a);
            ui.add_sized([86.0, 18.0], egui::Label::new(egui::RichText::new(k).size(12.0).color(CYAN)));
            ui.add(egui::Label::new(egui::RichText::new(tidy(v)).size(12.5).color(INK)).wrap());
        });
        ui.add_space(3.0);
    }
    if let Some(p) = t.photos.iter().find_map(|p| p.gps) {
        ui.add_space(6.0);
        ui.hyperlink_to(format!("open the photo's GPS position ({:.4}, {:.4}) on a map", p.0, p.1), format!("https://www.openstreetmap.org/?mlat={}&mlon={}#map=15/{}/{}", p.0, p.1, p.0, p.1));
    }
}

fn timeline(ui: &mut egui::Ui, rep: &crate::analysis::Report, since: f32) {
    let ev = &rep.traces.timeline;
    if ev.is_empty() {
        empty_note(ui, "No dated events.");
        return;
    }
    let n = ev.len();
    for (i, e) in ev.iter().enumerate() {
        let k = ease_out((since - i as f32 * 0.09) / 0.4);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let p = ui.painter();
        let cx = rect.left() + 12.0;
        // The spine draws itself downward.
        if i + 1 < n {
            let grow = ease_out((since - i as f32 * 0.09 - 0.15) / 0.3);
            p.line_segment([pos2(cx, rect.center().y), pos2(cx, rect.center().y + (rect.height()) * grow)], Stroke::new(2.0, FAINT));
        }
        let col = match e.source.as_str() {
            "EXIF" => GREEN,
            "XMP history" | "XMP" => VIOLET,
            "annotation" => AMBER,
            "signature" => CYAN,
            _ => DIM,
        };
        p.circle_filled(pos2(cx, rect.center().y), 5.0 * k + 1.0, fade(col, k));
        let when = if e.zoneless { e.when.format("%Y-%m-%d %H:%M:%S").to_string() + " (no zone)" } else { e.when.format("%Y-%m-%d %H:%M:%S %:z").to_string() };
        p.text(pos2(cx + 18.0 + (1.0 - k) * 20.0, rect.center().y - 9.0), Align2::LEFT_CENTER, when, FontId::proportional(11.5), fade(DIM, k));
        let chars = ((rect.width() - 40.0) / 6.8).max(12.0) as usize;
        p.text(pos2(cx + 18.0 + (1.0 - k) * 20.0, rect.center().y + 9.0), Align2::LEFT_CENTER, clip(&format!("{}  [{}]", e.what, e.source), chars), FontId::proportional(13.0), fade(INK, k));
    }
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Dates are what the software recorded; clocks can be wrong and metadata can be edited.").size(11.5).color(FAINT));
}

// ── Decorations ─────────────────────────────────────────────────────────────────────────────

/// Faint rows of text drifting up, being scraped off and rewritten.
fn manuscript_backdrop(p: &egui::Painter, r: Rect, t: f32, strength: f32) {
    const LINES: &[&str] = &[
        "Source for the leak: the night shift supervisor",
        "%PDF-1.7  4 0 obj << /Type /Page /Contents 8 0 R >>",
        "BT /F1 11 Tf 72 704 Td (withheld) Tj ET",
        "xref 0 18 0000000000 65535 f 0000000015 00000 n",
        "startxref 2873 %%EOF",
        "Amount paid: $2,450,000 in two instalments",
        "0 g 120 702 290 13 re f",
        "<< /Type /Annot /Subtype /Redact /QuadPoints [...] >>",
        "trailer << /Prev 1715 /Root 1 0 R /Info 12 0 R >>",
        "the original is still underneath",
    ];
    let row_h = 26.0;
    let offset = (t * 9.0) % row_h;
    let rows = (r.height() / row_h) as usize + 2;
    for i in 0..rows {
        let y = r.bottom() - i as f32 * row_h - offset;
        let idx = (i + (t * 9.0 / row_h) as usize) % LINES.len();
        let shift = ((i * 37) % 11) as f32 * 31.0;
        let wave = ((t * 0.6 + i as f32 * 0.7).sin() * 0.5 + 0.5) * strength;
        let mid = 1.0 - (1.0 - ((y - r.center().y).abs() / (r.height() * 0.5)).min(1.0)).powi(2) * 0.85;
        let col = fade(Color32::from_rgb(60, 64, 76), (0.12 + 0.22 * wave) * mid);
        let x = r.left() + 30.0 + shift + ((i * 53) % 7) as f32 * 90.0;
        p.text(pos2(x, y), Align2::LEFT_CENTER, LINES[idx], FontId::monospace(14.0), col);
        // An "erasure" shimmer crossing some rows.
        if (i + (t as usize)).is_multiple_of(4) {
            let x = r.left() + ((t * 0.18 + i as f32 * 0.13).fract()) * (r.width() + 400.0) - 200.0;
            p.rect_filled(Rect::from_center_size(pos2(x, y), vec2(180.0, 16.0)), 3, fade(BG, 0.65 * strength));
        }
    }
    // Vignette.
    for k in 0..8 {
        let a = 0.06 * k as f32;
        p.rect_stroke(r.shrink(k as f32 * 18.0), 0, Stroke::new(18.0, fade(BG, 0.5 - a)), StrokeKind::Inside);
    }
}

fn dashed_rect(p: &egui::Painter, r: Rect, _radius: f32, phase: f32, stroke: Stroke) {
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    let (dash, gap) = (9.0, 6.0);
    let mut along = -(phase % (dash + gap));
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b - a).length();
        let dir = (b - a) / len.max(1e-3);
        let mut s = along;
        while s < len {
            let s0 = s.max(0.0);
            let s1 = (s + dash).min(len);
            if s1 > s0 {
                p.line_segment([a + dir * s0, a + dir * s1], stroke);
            }
            s += dash + gap;
        }
        along = s - len;
    }
}

fn page_icon(p: &egui::Painter, c: Pos2, s: f32, col: Color32, t: f32) {
    let r = Rect::from_center_size(c, vec2(s * 1.5, s * 1.9));
    p.rect_stroke(r, 3, Stroke::new(2.0, col), StrokeKind::Middle);
    for i in 0..4 {
        let y = r.top() + 8.0 + i as f32 * 7.0;
        let w = (r.width() - 12.0) * if i == 2 { 0.6 } else { 1.0 };
        if i == 1 {
            let k = (t * 1.5).sin() * 0.5 + 0.5;
            p.rect_filled(Rect::from_min_size(pos2(r.left() + 6.0, y - 2.5), vec2(w, 5.0)), 1, mix(col, AMBER, k));
        } else {
            p.line_segment([pos2(r.left() + 6.0, y), pos2(r.left() + 6.0 + w, y)], Stroke::new(1.5, col));
        }
    }
}

fn spinner(p: &egui::Painter, c: Pos2, now: f64) {
    for i in 0..12 {
        let a = i as f32 / 12.0 * std::f32::consts::TAU + now as f32 * 3.0;
        let k = i as f32 / 12.0;
        p.circle_filled(c + vec2(a.cos(), a.sin()) * 22.0, 3.0, fade(AMBER, k));
    }
}

fn banner(p: &egui::Painter, r: Rect, text: &str, col: Color32) {
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(13.0), col);
    let b = Rect::from_center_size(pos2(r.center().x, r.top() + 24.0), galley.size() + vec2(28.0, 12.0));
    p.rect_filled(b, 14, fade(PANEL, 0.95));
    p.rect_stroke(b, 14, Stroke::new(1.0, col), StrokeKind::Inside);
    p.galley(b.min + vec2(14.0, 6.0), galley, col);
}

pub(super) fn human(n: usize) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / 1024.0 / 1024.0),
    }
}

/// The bundled font has no arrows: use guillemets instead.
fn tidy(s: &str) -> String {
    s.replace('→', "›").replace('←', "‹")
}

pub(super) fn clip(s: &str, n: usize) -> String {
    let s: String = tidy(s).split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n { s } else { format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>()) }
}

fn clip_keep(s: &str, n: usize) -> String {
    let s = &tidy(s);
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(name: &str, rev: usize, page: usize) -> PageView {
        let data = std::fs::read(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        model::page_view(&crate::doc::Pdf::parse(data), rev, page).unwrap()
    }

    #[test]
    fn covered_text_is_lit_and_its_boxes_peel() {
        let v = view("blackbox.pdf", 0, 0);
        let lit: String = v.glyphs.iter().filter(|g| g.lit).map(|g| g.text.as_str()).collect();
        assert!(lit.contains("Jordan Vale") && lit.contains("2,450,000"), "{lit}");
        assert_eq!(v.paints.iter().filter(|p| p.covers).count(), 2);
        assert!(!v.glyphs.iter().any(|g| g.lit && g.text == "r" && g.rect.y0 > 740.0), "the title is not lit");
    }

    #[test]
    fn removed_words_are_found_on_the_old_page() {
        let v = view("incremental.pdf", 0, 0);
        let mut set = HashSet::new();
        let bb = mark_words(&v, "the night shift supervisor, K. Osei", &mut set).expect("found");
        let s: String = { let mut ix: Vec<_> = set.into_iter().collect(); ix.sort(); ix.into_iter().map(|i| v.glyphs[i].text.clone()).collect() };
        assert!(s.replace(' ', "").contains("thenightshiftsupervisor,K.Osei"), "{s}");
        assert!(bb[0] > 100.0 && bb[2] > bb[0]);
    }

    #[test]
    fn scanned_search_layers_are_not_painted() {
        // The hidden fixture's invisible line is reported (lit); nothing invisible is unlit there.
        let v = view("hidden.pdf", 0, 0);
        assert!(v.glyphs.iter().filter(|g| g.invisible).all(|g| g.lit));
        assert!(v.page.w() > 600.0 && v.extent.y1 > 1400.0, "off-page text widens the extent");
    }

    #[test]
    fn the_reel_only_names_what_means_something() {
        let p = crate::doc::Pdf::parse(std::fs::read(format!("{}/tests/fixtures/sealed.pdf", env!("CARGO_MANIFEST_DIR"))).unwrap());
        let rep = crate::analysis::analyse(&p, std::path::Path::new("sealed.pdf"));
        let mut s = rep.oracle.slots[0].clone();
        let mine = crate::oracle::fit(&s, &[("Kwame Osei".into(), "your list".into()), ("Ama Owusu".into(), "your list".into())], 12).0;
        let c = reel_choices(&mine, &s);
        assert_eq!(c[0].text, "Kwame Osei");
        assert!(!c.iter().any(|f| f.text == "Ama Owusu"));
        // When thousands fit, only your own names are offered.
        s.matched = 5000;
        assert!(reel_choices(&[], &s).is_empty());
        assert_eq!(reel_choices(&mine, &s).len(), 1);
    }
}
