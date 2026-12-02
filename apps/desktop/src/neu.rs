//! Neumorphic relief, as in the Android app: a control is raised out of the panel's surface
//! (a dark shadow below right, a light one above left) and, selected or pressed, sunk into it
//! (darker, its rim shaded on the upper left), in the accent colour.

use eframe::egui::{self, epaint::Shadow, Color32, Painter, Rect, RichText, Sense, Stroke, Vec2};

pub const SURFACE: Color32 = Color32::from_rgb(0x1c, 0x1b, 0x22);

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

/// The shadows of a raised shape on `surface`
pub fn raised(p: &Painter, rect: Rect, r: f32, surface: Color32) {
    let d = (rect.height().min(rect.width()) * 0.09).clamp(2.0, 5.0);
    let dark = lerp(surface, Color32::BLACK, 0.62);
    let light = lerp(surface, Color32::WHITE, 0.10);
    let s = |off: f32, c: Color32| Shadow { offset: [off as i8, off as i8], blur: (d * 2.4) as u8, spread: 0, color: c };
    p.add(s(d, dark).as_shape(rect, r));
    p.add(s(-d, light).as_shape(rect, r));
    p.rect_filled(rect, r, surface);
}

/// A shape sunk into `surface`: darker, the upper-left rim in shadow
pub fn sunk(p: &Painter, rect: Rect, r: f32, surface: Color32) {
    let base = lerp(surface, Color32::BLACK, 0.28);
    p.rect_filled(rect, r, base);
    let clip = p.with_clip_rect(rect);
    // The lit centre, pushed toward the lower right: the rim it leaves on the upper left is
    // the shadow of the edge
    let d = (rect.height() * 0.1).clamp(2.0, 4.0);
    clip.add(Shadow { offset: [d as i8, d as i8], blur: (d * 3.0) as u8, spread: 0, color: lerp(surface, Color32::BLACK, 0.08) }.as_shape(rect.shrink(d * 1.6), r));
    p.rect_stroke(rect, r, Stroke::new(1.0_f32, lerp(surface, Color32::BLACK, 0.45)), egui::StrokeKind::Inside);
}

/// A button in relief: raised at rest, sunk and in the accent colour when `on`
pub fn button(ui: &mut egui::Ui, text: RichText, on: bool, min: Vec2, accent: Color32) -> egui::Response {
    // The colour goes into the text itself: a bold label carries its own and would ignore one
    // given at painting time
    let col = if !ui.is_enabled() {
        Color32::from_gray(90)
    } else if on {
        accent
    } else {
        Color32::from_gray(228)
    };
    let galley = egui::WidgetText::from(text.color(col)).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
    let pad = Vec2::new(16.0, 9.0);
    let size = (galley.size() + pad * 2.0).max(min);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let r = (rect.height() / 2.0).min(20.0);
        let p = ui.painter();
        let pressed = resp.is_pointer_button_down_on();
        if on || pressed {
            sunk(p, rect, r, SURFACE);
        } else {
            raised(p, rect, r, SURFACE);
            if resp.hovered() {
                p.rect_filled(rect, r, Color32::from_white_alpha(6));
            }
        }
        p.galley(rect.center() - galley.size() / 2.0, galley, col);
    }
    resp
}

/// The round play / stop button: raised out of the panel, amber to start, sunk to stop
pub fn play(ui: &mut egui::Ui, playing: bool, accent: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(58.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = rect.height() / 2.0;
        if playing || resp.is_pointer_button_down_on() {
            sunk(p, rect, r, SURFACE);
        } else {
            let d = 4.0;
            let s = |off: f32, c: Color32| Shadow { offset: [off as i8, off as i8], blur: 10, spread: 0, color: c };
            p.add(s(d, lerp(SURFACE, Color32::BLACK, 0.62)).as_shape(rect, r));
            p.add(s(-d, lerp(SURFACE, Color32::WHITE, 0.10)).as_shape(rect, r));
            p.circle_filled(rect.center(), r, if resp.hovered() { lerp(accent, Color32::WHITE, 0.12) } else { accent });
        }
        let c = rect.center();
        if playing {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(18.0)), 3.0, accent);
        } else {
            let k = 11.0;
            p.add(egui::Shape::convex_polygon(vec![c + Vec2::new(-k * 0.55, -k), c + Vec2::new(k, 0.0), c + Vec2::new(-k * 0.55, k)], Color32::from_rgb(0x2a, 0x1c, 0x05), Stroke::NONE));
        }
    }
    resp
}
