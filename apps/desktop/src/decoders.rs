//! The "Décodeurs" tab of the SDR space: FT8 / FT4 (list and map), RTTY, Morse, SSTV.

use crate::geo::{self, MapView};
use crate::{pill, App, AMBER, DIM, SURFACE_HIGH};
use eframe::egui::{self, Color32, ColorImage, Pos2, RichText, Sense, TextureHandle, TextureOptions, Vec2};
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy, Default)]
pub enum DecTab {
    #[default]
    Ft8,
    Rtty,
    Morse,
    Sstv,
}

/// The decoders' latest state, polled while the tab is open
pub struct Decoders {
    pub tab: DecTab,
    ft8: Value,
    rtty: Value,
    cw: Value,
    sstv: Value,
    sstv_tex: Option<TextureHandle>,
    sstv_key: (u64, u64),
    at: Instant,
    ft8_map: MapView,
    /// FT8: the map instead of the list
    ft8_on_map: bool,
}

impl Default for Decoders {
    fn default() -> Self {
        Decoders {
            tab: DecTab::Ft8,
            ft8: Value::Null,
            rtty: Value::Null,
            cw: Value::Null,
            sstv: Value::Null,
            sstv_tex: None,
            sstv_key: (u64::MAX, u64::MAX),
            at: Instant::now() - Duration::from_secs(5),
            ft8_map: MapView { center: (46.0, 5.0), km_per_px: 8.0, placed: false },
            ft8_on_map: false,
        }
    }
}

const FT8_BANDS: [(&str, f64); 12] = [
    ("160 m", 1_840e3), ("80 m", 3_573e3), ("60 m", 5_357e3), ("40 m", 7_074e3), ("30 m", 10_136e3), ("20 m", 14_074e3),
    ("17 m", 18_100e3), ("15 m", 21_074e3), ("12 m", 24_915e3), ("10 m", 28_074e3), ("6 m", 50_323e3), ("2 m", 144_174e3),
];
const RTTY_PRESETS: [(&str, f64, f64); 4] = [("Radioamateur", 45.45, 170.0), ("Météo (DWD)", 50.0, 450.0), ("75 Bd", 75.0, 170.0), ("Marine 850", 50.0, 850.0)];
const USB: i32 = 4;
const CW: i32 = 5;

fn num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 { format!("{}", v.round() as i64) } else { format!("{v:.2}").replace('.', ",") }
}

/// A locator in an FT8 message ("CQ F4ABC JN18", "F4ABC DL1XY JO62"), not RR73
fn grid_in(msg: &str) -> Option<String> {
    msg.split_whitespace().skip(2).find(|t| {
        let b = t.as_bytes();
        *t != "RR73" && b.len() == 4 && b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && b[0] <= b'R' && b[1] <= b'R' && b[2].is_ascii_digit() && b[3].is_ascii_digit()
    }).map(String::from)
}

impl App {
    /// Polls the open decoder (twice a second)
    pub(crate) fn poll_decoders(&mut self, ctx: &egui::Context) {
        if self.dec.at.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.dec.at = Instant::now();
        let parse = |s: String| serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
        match self.dec.tab {
            DecTab::Ft8 => self.dec.ft8 = parse(self.svc.ft8_json()),
            DecTab::Rtty => self.dec.rtty = parse(self.svc.rtty_json()),
            DecTab::Morse => self.dec.cw = parse(self.svc.cw_json()),
            DecTab::Sstv => {
                self.dec.sstv = parse(self.svc.sstv_json());
                let s = &self.dec.sstv;
                // The picture coming in, else the last one finished
                let which = if s["receiving"].as_bool().unwrap_or(false) { 0 } else { 1 };
                let key = (s["version"].as_u64().unwrap_or(0), s["finished"].as_u64().unwrap_or(0) * 2 + which as u64);
                if key != self.dec.sstv_key {
                    self.dec.sstv_key = key;
                    let px = self.svc.sstv_image(which);
                    let (w, h) = (px.first().copied().unwrap_or(0) as usize, px.get(1).copied().unwrap_or(0) as usize);
                    self.dec.sstv_tex = (w > 0 && h > 0 && px.len() >= 2 + w * h).then(|| {
                        let pixels = px[2..2 + w * h].iter().map(|&c| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).collect();
                        ctx.load_texture("sstv", ColorImage { size: [w, h], pixels }, TextureOptions::LINEAR)
                    });
                }
            }
        }
    }

    pub(crate) fn decoders_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        ui.horizontal(|ui| {
            for (t, name) in [(DecTab::Ft8, "FT8 / FT4"), (DecTab::Rtty, "RTTY"), (DecTab::Morse, "Morse"), (DecTab::Sstv, "SSTV")] {
                if pill(ui, self.dec.tab == t, name).clicked() {
                    self.dec.tab = t;
                    self.dec.at = Instant::now() - Duration::from_secs(5);
                }
            }
            if self.dec.tab == DecTab::Ft8 {
                ui.add_space(10.0);
                if pill(ui, !self.dec.ft8_on_map, "Liste").clicked() {
                    self.dec.ft8_on_map = false;
                }
                if pill(ui, self.dec.ft8_on_map, "Carte").clicked() {
                    self.dec.ft8_on_map = true;
                }
            }
        });
        ui.add_space(6.0);
        match self.dec.tab {
            DecTab::Ft8 => self.ft8_tab(ui, st),
            DecTab::Rtty => self.rtty_tab(ui, st),
            DecTab::Morse => self.morse_tab(ui, st),
            DecTab::Sstv => self.sstv_tab(ui),
        }
    }

    // ------------------------------------------------------------------ FT8

    fn ft8_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let f = self.dec.ft8.clone();
        let on = f["enabled"].as_bool().unwrap_or(false);
        ui.horizontal(|ui| {
            let mut e = on;
            if ui.checkbox(&mut e, RichText::new("Décoder FT8 / FT4").strong()).changed() {
                self.svc.ft8_set("enabled", if e { 1.0 } else { 0.0 });
                if e && st[6] as i32 != USB {
                    self.svc.set_mode(USB);
                }
                self.dec.at = Instant::now() - Duration::from_secs(5);
            }
            for (k, name) in [("ft8", "FT8"), ("ft4", "FT4")] {
                let mut p = f[k]["processing"].as_bool().unwrap_or(true);
                if ui.checkbox(&mut p, name).changed() {
                    self.svc.ft8_set(k, if p { 1.0 } else { 0.0 });
                }
            }
            // The bands in a menu: their buttons took the room of the list and the map
            let here = FT8_BANDS.iter().find(|b| (st[0] - b.1).abs() < 1_000.0).map(|b| b.0).unwrap_or("Bande…");
            egui::ComboBox::from_id_salt("ft8_band").selected_text(here).show_ui(ui, |ui| {
                for (band, hz) in FT8_BANDS {
                    if ui.selectable_label((st[0] - hz).abs() < 1_000.0, format!("{band} · {:.3} MHz", hz / 1e6)).clicked() {
                        self.svc.set_mode(USB);
                        self.svc.tune(hz);
                    }
                }
            });
            if ui.button("Effacer").clicked() {
                self.svc.ft8_set("clear", 1.0);
            }
        });
        let n8 = f["ft8"]["lastDecodeCount"].as_u64().unwrap_or(0);
        let status = if !on {
            "Arrêté : coche la case, puis choisis une bande (le décodage suit les créneaux de 15 s)".to_string()
        } else if !f["ft8"]["onFrequency"].as_bool().unwrap_or(false) && !f["ft4"]["onFrequency"].as_bool().unwrap_or(false) {
            "Pas sur une fréquence FT8 / FT4 : choisis une bande".to_string()
        } else {
            format!("{n8} message(s) au dernier créneau FT8 · {} au dernier FT4", f["ft4"]["lastDecodeCount"].as_u64().unwrap_or(0))
        };
        ui.add(egui::Label::new(RichText::new(status).color(DIM)).wrap());
        let results: Vec<Value> = f["results"].as_array().cloned().unwrap_or_default();
        if !self.dec.ft8_on_map {
            egui::ScrollArea::vertical().id_salt("ft8_list").auto_shrink([false, false]).show(ui, |ui| {
                egui::Grid::new("ft8").num_columns(6).spacing([14.0, 4.0]).striped(true).show(ui, |ui| {
                    for h in ["UTC", "dB", "Hz", "Message", "km", "Pays"] {
                        ui.label(RichText::new(h).color(DIM));
                    }
                    ui.end_row();
                    for r in results.iter().rev().take(300) {
                        // End of the slot, ms since the epoch (UTC)
                        let t = r["time"].as_i64().unwrap_or(0) / 1000;
                        let msg = r["message"].as_str().unwrap_or("");
                        let cq = msg.starts_with("CQ");
                        ui.label(RichText::new(format!("{:02}:{:02}:{:02}", (t / 3600) % 24, (t / 60) % 60, t % 60)).monospace().color(DIM));
                        ui.label(RichText::new(format!("{:+.0}", r["snr"].as_f64().unwrap_or(0.0))).monospace());
                        ui.label(RichText::new(r["audioHz"].as_i64().unwrap_or(0).to_string()).monospace().color(DIM));
                        ui.label(RichText::new(msg).monospace().color(if cq { AMBER } else { Color32::from_gray(225) }));
                        let km = r["distanceKm"].as_f64().unwrap_or(0.0);
                        ui.label(RichText::new(if km > 0.0 { format!("{km:.0}") } else { String::new() }).monospace().color(DIM));
                        ui.label(RichText::new(r["country"].as_str().unwrap_or("")).color(DIM));
                        ui.end_row();
                    }
                });
            });
        } else {
            // Map: the stations that sent their locator, home at the operator's
            self.locator_field(ui);
            let rect = ui.available_rect_before_wrap();
            ui.allocate_rect(rect, Sense::hover());
            if !self.dec.ft8_map.placed {
                if let Some(h) = self.home {
                    self.dec.ft8_map = MapView { center: h, km_per_px: 4_000.0 / rect.height().max(100.0) as f64, placed: true };
                }
            }
            self.dec.ft8_map.interact(ui, rect, "ft8_map");
            let painter = ui.painter_at(rect);
            self.dec.ft8_map.draw_base(&painter, rect, self.home, &[1_000.0, 3_000.0]);
            let mut seen = std::collections::HashSet::new();
            for r in results.iter().rev() {
                let call = r["call"].as_str().unwrap_or("");
                let Some(g) = grid_in(r["message"].as_str().unwrap_or("")) else { continue };
                if call.is_empty() || !seen.insert(call.to_string()) {
                    continue;
                }
                let Some(p) = geo::locator(&g) else { continue };
                let at: Pos2 = self.dec.ft8_map.to_screen(rect, p);
                if !rect.contains(at) {
                    continue;
                }
                let cq = r["message"].as_str().unwrap_or("").starts_with("CQ");
                painter.circle_filled(at, 4.0, if cq { AMBER } else { Color32::from_rgb(120, 190, 255) });
                painter.text(at + Vec2::new(6.0, -6.0), egui::Align2::LEFT_BOTTOM, call, egui::FontId::proportional(11.0), Color32::from_gray(210));
            }
        }
    }

    // ------------------------------------------------------------------ RTTY

    fn rtty_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let r = self.dec.rtty.clone();
        let on = r["enabled"].as_bool().unwrap_or(false);
        let ssb = matches!(r["mode"].as_str(), Some("Usb") | Some("Lsb"));
        let mut changed = false;
        ui.horizontal(|ui| {
            let mut e = on;
            if ui.checkbox(&mut e, RichText::new("Décoder le RTTY").strong()).changed() {
                self.svc.rtty_set("enabled", if e { 1.0 } else { 0.0 });
                if e && !matches!(st[6] as i32, 4 | 6) {
                    self.svc.set_mode(USB);
                }
                changed = true;
            }
            let status = if !on {
                "Arrêté".to_string()
            } else if !ssb {
                "Passe en USB ou LSB : le décodeur lit le son".to_string()
            } else if r["open"].as_bool().unwrap_or(false) {
                format!("Signal RTTY · polarité {}{}", if r["reversed"].as_bool().unwrap_or(false) { "inversée" } else { "normale" }, if r["polarity"].as_i64() == Some(-1) { " (auto)" } else { "" })
            } else {
                format!("En écoute · tonalités {:.0} % du son", r["tones"].as_f64().unwrap_or(0.0) * 100.0)
            };
            ui.label(RichText::new(status).color(if on && r["open"].as_bool().unwrap_or(false) { AMBER } else { DIM }));
            if ui.button("Effacer").clicked() {
                self.svc.rtty_set("clear", 1.0);
                changed = true;
            }
        });
        if !on {
            ui.label(RichText::new("Téléscripteur : radioamateurs (45,45 bauds, 170 Hz), bulletins météo du DWD (50 bauds, 450 Hz, 4583, 7646, 10100,8 kHz)… En USB, accorde pour que les deux tonalités encadrent le centre réglé (2210 Hz : pour le DWD sur 10100,8 kHz, cadran à 10098,59 kHz).").color(DIM));
        } else {
            egui::Frame::default().fill(SURFACE_HIGH).corner_radius(12.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("rtty_text").max_height(180.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                    let t = r["text"].as_str().unwrap_or("");
                    ui.label(RichText::new(if t.is_empty() { "En attente de texte…" } else { t }).monospace().color(if t.is_empty() { DIM } else { Color32::from_gray(230) }));
                });
            });
        }
        ui.horizontal_wrapped(|ui| {
            for (name, baud, shift) in RTTY_PRESETS {
                let sel = (r["baud"].as_f64().unwrap_or(0.0) - baud).abs() < 0.01 && (r["shift"].as_f64().unwrap_or(0.0) - shift).abs() < 1.0;
                if pill(ui, sel, &format!("{name} · {} Bd / {} Hz", num(baud), num(shift))).clicked() {
                    self.svc.rtty_set("baud", baud);
                    self.svc.rtty_set("shift", shift);
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Bauds").color(DIM));
            for b in [45.45, 50.0, 75.0, 100.0] {
                if pill(ui, (r["baud"].as_f64().unwrap_or(0.0) - b).abs() < 0.01, &num(b)).clicked() {
                    self.svc.rtty_set("baud", b);
                    changed = true;
                }
            }
            ui.add_space(12.0);
            ui.label(RichText::new("Écart").color(DIM));
            for s in [170.0, 425.0, 450.0, 850.0] {
                if pill(ui, (r["shift"].as_f64().unwrap_or(0.0) - s).abs() < 1.0, &num(s)).clicked() {
                    self.svc.rtty_set("shift", s);
                    changed = true;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Centre des tonalités").color(DIM));
            let mut c = r["center"].as_f64().unwrap_or(2210.0) as f32;
            if ui.add(egui::Slider::new(&mut c, 500.0..=2800.0).step_by(10.0).suffix(" Hz")).drag_stopped() {
                self.svc.rtty_set("center", c as f64);
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Polarité").color(DIM));
            for (v, l) in [(-1, "Automatique"), (0, "Normale"), (1, "Inversée")] {
                if pill(ui, r["polarity"].as_i64() == Some(v), l).clicked() {
                    self.svc.rtty_set("rev", v as f64);
                    changed = true;
                }
            }
            let mut ita2 = r["ita2"].as_bool().unwrap_or(false);
            if ui.checkbox(&mut ita2, "Chiffres ITA2").changed() {
                self.svc.rtty_set("ita2", if ita2 { 1.0 } else { 0.0 });
                changed = true;
            }
            let mut sql = r["squelch"].as_bool().unwrap_or(true);
            if ui.checkbox(&mut sql, "Squelch").changed() {
                self.svc.rtty_set("sql", if sql { 1.0 } else { 0.0 });
                changed = true;
            }
        });
        if changed {
            self.dec.at = Instant::now() - Duration::from_secs(5);
        }
    }

    // ------------------------------------------------------------------ Morse

    fn morse_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let c = self.dec.cw.clone();
        let on = c["enabled"].as_bool().unwrap_or(false);
        ui.horizontal(|ui| {
            let mut e = on;
            if ui.add_enabled(c["ready"].as_bool().unwrap_or(true), egui::Checkbox::new(&mut e, RichText::new("Décoder le morse").strong())).changed() {
                self.svc.cw_set("enabled", if e { 1.0 } else { 0.0 });
                self.dec.at = Instant::now() - Duration::from_secs(5);
            }
            let status = if !on {
                "Arrêté".to_string()
            } else if !c["inBand"].as_bool().unwrap_or(false) {
                "Pas de portion CW radioamateur dans la vue".to_string()
            } else {
                format!("Bande {} · {:.1} – {:.1} kHz · {} signal(s)", c["band"].as_str().unwrap_or("?"), c["lo"].as_f64().unwrap_or(0.0) / 1e3, c["hi"].as_f64().unwrap_or(0.0) / 1e3, c["channels"].as_u64().unwrap_or(0))
            };
            ui.label(RichText::new(status).color(DIM));
        });
        if !on {
            ui.label(RichText::new("Décode tous les signaux morse de la portion CW d'une bande radioamateur (40 m, 20 m…), et la fréquence accordée en mode CW.").color(DIM));
            return;
        }
        egui::Frame::default().fill(SURFACE_HIGH).corner_radius(12.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Fréquence accordée").color(AMBER));
            let focus = c["focus"]["text"].as_str().unwrap_or("");
            let t = if st[6] as i32 != CW { "Passe en mode CW pour décoder la fréquence accordée." } else if focus.is_empty() { "En écoute…" } else { focus };
            ui.label(RichText::new(t).monospace());
        });
        egui::ScrollArea::vertical().id_salt("cw_lines").auto_shrink([false, false]).show(ui, |ui| {
            for l in c["lines"].as_array().cloned().unwrap_or_default() {
                let f = l["f"].as_f64().unwrap_or(0.0);
                let text: String = l["text"].as_str().unwrap_or("").chars().rev().take(70).collect::<Vec<_>>().into_iter().rev().collect();
                let row = format!("{:>9.1}  {text}", f / 1e3);
                if ui.add(egui::Label::new(RichText::new(row).monospace()).sense(Sense::click())).on_hover_text("Écouter (mode CW)").clicked() {
                    self.svc.set_mode(CW);
                    self.svc.tune(f);
                }
            }
        });
    }

    // ------------------------------------------------------------------ SSTV

    fn sstv_tab(&mut self, ui: &mut egui::Ui) {
        let s = self.dec.sstv.clone();
        let on = s["enabled"].as_bool().unwrap_or(false);
        ui.horizontal(|ui| {
            let mut e = on;
            if ui.checkbox(&mut e, RichText::new("Décoder la SSTV").strong()).changed() {
                self.svc.sstv_set("enabled", if e { 1.0 } else { 0.0 });
                self.dec.at = Instant::now() - Duration::from_secs(5);
            }
            let rx = s["receiving"].as_bool().unwrap_or(false);
            let status = if !on {
                "Arrêté (14 230 kHz USB pour la SSTV radioamateur)".to_string()
            } else if rx {
                format!("Réception {} · ligne {} / {} · dérive {:+.0} ppm", s["mode"].as_str().unwrap_or(""), s["line"].as_u64().unwrap_or(0), s["height"].as_u64().unwrap_or(0), s["slantPpm"].as_f64().unwrap_or(0.0))
            } else if s["finished"].as_u64().unwrap_or(0) > 0 {
                format!("En attente · dernière image : {}", s["finishedMode"].as_str().unwrap_or(""))
            } else {
                "En attente d'un signal de début (VIS)".to_string()
            };
            ui.label(RichText::new(status).color(if rx { AMBER } else { DIM }));
        });
        if on {
            ui.horizontal(|ui| {
                let modes: Vec<String> = s["modes"].as_array().map(|a| a.iter().filter_map(|m| m.as_str().map(String::from)).collect()).unwrap_or_default();
                egui::ComboBox::from_id_salt("sstv_mode").selected_text("Démarrer à la main…").show_ui(ui, |ui| {
                    for (i, m) in modes.iter().enumerate() {
                        if ui.selectable_label(false, m).clicked() {
                            self.svc.sstv_set("start", i as f64);
                        }
                    }
                });
                if ui.button("Terminer l'image").clicked() {
                    self.svc.sstv_set("stop", 1.0);
                }
            });
        }
        if let Some(t) = &self.dec.sstv_tex {
            let sz = t.size_vec2();
            let w = ui.available_width().min(ui.available_height() * sz.x / sz.y.max(1.0));
            ui.image((t.id(), Vec2::new(w, w * sz.y / sz.x.max(1.0))));
        }
    }
}
