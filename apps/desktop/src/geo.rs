//! Places on Earth for the ADS-B, VOR and FT8 screens: the world's outlines (the Android
//! app's world.bin), the VOR beacons (its vor.json), distances and bearings, the operator's
//! locator, and a small map view (equirectangular, north up) panned and zoomed with the mouse.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::sync::OnceLock;

static WORLD_BIN: &[u8] = include_bytes!("../../android/app/src/main/assets/world.bin");
static VOR_JSON: &str = include_str!("../../android/app/src/main/assets/vor.json");

/// Country outlines: polygons of (lon, lat)
pub fn world() -> &'static Vec<Vec<(f32, f32)>> {
    static W: OnceLock<Vec<Vec<(f32, f32)>>> = OnceLock::new();
    W.get_or_init(|| {
        let b = WORLD_BIN;
        let rd = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let mut at = 4;
        let n = rd(0) as usize;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            if at + 4 > b.len() {
                break;
            }
            let k = rd(at) as usize;
            at += 4;
            let mut poly = Vec::with_capacity(k);
            for _ in 0..k {
                if at + 8 > b.len() {
                    break;
                }
                poly.push((f32::from_bits(rd(at)), f32::from_bits(rd(at + 4))));
                at += 8;
            }
            out.push(poly);
        }
        out
    })
}

/// A VOR beacon
#[derive(Clone)]
pub struct Vor {
    pub ident: String,
    pub name: String,
    pub hz: f64,
    pub lat: f64,
    pub lon: f64,
    pub country: String,
}

pub fn vors() -> &'static Vec<Vor> {
    static V: OnceLock<Vec<Vor>> = OnceLock::new();
    V.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(VOR_JSON).unwrap_or_default();
        v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let e = e.as_array()?;
                        Some(Vor {
                            ident: e.first()?.as_str()?.to_string(),
                            name: e.get(1)?.as_str()?.to_string(),
                            hz: e.get(2)?.as_f64()? * 1e3,
                            lat: e.get(3)?.as_f64()?,
                            lon: e.get(4)?.as_f64()?,
                            country: e.get(5).and_then(|c| c.as_str()).unwrap_or("").to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// The beacons nearest to a place, closest first
pub fn nearest_vors(home: (f64, f64), n: usize) -> Vec<(&'static Vor, f64)> {
    let mut v: Vec<(&Vor, f64)> = vors().iter().map(|b| (b, distance_km(home, (b.lat, b.lon)))).collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    v.truncate(n);
    v
}

/// Great-circle distance (km)
pub fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    littlesdr::ft8::message::distance_km(a, b)
}

/// Initial bearing from a to b (degrees from north)
pub fn bearing(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, lo1, la2, lo2) = (a.0.to_radians(), a.1.to_radians(), b.0.to_radians(), b.1.to_radians());
    let y = (lo2 - lo1).sin() * la2.cos();
    let x = la1.cos() * la2.sin() - la1.sin() * la2.cos() * (lo2 - lo1).cos();
    (y.atan2(x).to_degrees() + 360.0) % 360.0
}

/// N, NE, E…
pub fn compass_point(deg: f64) -> &'static str {
    const P: [&str; 8] = ["N", "NE", "E", "SE", "S", "SO", "O", "NO"];
    P[(((deg + 22.5) / 45.0).floor() as usize) % 8]
}

/// Centre of a Maidenhead locator
pub fn locator(g: &str) -> Option<(f64, f64)> {
    littlesdr::ft8::message::grid_latlon(g.trim())
}

/// A map shown around a centre, so many km per pixel; drag pans, the wheel zooms
#[derive(Clone)]
pub struct MapView {
    pub center: (f64, f64),
    pub km_per_px: f64,
    pub placed: bool,
}

impl Default for MapView {
    fn default() -> Self {
        MapView { center: (47.0, 3.0), km_per_px: 2.0, placed: false }
    }
}

impl MapView {
    /// Screen position of a place
    pub fn to_screen(&self, rect: Rect, p: (f64, f64)) -> Pos2 {
        let k = 111.32 / self.km_per_px;
        let x = (p.1 - self.center.1) * k * self.center.0.to_radians().cos();
        let y = (self.center.0 - p.0) * k;
        rect.center() + Vec2::new(x as f32, y as f32)
    }

    /// Place under a screen position
    pub fn to_geo(&self, rect: Rect, s: Pos2) -> (f64, f64) {
        let k = 111.32 / self.km_per_px;
        let d = s - rect.center();
        (self.center.0 - d.y as f64 / k, self.center.1 + d.x as f64 / (k * self.center.0.to_radians().cos().max(0.05)))
    }

    /// Mouse: drag pans, wheel zooms around the pointer. Returns the response (clicks)
    pub fn interact(&mut self, ui: &mut egui::Ui, rect: Rect, id: &str) -> egui::Response {
        let r = ui.interact(rect, ui.id().with(id), Sense::click_and_drag());
        if r.dragged() {
            let d = r.drag_delta();
            let k = 111.32 / self.km_per_px;
            self.center.0 += d.y as f64 / k;
            self.center.1 -= d.x as f64 / (k * self.center.0.to_radians().cos().max(0.05));
            self.center.0 = self.center.0.clamp(-85.0, 85.0);
        }
        if r.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                if let Some(p) = r.hover_pos() {
                    let before = self.to_geo(rect, p);
                    self.km_per_px = (self.km_per_px * 0.9f64.powf(scroll as f64 / 20.0)).clamp(0.05, 60.0);
                    let after = self.to_geo(rect, p);
                    self.center.0 += before.0 - after.0;
                    self.center.1 += before.1 - after.1;
                }
            }
        }
        r
    }

    /// Land outlines, then range rings around `home`
    pub fn draw_base(&self, painter: &egui::Painter, rect: Rect, home: Option<(f64, f64)>, rings_km: &[f64]) {
        painter.rect_filled(rect, 16.0, Color32::from_rgb(14, 17, 26));
        let stroke = Stroke::new(1.0_f32, Color32::from_rgb(70, 78, 96));
        let view = rect.expand(40.0);
        for poly in world() {
            let pts: Vec<Pos2> = poly.iter().map(|&(lon, lat)| self.to_screen(rect, (lat as f64, lon as f64))).collect();
            if pts.iter().all(|p| !view.contains(*p)) {
                continue;
            }
            painter.add(egui::Shape::closed_line(pts, stroke));
        }
        if let Some(h) = home {
            let c = self.to_screen(rect, h);
            for &km in rings_km {
                let r = (km / self.km_per_px) as f32;
                painter.circle_stroke(c, r, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(246, 179, 85, 60)));
                painter.text(c + Vec2::new(r * 0.71, -r * 0.71), egui::Align2::LEFT_BOTTOM, format!("{km:.0} km"), egui::FontId::proportional(11.0), Color32::from_rgba_unmultiplied(246, 179, 85, 140));
            }
            painter.circle_filled(c, 5.0, Color32::from_rgb(246, 179, 85));
        }
    }
}
