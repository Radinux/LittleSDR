//! The settings (the gear at the top left) and the signal meter next to it: waterfall
//! palette, display range, the engine's spectrum, the operator's locator, versions.

use crate::{neu, App, AMBER, DIM, SURFACE, SURFACE_HIGH};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::{json, Value};

/// Waterfall palettes: name, colour stops from the weakest to the strongest
pub const PALETTES: [(&str, &[[u8; 3]]); 8] = [
    ("Turbo", &[]),
    ("Viridis", &[[68, 1, 84], [59, 82, 139], [33, 145, 140], [94, 201, 98], [253, 231, 37]]),
    ("Inferno", &[[0, 0, 4], [87, 16, 110], [188, 55, 84], [249, 142, 9], [252, 255, 164]]),
    ("Magma", &[[0, 0, 4], [81, 18, 124], [183, 55, 121], [252, 137, 97], [252, 253, 191]]),
    ("Classique", &[[0, 0, 32], [0, 60, 255], [0, 230, 255], [255, 255, 0], [255, 40, 0]]),
    ("Gris", &[[0, 0, 0], [255, 255, 255]]),
    ("Océan", &[[2, 10, 30], [10, 60, 120], [40, 140, 180], [140, 220, 230], [240, 255, 255]]),
    ("Feu", &[[0, 0, 0], [120, 10, 0], [230, 90, 10], [255, 200, 60], [255, 255, 220]]),
];

/// A level (0..1) in a palette
pub fn palette(index: usize, x: f32) -> Color32 {
    let x = x.clamp(0.0, 1.0);
    let stops = PALETTES.get(index).map(|p| p.1).unwrap_or(&[]);
    if stops.len() < 2 {
        return crate::turbo(x);
    }
    let f = x * (stops.len() - 1) as f32;
    let i = (f.floor() as usize).min(stops.len() - 2);
    let t = f - i as f32;
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
    let (a, b) = (stops[i], stops[i + 1]);
    Color32::from_rgb(m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2]))
}

/// What the desktop app keeps between runs (the engine keeps its own options)
pub fn load(root: &str) -> Value {
    std::fs::read_to_string(format!("{root}/desktop_settings.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

impl App {
    pub(crate) fn save_settings(&self) {
        let v = json!({"palette": self.palette, "dbMin": self.db_min, "dbMax": self.db_max});
        let _ = std::fs::create_dir_all(&self.root);
        let _ = std::fs::write(format!("{}/desktop_settings.json", self.root), v.to_string());
    }

    /// The title strip's left: the settings gear in the corner, the signal meter (RSSI) against
    /// the notch's left side
    pub(crate) fn top_left(&mut self, ui: &mut egui::Ui, strip: Rect, st: &[f64; 12]) {
        let gear_box = Rect::from_min_size(Pos2::new(strip.left() + 16.0, strip.top() + 8.0), Vec2::new(44.0, 34.0));
        ui.painter().rect_filled(gear_box, 17.0, SURFACE);
        // The gear
        let g = Rect::from_center_size(gear_box.center(), Vec2::new(36.0, 28.0));
        let r = ui.interact(g, ui.id().with("gear"), Sense::click()).on_hover_text("Réglages");
        let p = ui.painter();
        if r.hovered() || self.settings_open {
            p.rect_filled(g, 14.0, SURFACE_HIGH);
        }
        let c = g.center();
        let col = if self.settings_open { AMBER } else { Color32::from_gray(if r.hovered() { 240 } else { 200 }) };
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::TAU / 8.0;
            let d = Vec2::new(a.cos(), a.sin());
            p.line_segment([c + d * 5.0, c + d * 8.5], Stroke::new(2.6_f32, col));
        }
        p.circle_stroke(c, 5.5, Stroke::new(2.0_f32, col));
        p.circle_filled(c, 2.0, col);
        if r.clicked() {
            self.settings_open = !self.settings_open;
        }
        // The signal, against the notch (same width rule as the notch): ten bars, then the level
        let notch_w = crate::notch_width(strip.width());
        let right = strip.center().x - notch_w / 2.0 - 10.0;
        let width = (right - gear_box.right() - 10.0).min(170.0);
        if width < 100.0 {
            return;
        }
        let rect = Rect::from_min_max(Pos2::new(right - width, gear_box.top()), Pos2::new(right, gear_box.bottom()));
        let p = ui.painter();
        p.rect_filled(rect, 17.0, SURFACE);
        let playing = st[7] != 0.0;
        let db = st[5] as f32;
        let lit = if playing { (((db + 120.0) / 90.0) * 10.0).clamp(0.0, 10.0) as usize } else { 0 };
        let bx = rect.left() + 14.0;
        for i in 0..10 {
            let h = 6.0 + i as f32 * 1.4;
            let x = bx + i as f32 * 9.0;
            let bar = Rect::from_min_max(Pos2::new(x, rect.center().y + 8.0 - h), Pos2::new(x + 6.0, rect.center().y + 8.0));
            let on = i < lit;
            let tone = if i >= 8 { Color32::from_rgb(240, 120, 90) } else { AMBER };
            p.rect_filled(bar, 1.5, if on { tone } else { Color32::from_gray(58) });
        }
        let txt = if playing { format!("{db:.0} dB") } else { "—".into() };
        p.text(Pos2::new(rect.right() - 14.0, rect.center().y), egui::Align2::RIGHT_CENTER, txt, egui::FontId::proportional(14.0), if playing { Color32::from_gray(225) } else { DIM });
        ui.interact(rect, ui.id().with("rssi"), Sense::hover())
            .on_hover_text("Niveau du signal dans le canal accordé (dB, non étalonné)");
    }

    /// The settings window, by subject
    pub(crate) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        let mut changed = false;
        egui::Window::new(RichText::new("Réglages").size(20.0).strong())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::LEFT_TOP, Vec2::new(24.0, 56.0))
            .default_width(420.0)
            .frame(egui::Frame::default().fill(SURFACE).stroke(Stroke::new(1.0_f32, crate::OUTLINE)).corner_radius(22.0).inner_margin(20.0))
            .show(ctx, |ui| {
                ui.spacing_mut().slider_width = 260.0;
                egui::ScrollArea::vertical().max_height(ctx.screen_rect().height() - 140.0).show(ui, |ui| {
                    // Display
                    ui.label(RichText::new("Affichage").strong().color(AMBER));
                    ui.label(RichText::new("Palette du waterfall").color(DIM));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        for (i, (name, _)) in PALETTES.iter().enumerate() {
                            let on = self.palette == i;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(116.0, 44.0), Sense::click());
                            if on {
                                neu::sunk(ui.painter(), rect, 12.0, SURFACE);
                            } else {
                                neu::raised(ui.painter(), rect, 12.0, SURFACE);
                            }
                            let bar = Rect::from_min_size(rect.min + Vec2::new(10.0, 8.0), Vec2::new(rect.width() - 20.0, 10.0));
                            let n = 24;
                            for k in 0..n {
                                let x0 = bar.left() + bar.width() * k as f32 / n as f32;
                                let seg = Rect::from_min_max(Pos2::new(x0, bar.top()), Pos2::new(x0 + bar.width() / n as f32 + 0.5, bar.bottom()));
                                ui.painter().rect_filled(seg, 0.0, palette(i, k as f32 / (n - 1) as f32));
                            }
                            ui.painter().text(Pos2::new(rect.center().x, rect.bottom() - 11.0), egui::Align2::CENTER_CENTER, *name, egui::FontId::proportional(12.5), if on { AMBER } else { Color32::from_gray(220) });
                            if resp.clicked() {
                                self.palette = i;
                                self.wf_key = (0, 0, 0, 0); // redrawn in the new colours
                                changed = true;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Plage d'affichage (bas et haut de l'échelle)").color(DIM));
                    ui.horizontal(|ui| {
                        changed |= ui.add(egui::DragValue::new(&mut self.db_min).range(-160.0..=self.db_max - 10.0).speed(1.0).suffix(" dB")).changed();
                        ui.label("à");
                        changed |= ui.add(egui::DragValue::new(&mut self.db_max).range(self.db_min + 10.0..=20.0).speed(1.0).suffix(" dB")).changed();
                        if ui.button("Par défaut").clicked() {
                            self.db_min = -110.0;
                            self.db_max = -30.0;
                            changed = true;
                        }
                    });

                    // The engine's spectrum
                    ui.add_space(14.0);
                    ui.label(RichText::new("Spectre (LittleSDR Engine)").strong().color(AMBER));
                    let o: Value = serde_json::from_str(&self.svc.options_json()).unwrap_or(Value::Null);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Points de FFT").color(DIM));
                        let cur = o["fft"]["size"].as_f64().unwrap_or(4096.0) as i64;
                        for n in [1024, 2048, 4096, 8192, 16384] {
                            if crate::pill(ui, cur == n, &n.to_string()).clicked() {
                                self.svc.set_option("fft.size", n as f64);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Images par seconde").color(DIM));
                        let mut rate = o["fft"]["rate"].as_f64().unwrap_or(25.0) as f32;
                        if ui.add(egui::Slider::new(&mut rate, 5.0..=60.0).step_by(1.0)).drag_stopped() {
                            self.svc.set_option("fft.rate", rate as f64);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Lissage de la courbe").color(DIM));
                        let mut sm = o["fft"]["smoothing"].as_f64().unwrap_or(0.4) as f32;
                        if ui.add(egui::Slider::new(&mut sm, 0.0..=0.9).step_by(0.05)).drag_stopped() {
                            self.svc.set_option("fft.smoothing", sm as f64);
                        }
                    });

                    // Operator
                    ui.add_space(14.0);
                    ui.label(RichText::new("Opérateur").strong().color(AMBER));
                    self.locator_field(ui);

                    // About
                    ui.add_space(14.0);
                    ui.label(RichText::new("À propos").strong().color(AMBER));
                    let info: Value = serde_json::from_str(&littlesdr::info_json()).unwrap_or(Value::Null);
                    ui.label(format!("LittleSDR {} pour Linux", env!("LITTLESDR_APP_VERSION")));
                    ui.label(RichText::new(format!("LittleSDR Engine {}{}", info["version"].as_str().unwrap_or("?"), info["commit"].as_str().filter(|c| !c.is_empty()).map(|c| format!(" · {c}")).unwrap_or_default())).color(DIM));
                    if ui.button("Revoir l'écran de bienvenue").clicked() {
                        self.welcome = Some(crate::welcome::Welcome::new());
                        self.settings_open = false;
                    }
                });
            });
        if !open {
            self.settings_open = false;
        }
        if changed {
            self.save_settings();
        }
    }
}
