//! The FM, ADS-B and VOR spaces, and the M17 card, as in the Android app.

use crate::geo::{self, MapView};
use crate::{card, App, AMBER, DIM, ON_CONTAINER, PRIMARY_CONTAINER, SURFACE, SURFACE_HIGH};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

pub const FM_LO: f64 = 87.5e6;
pub const FM_HI: f64 = 108.0e6;
pub const ADSB_HZ: f64 = 1_090e6;

fn mhz1(hz: f64) -> String {
    format!("{:.1}", hz / 1e6).replace('.', ",")
}

/// Seek or band scan, one step per poll
enum FmJob {
    Seek { dir: i32, left: u32, next: Instant },
    Scan { hw: bool, back: f64, found: BTreeSet<i64>, next: Instant, t0: Instant },
}

/// The FM space: stations found (frequency, RDS name once heard), seek / scan
#[derive(Default)]
pub struct Fm {
    pub stations: Vec<(f64, Option<String>)>,
    job: Option<FmJob>,
    last_ps: String,
    pub progress: Option<f32>,
    pub last_freq: Option<f64>,
}

impl Fm {
    pub fn load(root: &str) -> Fm {
        let v: Value = std::fs::read_to_string(format!("{root}/desktop_fm.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let stations = v["stations"]
            .as_array()
            .map(|a| a.iter().filter_map(|s| Some((s.get(0)?.as_f64()?, s.get(1).and_then(|n| n.as_str()).map(String::from)))).collect())
            .unwrap_or_default();
        Fm { stations, last_freq: v["freq"].as_f64(), ..Default::default() }
    }
    fn save(&self, root: &str) {
        let v = json!({"stations": self.stations.iter().map(|(f, n)| json!([f, n])).collect::<Vec<_>>(), "freq": self.last_freq});
        let _ = std::fs::create_dir_all(root);
        let _ = std::fs::write(format!("{root}/desktop_fm.json"), v.to_string());
    }
}

impl App {
    // ------------------------------------------------------------------ FM

    /// Every poll in the FM space: stations standing out join the list, the RDS name heard
    /// twice running names the tuned one, seek / scan advance
    pub(crate) fn fm_watch(&mut self, st: &[f64; 12]) {
        let f = st[0];
        if (FM_LO..=FM_HI).contains(&f) && self.fm.last_freq != Some(f) {
            self.fm.last_freq = Some(f);
            self.fm.save(&self.root);
        }
        self.fm_job(st);
        if self.fm.job.is_some() || st[7] == 0.0 {
            return;
        }
        let mut changed = false;
        for (hz, _) in self.svc.fm_stations() {
            if !self.fm.stations.iter().any(|s| (s.0 - hz).abs() < 50e3) {
                self.fm.stations.push((hz, None));
                changed = true;
            }
        }
        let ps = self.rds["ps"].as_str().unwrap_or("").trim().to_string();
        if !ps.is_empty() && ps == self.fm.last_ps {
            let ch = (f / 100e3).round() * 100e3;
            match self.fm.stations.iter_mut().find(|s| (s.0 - ch).abs() < 50e3) {
                Some(s) if s.1.as_deref() != Some(ps.as_str()) => {
                    s.1 = Some(ps.clone());
                    changed = true;
                }
                Some(_) => {}
                None => {
                    self.fm.stations.push((ch, Some(ps.clone())));
                    changed = true;
                }
            }
        }
        self.fm.last_ps = ps;
        if changed {
            self.fm.stations.sort_by(|a, b| a.0.total_cmp(&b.0));
            self.fm.save(&self.root);
        }
    }

    fn fm_job(&mut self, st: &[f64; 12]) {
        let now = Instant::now();
        match &mut self.fm.job {
            None => {}
            Some(FmJob::Seek { dir, left, next }) => {
                if now < *next {
                    return;
                }
                let (dir, here) = (*dir, st[0]);
                let seen: Vec<f64> = self.svc.fm_stations().into_iter().map(|s| s.0).collect();
                let hit = if dir > 0 { seen.iter().copied().filter(|&h| h > here + 50e3).reduce(f64::min) } else { seen.iter().copied().filter(|&h| h < here - 50e3).reduce(f64::max) };
                if let Some(h) = hit {
                    self.svc.tune(h);
                    self.fm.job = None;
                    return;
                }
                if *left == 0 {
                    self.fm.job = None;
                    return;
                }
                *left -= 1;
                // Nothing further in view: the next page of the band, round at its ends
                let edge = st[1] + dir as f64 * st[2] * 0.45;
                let mut t = ((edge + dir as f64 * 100e3) / 100e3).round() * 100e3;
                if t > FM_HI {
                    t = FM_LO;
                }
                if t < FM_LO {
                    t = FM_HI;
                }
                self.svc.tune(t);
                *next = now + Duration::from_millis(700);
            }
            Some(FmJob::Scan { hw, back, found, next, t0 }) => {
                if now < *next {
                    return;
                }
                if *hw {
                    // The tuner scans the band itself (TEF6686)
                    if self.svc.band_scanning() && t0.elapsed() < Duration::from_secs(20) {
                        self.fm.progress = Some((t0.elapsed().as_secs_f32() / 5.0).min(0.95));
                        *next = now + Duration::from_millis(200);
                        return;
                    }
                    for (hz, _) in self.svc.fm_stations() {
                        found.insert((hz / 100e3).round() as i64);
                    }
                } else {
                    for (hz, _) in self.svc.fm_stations() {
                        found.insert((hz / 100e3).round() as i64);
                    }
                    let top = st[1] + st[2] * 0.45;
                    self.fm.progress = Some((((top - FM_LO) / (FM_HI - FM_LO)) as f32).clamp(0.0, 1.0));
                    if top < FM_HI && st[2] > 0.0 {
                        self.svc.tune((top + 100e3).min(FM_HI));
                        *next = now + Duration::from_millis(700);
                        return;
                    }
                }
                let (back, found) = (*back, std::mem::take(found));
                self.fm.job = None;
                self.fm.progress = None;
                if !found.is_empty() {
                    let names: Vec<(i64, Option<String>)> = self.fm.stations.iter().map(|s| ((s.0 / 100e3).round() as i64, s.1.clone())).collect();
                    self.fm.stations = found.into_iter().map(|k| (k as f64 * 100e3, names.iter().find(|n| n.0 == k).and_then(|n| n.1.clone()))).collect();
                    self.fm.save(&self.root);
                }
                self.svc.tune(back);
            }
        }
    }

    fn fm_seek(&mut self, dir: i32, st: &[f64; 12]) {
        let page = (st[2] * 0.9).max(100e3);
        self.fm.job = Some(FmJob::Seek { dir, left: ((FM_HI - FM_LO) / page) as u32 + 2, next: Instant::now() });
    }

    fn fm_scan(&mut self, st: &[f64; 12]) {
        if self.fm.job.is_some() {
            self.fm.job = None;
            self.fm.progress = None;
            return;
        }
        let back = st[0];
        let hw = self.svc.band_scan();
        if !hw {
            self.svc.tune(FM_LO + 100e3);
        }
        self.fm.progress = Some(0.0);
        self.fm.job = Some(FmJob::Scan { hw, back, found: BTreeSet::new(), next: Instant::now() + Duration::from_millis(900), t0: Instant::now() });
    }

    /// The car radio: display (frequency, RDS, lights), transport, the stations
    pub(crate) fn fm_panel(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let playing = st[7] != 0.0;
        let freq = st[0];
        let known = self.fm.stations.iter().find(|s| (s.0 - freq).abs() < 50e3).and_then(|s| s.1.clone());
        let ps = self.rds["ps"].as_str().unwrap_or("").trim().to_string();
        let name = if !ps.is_empty() && playing { Some(ps) } else { known };
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.horizontal(|ui| {
                ui.label(RichText::new(mhz1(freq)).size(46.0).strong());
                ui.label(RichText::new("MHz").size(18.0).color(DIM));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    light(ui, "RDS", playing && self.rds["active"].as_bool().unwrap_or(false));
                    light(ui, "STÉRÉO", playing && self.rds["stereo"].as_bool().unwrap_or(false));
                });
            });
            let title = if !playing { "Radio à l'arrêt".to_string() } else { name.unwrap_or_else(|| "—".into()) };
            ui.label(RichText::new(title).size(30.0).strong());
            if playing {
                let rt = self.rds["rt"].as_str().unwrap_or("").trim();
                if !rt.is_empty() {
                    ui.label(RichText::new(rt).size(17.0).color(AMBER));
                }
                let pty = self.rds["pty"].as_str().unwrap_or("").trim();
                if !pty.is_empty() {
                    ui.label(RichText::new(pty).color(DIM));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let small = |t: &str| egui::Button::new(RichText::new(t).size(16.0)).fill(SURFACE_HIGH).min_size(Vec2::new(56.0, 48.0)).corner_radius(24.0);
                let big = |t: &str| egui::Button::new(RichText::new(t).size(26.0)).fill(SURFACE_HIGH).min_size(Vec2::new(70.0, 56.0)).corner_radius(28.0);
                if ui.add_enabled(playing, small("−0,1")).clicked() {
                    self.svc.tune((((freq / 100e3).round() - 1.0) * 100e3).clamp(FM_LO, FM_HI));
                }
                if ui.add_enabled(playing, big("⏮")).on_hover_text("Station précédente (recherche)").clicked() {
                    self.fm_seek(-1, st);
                }
                let play = egui::Button::new(RichText::new(if playing { "⏹" } else { "▶" }).size(28.0).color(if playing { ON_CONTAINER } else { Color32::BLACK }))
                    .fill(if playing { PRIMARY_CONTAINER } else { AMBER })
                    .min_size(Vec2::new(86.0, 56.0))
                    .corner_radius(28.0);
                if ui.add(play).clicked() {
                    self.toggle_play(playing);
                }
                if ui.add_enabled(playing, big("⏭")).on_hover_text("Station suivante (recherche)").clicked() {
                    self.fm_seek(1, st);
                }
                if ui.add_enabled(playing, small("+0,1")).clicked() {
                    self.svc.tune((((freq / 100e3).round() + 1.0) * 100e3).clamp(FM_LO, FM_HI));
                }
            });

            let ui = &mut cols[1];
            ui.horizontal(|ui| {
                ui.label(RichText::new(if self.fm.stations.is_empty() { "Stations".to_string() } else { format!("Stations · {}", self.fm.stations.len()) }).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.fm.job.as_ref().is_some_and(|j| matches!(j, FmJob::Scan { .. })) { "Arrêter la recherche" } else { "Rechercher" };
                    if ui.add_enabled(playing, egui::Button::new(label).min_size(Vec2::new(130.0, 36.0))).on_hover_text("Balaye la bande FM").clicked() {
                        self.fm_scan(st);
                    }
                });
            });
            if let Some(p) = self.fm.progress {
                ui.add(egui::ProgressBar::new(p).desired_height(6.0));
            }
            if self.fm.stations.is_empty() {
                ui.label(RichText::new(if playing { "Lance une recherche : les stations de la bande s'affichent ici, et prennent leur nom RDS quand tu les écoutes." } else { "Appuie sur ▶, puis lance une recherche." }).color(DIM));
            }
            egui::ScrollArea::vertical().id_salt("fm_tiles").auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(10.0);
                    for (hz, name) in self.fm.stations.clone() {
                        let current = (hz - freq).abs() < 50e3;
                        let text = match &name {
                            Some(n) => format!("{n}\n{} MHz", mhz1(hz)),
                            None => format!("{}\nMHz", mhz1(hz)),
                        };
                        let b = egui::Button::new(RichText::new(text).size(15.0).strong().color(if current { ON_CONTAINER } else { Color32::from_gray(230) }))
                            .min_size(Vec2::new(130.0, 58.0))
                            .corner_radius(14.0)
                            .fill(if current { PRIMARY_CONTAINER } else { SURFACE_HIGH });
                        let r = ui.add(b);
                        if r.clicked() {
                            self.svc.tune(hz);
                            if st[7] == 0.0 {
                                self.toggle_play(false);
                            }
                        }
                        r.context_menu(|ui| {
                            if ui.button("Oublier cette station").clicked() {
                                self.fm.stations.retain(|s| (s.0 - hz).abs() > 1.0);
                                self.fm.save(&self.root);
                                ui.close_menu();
                            }
                        });
                    }
                });
            });
        });
    }

    // ------------------------------------------------------------------ locator

    /// The operator's locator, where distances are measured from (ADS-B, VOR, FT8)
    pub(crate) fn locator_field(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Ton locator").color(DIM));
            let r = ui.add(egui::TextEdit::singleline(&mut self.locator_text).desired_width(90.0).hint_text("JN18"));
            if r.lost_focus() {
                let t = self.locator_text.trim().to_uppercase();
                if geo::locator(&t).is_some() || t.is_empty() {
                    self.svc.set_option_string("operator.location", &t);
                    self.home = geo::locator(&t);
                    self.map.placed = false;
                }
            }
            match self.home {
                Some(h) => ui.label(RichText::new(format!("{:.2}°, {:.2}°", h.0, h.1)).color(DIM)),
                None => ui.label(RichText::new("pour les distances").color(DIM)),
            };
        });
    }

    // ------------------------------------------------------------------ ADS-B

    fn aircraft(&self) -> Vec<Value> {
        let mut a: Vec<Value> = self.adsb["aircraft"].as_array().cloned().unwrap_or_default();
        a.sort_by(|x, y| x["dist"].as_f64().unwrap_or(1e9).total_cmp(&y["dist"].as_f64().unwrap_or(1e9)));
        a
    }

    /// The map: land, range rings round the receiver, the aircraft with their trails
    pub(crate) fn adsb_view(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        card(ui, SURFACE, |ui| {
            let rect = ui.available_rect_before_wrap();
            ui.allocate_rect(rect, Sense::hover());
            let planes = self.aircraft();
            if !self.map.placed {
                let c = self.home.or_else(|| planes.iter().find_map(|p| Some((p["lat"].as_f64()?, p["lon"].as_f64()?))));
                if let Some(c) = c {
                    self.map = MapView { center: c, km_per_px: 500.0 / rect.height().max(100.0) as f64, placed: true };
                }
            }
            let r = self.map.interact(ui, rect, "adsb_map");
            let painter = ui.painter_at(rect);
            self.map.draw_base(&painter, rect, self.home, &[50.0, 100.0, 200.0, 300.0]);
            let mut clicked: Option<String> = None;
            for p in &planes {
                let (Some(lat), Some(lon)) = (p["lat"].as_f64(), p["lon"].as_f64()) else { continue };
                let icao = p["icao"].as_str().unwrap_or("").to_string();
                let sel = self.adsb_sel.as_deref() == Some(icao.as_str());
                if let Some(trail) = p["trail"].as_array() {
                    let pts: Vec<Pos2> = trail.iter().filter_map(|t| Some(self.map.to_screen(rect, (t.get(0)?.as_f64()?, t.get(1)?.as_f64()?)))).collect();
                    if pts.len() > 1 {
                        painter.add(egui::Shape::line(pts, Stroke::new(if sel { 2.0_f32 } else { 1.2 }, Color32::from_rgba_unmultiplied(246, 179, 85, if sel { 200 } else { 90 }))));
                    }
                }
                let at = self.map.to_screen(rect, (lat, lon));
                let col = if p["emergency"].as_i64().unwrap_or(0) != 0 { Color32::from_rgb(240, 80, 70) } else if sel { AMBER } else { Color32::WHITE };
                if let Some(trk) = p["track"].as_f64().or(p["heading"].as_f64()) {
                    let a = (trk as f32).to_radians();
                    let dir = Vec2::new(a.sin(), -a.cos());
                    let side = Vec2::new(-dir.y, dir.x);
                    painter.add(egui::Shape::convex_polygon(vec![at + dir * 9.0, at - dir * 6.0 + side * 5.5, at - dir * 3.0, at - dir * 6.0 - side * 5.5], col, Stroke::NONE));
                } else {
                    painter.circle_filled(at, 4.0, col);
                }
                let call = p["callsign"].as_str().filter(|c| !c.is_empty()).unwrap_or(&icao);
                let alt = p["alt"].as_i64().map(|a| format!(" · {a} ft")).unwrap_or_default();
                painter.text(at + Vec2::new(9.0, -9.0), egui::Align2::LEFT_BOTTOM, format!("{call}{alt}"), egui::FontId::proportional(12.0), if sel { AMBER } else { Color32::from_gray(210) });
                if r.clicked() && r.interact_pointer_pos().is_some_and(|c| c.distance(at) < 14.0) {
                    clicked = Some(icao);
                }
            }
            if let Some(c) = clicked {
                self.adsb_sel = Some(c);
            }
            let msgs = self.adsb["messages"].as_u64().unwrap_or(0);
            let head = if st[7] == 0.0 {
                "Appuie sur ▶ pour écouter 1090 MHz".to_string()
            } else {
                format!("{} avions · {} messages · {:.0}/s", planes.len(), msgs, self.adsb["rate"].as_f64().unwrap_or(0.0))
            };
            painter.text(rect.left_top() + Vec2::new(14.0, 12.0), egui::Align2::LEFT_TOP, head, egui::FontId::proportional(14.0), Color32::from_gray(220));
            if self.home.is_none() {
                painter.text(rect.left_bottom() + Vec2::new(14.0, -12.0), egui::Align2::LEFT_BOTTOM, "Indique ton locator (en bas) pour centrer la carte et voir les distances", egui::FontId::proportional(13.0), DIM);
            }
        });
    }

    /// Receiver state, locator, and the aircraft as a table
    pub(crate) fn adsb_panel(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let playing = st[7] != 0.0;
        ui.horizontal(|ui| {
            let play = egui::Button::new(RichText::new(if playing { "⏹" } else { "▶" }).size(22.0).color(if playing { ON_CONTAINER } else { Color32::BLACK }))
                .fill(if playing { PRIMARY_CONTAINER } else { AMBER })
                .corner_radius(26.0)
                .min_size(Vec2::splat(52.0));
            if ui.add(play).clicked() {
                self.toggle_play(playing);
            }
            ui.label(RichText::new("ADS-B · 1090 MHz").size(20.0).strong());
            self.locator_field(ui);
            if ui.add(egui::Button::new("Effacer la liste")).clicked() {
                self.svc.adsb_set("clear", 1.0);
                self.adsb_sel = None;
            }
        });
        ui.add_space(6.0);
        let planes = self.aircraft();
        egui::ScrollArea::vertical().id_salt("adsb_list").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("adsb_grid").num_columns(8).spacing([22.0, 6.0]).striped(true).show(ui, |ui| {
                for h in ["Vol", "Pays", "Altitude", "Vitesse", "Cap", "Distance", "Transpondeur", "Vu"] {
                    ui.label(RichText::new(h).color(DIM));
                }
                ui.end_row();
                for p in &planes {
                    let icao = p["icao"].as_str().unwrap_or("").to_string();
                    let sel = self.adsb_sel.as_deref() == Some(icao.as_str());
                    let call = p["callsign"].as_str().filter(|c| !c.is_empty()).unwrap_or(&icao).to_string();
                    let txt = |s: String| RichText::new(s).color(if sel { AMBER } else { Color32::from_gray(225) });
                    if ui.add(egui::Label::new(txt(call).strong()).sense(Sense::click())).clicked() {
                        self.adsb_sel = Some(icao.clone());
                        if let (Some(lat), Some(lon)) = (p["lat"].as_f64(), p["lon"].as_f64()) {
                            self.map.center = (lat, lon);
                        }
                    }
                    ui.label(txt(p["country"].as_str().unwrap_or("").to_string()));
                    ui.label(txt(p["alt"].as_i64().map(|a| format!("{a} ft")).unwrap_or("—".into())));
                    ui.label(txt(p["speed"].as_f64().map(|s| format!("{s:.0} kt")).unwrap_or("—".into())));
                    ui.label(txt(p["track"].as_f64().map(|s| format!("{s:.0}°")).unwrap_or("—".into())));
                    ui.label(txt(p["dist"].as_f64().map(|d| format!("{d:.0} km")).unwrap_or("—".into())));
                    ui.label(txt(p["squawk"].as_str().unwrap_or("—").to_string()));
                    ui.label(txt(format!("{:.0} s", p["seen"].as_f64().unwrap_or(0.0))));
                    ui.end_row();
                }
            });
            if planes.is_empty() {
                ui.label(RichText::new(if playing { "Aucun avion pour l'instant (une antenne dégagée vers le ciel aide beaucoup)." } else { "Arrêté" }).color(DIM));
            }
        });
    }

    // ------------------------------------------------------------------ VOR

    /// Radial on a compass, ident, signal; the beacons around, a click tunes one
    pub(crate) fn vor_panel(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let playing = st[7] != 0.0;
        let v = self.vor.clone();
        let on = playing && v["active"].as_bool().unwrap_or(false);
        let here: Vec<&geo::Vor> = geo::vors().iter().filter(|b| (b.hz - st[0]).abs() < 1_000.0).collect();
        // The beacon heard: by its decoded ident, else the nearest on this frequency (several
        // countries share each one: without a position, no guess)
        let beacon = here.iter().find(|b| Some(b.ident.as_str()) == v["ident"].as_str()).copied().or_else(|| {
            let h = self.home?;
            here.iter().min_by(|a, b| geo::distance_km(h, (a.lat, a.lon)).total_cmp(&geo::distance_km(h, (b.lat, b.lon)))).copied()
        });
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.horizontal(|ui| {
                let side = (ui.available_height() - 10.0).clamp(160.0, 300.0);
                let (r, p) = ui.allocate_painter(Vec2::splat(side), Sense::hover());
                compass(&p, r.rect, v["radial"].as_f64().filter(|_| on));
                ui.vertical(|ui| {
                    let radial = v["radial"].as_f64().filter(|_| on).map(|r| format!("{r:05.1}°")).unwrap_or("—".into());
                    ui.label(RichText::new(radial).size(40.0).strong().monospace());
                    ui.label(RichText::new("radial (magnétique)").color(DIM));
                    let ident = v["ident"].as_str().filter(|s| !s.is_empty()).map(String::from).or_else(|| beacon.map(|b| b.ident.clone())).unwrap_or_default();
                    ui.label(RichText::new(ident).size(24.0).strong().color(AMBER));
                    if let Some(b) = beacon {
                        let where_ = self.home.map(|h| format!(" · à {:.0} km au {}", geo::distance_km(h, (b.lat, b.lon)), geo::compass_point(geo::bearing(h, (b.lat, b.lon))))).unwrap_or_default();
                        ui.label(RichText::new(format!("{}{where_}", b.name)).color(DIM));
                    }
                    let morse = v["morse"].as_str().unwrap_or("");
                    if on && !morse.is_empty() {
                        ui.label(RichText::new(format!("morse « {morse} »")).color(DIM));
                    }
                    if on {
                        ui.label(RichText::new(format!(
                            "30 Hz : {:.0} % · réf. ±{:.0} Hz · {}",
                            v["depth"].as_f64().unwrap_or(0.0) * 100.0,
                            v["deviation"].as_f64().unwrap_or(0.0),
                            if v["steadiness"].as_f64().unwrap_or(0.0) > 0.97 { "stable" } else { "instable" }
                        ))
                        .color(DIM));
                    }
                    ui.add_space(6.0);
                    let play = egui::Button::new(RichText::new(if playing { "⏹" } else { "▶" }).size(22.0).color(if playing { ON_CONTAINER } else { Color32::BLACK }))
                        .fill(if playing { PRIMARY_CONTAINER } else { AMBER })
                        .corner_radius(26.0)
                        .min_size(Vec2::splat(52.0));
                    if ui.add(play).clicked() {
                        self.toggle_play(playing);
                    }
                });
            });

            let ui = &mut cols[1];
            ui.label(RichText::new("Balises proches").strong());
            self.locator_field(ui);
            match self.home {
                None => {
                    ui.label(RichText::new("Indique ton locator pour voir les balises autour de toi.").color(DIM));
                }
                Some(h) => {
                    egui::ScrollArea::vertical().id_salt("vor_list").auto_shrink([false, false]).show(ui, |ui| {
                        for (b, km) in geo::nearest_vors(h, 30) {
                            let cur = (b.hz - st[0]).abs() < 1_000.0;
                            let t = format!("{:<4} {:>7.2} MHz  {:>4.0} km {:<2}  {} ({})", b.ident, b.hz / 1e6, km, geo::compass_point(geo::bearing(h, (b.lat, b.lon))), b.name, b.country);
                            if ui.add(egui::Button::new(RichText::new(t).monospace().color(if cur { ON_CONTAINER } else { Color32::from_gray(225) })).fill(if cur { PRIMARY_CONTAINER } else { SURFACE_HIGH })).clicked() {
                                self.svc.tune(b.hz);
                            }
                        }
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------------ M17

    /// Who talks to whom, the last stations heard, the link quality
    pub(crate) fn m17_card(&self, ui: &mut egui::Ui) {
        let m = &self.m17;
        ui.heading("M17");
        let rx = m["receiving"].as_bool().unwrap_or(false);
        match m["current"].as_object().filter(|_| rx) {
            Some(c) => {
                let dst = c.get("dst").and_then(|d| d.as_str()).filter(|d| !d.is_empty() && *d != "ALL").unwrap_or("tous");
                ui.label(RichText::new(format!("{} → {dst}", c.get("src").and_then(|s| s.as_str()).unwrap_or("?"))).size(22.0).strong().color(AMBER));
                let kind = if c.get("encrypted").and_then(|e| e.as_bool()).unwrap_or(false) { "chiffré" } else if c.get("voice").and_then(|v| v.as_bool()).unwrap_or(true) { "voix" } else { "données" };
                ui.label(RichText::new(format!("{kind} · CAN {} · erreurs {:.1} %", c.get("can").and_then(|c| c.as_i64()).unwrap_or(0), m["ber"].as_f64().unwrap_or(0.0) * 100.0)).color(DIM));
            }
            None => {
                ui.label(RichText::new("En écoute…").color(DIM));
            }
        }
        if let Some(e) = m["codecError"].as_str() {
            ui.label(RichText::new(format!("Voix indisponible : {e}")).color(Color32::from_rgb(240, 120, 100)));
        }
        if let Some(h) = m["heard"].as_array().filter(|h| !h.is_empty()) {
            ui.label(RichText::new("Entendus").color(DIM));
            for x in h.iter().take(8) {
                ui.label(RichText::new(format!("{} → {}", x["src"].as_str().unwrap_or("?"), x["dst"].as_str().filter(|d| !d.is_empty()).unwrap_or("tous"))).monospace());
            }
        }
    }
}

/// A display light: lit in the accent colour, else dim
fn light(ui: &mut egui::Ui, label: &str, on: bool) {
    let t = RichText::new(label).size(12.0).strong().color(if on { Color32::BLACK } else { DIM });
    ui.add(egui::Button::new(t).fill(if on { AMBER } else { SURFACE_HIGH }).corner_radius(6.0).sense(Sense::hover()));
}

/// A compass rose with the radial as a needle
fn compass(p: &egui::Painter, rect: Rect, radial: Option<f64>) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0 - 6.0;
    p.circle_filled(c, r, Color32::from_rgb(20, 22, 32));
    p.circle_stroke(c, r, Stroke::new(1.5_f32, Color32::from_gray(80)));
    for d in (0..360).step_by(10) {
        let a = (d as f32).to_radians();
        let dir = Vec2::new(a.sin(), -a.cos());
        let len = if d % 30 == 0 { 12.0 } else { 6.0 };
        p.line_segment([c + dir * (r - len), c + dir * r], Stroke::new(1.0_f32, Color32::from_gray(120)));
        if d % 90 == 0 {
            let name = ["N", "E", "S", "O"][d / 90];
            p.text(c + dir * (r - 24.0), egui::Align2::CENTER_CENTER, name, egui::FontId::proportional(14.0), Color32::from_gray(200));
        }
    }
    if let Some(rad) = radial {
        let a = (rad as f32).to_radians();
        let dir = Vec2::new(a.sin(), -a.cos());
        p.line_segment([c - dir * (r * 0.3), c + dir * (r - 16.0)], Stroke::new(3.0_f32, AMBER));
        p.circle_filled(c + dir * (r - 16.0), 5.0, AMBER);
    }
    p.circle_filled(c, 4.0, Color32::from_gray(200));
}
