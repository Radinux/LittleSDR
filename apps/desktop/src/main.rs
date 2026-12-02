//! LittleSDR on the Linux desktop (prototype): the same Rust engine as the Android app,
//! through its service layer, with an egui interface. Spectrum + waterfall (click to tune,
//! wheel to zoom, drag to pan), source settings built from the engine's own menu, modes, a
//! DAB+ car radio (display, ⏮ ▶ ⏭, multiplex scan, stations, search by name), RDS, DRM.
//! Sound through cpal (PipeWire / ALSA).

mod decoders;
mod geo;
mod neu;
mod settings;
mod spaces;
mod welcome;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui::{self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2};
use littlesdr::service::Service;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The engine's modes, by its index
const MODES: [&str; 14] = ["NFM", "WFM", "AM", "DSB", "USB", "CW", "LSB", "RAW", "DAB+", "DRM", "LRPT", "ADS-B", "VOR", "M17"];
const DAB: usize = 8;
const LRPT: usize = 10;
const ADSB: usize = 11;
const VOR: usize = 12;
const M17: usize = 13;
/// The modes of the SDR space, in the Android app's order
const SDR_MODES: [usize; 9] = [0, 1, 2, 3, 6, 4, 5, 7, M17];
const WF_ROWS: usize = 360;
// Palette of the Android app (Material 3 dark, amber accent)
const AMBER: Color32 = Color32::from_rgb(246, 179, 85);
const BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x17);
const SURFACE: Color32 = Color32::from_rgb(0x1c, 0x1b, 0x22);
const SURFACE_HIGH: Color32 = Color32::from_rgb(0x2a, 0x29, 0x31);
const PRIMARY_CONTAINER: Color32 = Color32::from_rgb(0x6b, 0x45, 0x14);
const ON_CONTAINER: Color32 = Color32::from_rgb(0xff, 0xdd, 0xb3);
const DIM: Color32 = Color32::from_rgb(0x9b, 0x99, 0xa3);

/// Material-like dark theme, roomy spacing
fn theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = SURFACE;
    v.extreme_bg_color = Color32::from_rgb(0x0d, 0x0d, 0x12);
    v.faint_bg_color = SURFACE_HIGH;
    v.selection.bg_fill = PRIMARY_CONTAINER;
    v.selection.stroke = Stroke::new(1.0_f32, ON_CONTAINER);
    v.hyperlink_color = AMBER;
    v.window_corner_radius = 20.0.into();
    v.window_stroke = Stroke::NONE;
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = 14.0.into();
        w.bg_stroke = Stroke::NONE;
    }
    v.widgets.noninteractive.bg_fill = SURFACE;
    v.widgets.inactive.bg_fill = SURFACE_HIGH;
    v.widgets.inactive.weak_bg_fill = SURFACE_HIGH;
    v.widgets.hovered.bg_fill = Color32::from_rgb(0x36, 0x34, 0x3d);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(0x36, 0x34, 0x3d);
    v.widgets.active.bg_fill = PRIMARY_CONTAINER;
    v.widgets.active.weak_bg_fill = PRIMARY_CONTAINER;
    v.widgets.open.weak_bg_fill = SURFACE_HIGH;
    v.slider_trailing_fill = true;
    ctx.set_visuals(v);
    let mut st = (*ctx.style()).clone();
    st.spacing.item_spacing = Vec2::new(10.0, 10.0);
    st.spacing.button_padding = Vec2::new(14.0, 8.0);
    st.spacing.interact_size.y = 34.0;
    st.spacing.slider_width = 200.0;
    use egui::{FontId, TextStyle};
    st.text_styles.insert(TextStyle::Body, FontId::proportional(15.0));
    st.text_styles.insert(TextStyle::Button, FontId::proportional(15.0));
    st.text_styles.insert(TextStyle::Heading, FontId::proportional(20.0));
    st.text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
    st.text_styles.insert(TextStyle::Monospace, FontId::monospace(14.0));
    ctx.set_style(st);
}

/// A window button drawn in lines: 0 minimise (—), 1 full screen (O, filled when it is), 2 close (X)
fn window_icon(ui: &mut egui::Ui, kind: u8, full: bool) -> egui::Response {
    let (r, p) = ui.allocate_painter(Vec2::new(36.0, 28.0), Sense::click());
    if r.hovered() {
        p.rect_filled(r.rect, 14.0, SURFACE_HIGH);
    }
    let c = r.rect.center();
    let s = Stroke::new(1.5_f32, Color32::from_gray(if r.hovered() { 240 } else { 200 }));
    match kind {
        0 => {
            p.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(6.0, 0.0)], s);
        }
        // Full screen: a circle, filled while in it
        1 if full => {
            p.circle_filled(c, 6.0, s.color);
        }
        1 => {
            p.circle_stroke(c, 6.0, s);
        }
        _ => {
            p.line_segment([c + Vec2::new(-5.5, -5.5), c + Vec2::new(5.5, 5.5)], s);
            p.line_segment([c + Vec2::new(5.5, -5.5), c + Vec2::new(-5.5, 5.5)], s);
        }
    }
    r
}

/// The notch's width: about a third of the window, not the whole title bar
fn notch_width(strip_w: f32) -> f32 {
    (strip_w * 0.32).clamp(240.0, 400.0)
}

/// One line of text centred in `area` at height `y`; too long, it scrolls (marquee) inside
fn marquee(p: &egui::Painter, area: Rect, y: f32, text: &str, size: f32, color: Color32, time: f64) {
    let g = p.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), color);
    let gw = g.size().x;
    let top = y - g.size().y / 2.0;
    if gw <= area.width() {
        p.galley(Pos2::new(area.center().x - gw / 2.0, top), g, color);
        return;
    }
    // 40 px/s, a gap of 50 px between two passes, a pause at the start of each
    let gap = 50.0;
    let cycle = (gw + gap) as f64;
    let phase = ((time * 40.0) % (cycle + 60.0) - 60.0).max(0.0) as f32;
    let clip = p.with_clip_rect(area);
    clip.galley(Pos2::new(area.left() - phase, top), g.clone(), color);
    clip.galley(Pos2::new(area.left() - phase + gw + gap, top), g, color);
}

/// The fine outline of the Android panels
const OUTLINE: Color32 = Color32::from_rgb(0x34, 0x32, 0x3b);

/// A rounded card, as the Android panels: its surface and a fine outline
fn card<R>(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::default().fill(fill).stroke(Stroke::new(1.0_f32, OUTLINE)).corner_radius(24.0).inner_margin(18.0).show(ui, add).inner
}

/// A pill that can be selected (modes, tabs…): in relief, sunk in the accent colour when on
fn pill(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    neu::button(ui, RichText::new(text), on, Vec2::new(0.0, 38.0), AMBER)
}

/// The large frequency, digit by digit, as a control: a click on the top half of a digit adds
/// one there, on the bottom half takes one away; the wheel over a digit does the same; the
/// digit under the pointer is lit. Returns the new frequency when it changed.
fn frequency_dial(ui: &mut egui::Ui, hz: f64, size: f32) -> Option<f64> {
    let digits = format!("{:010}", hz.max(0.0).round() as u64);
    let first = digits.find(|c| c != '0').unwrap_or(9);
    let font = egui::FontId::monospace(size);
    let dot_font = egui::FontId::monospace(size * 0.6);
    let (dw, dot_w) = ui.fonts(|f| (f.glyph_width(&font, '0'), f.glyph_width(&dot_font, '.')));
    let h = size * 1.2;
    let width = 10.0 * dw + 3.0 * dot_w;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, h), Sense::click());
    let p = ui.painter();
    let hover = resp.hover_pos();
    let mut x = rect.left();
    let mut change: Option<f64> = None;
    for (i, ch) in digits.chars().enumerate() {
        if i == 1 || i == 4 || i == 7 {
            p.text(Pos2::new(x, rect.bottom() - size * 0.12), egui::Align2::LEFT_BOTTOM, ".", dot_font.clone(), if i <= first { DIM } else { AMBER });
            x += dot_w;
        }
        let cell = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(dw, h));
        let step = 10f64.powi(9 - i as i32);
        let over = hover.is_some_and(|q| cell.contains(q));
        if over {
            p.rect_filled(cell, 6.0, Color32::from_white_alpha(14));
            // Which half: a small arrow says what a click does
            let up = hover.is_some_and(|q| q.y < cell.center().y);
            let cx = cell.center().x;
            let (base, apex) = if up { (cell.top() + 8.0, cell.top() + 2.0) } else { (cell.bottom() - 8.0, cell.bottom() - 2.0) };
            p.add(egui::Shape::convex_polygon(vec![Pos2::new(cx - 5.0, base), Pos2::new(cx, apex), Pos2::new(cx + 5.0, base)], AMBER, Stroke::NONE));
            if resp.clicked() {
                change = Some(if up { step } else { -step });
            }
            // The wheel: a step per notch; a touchpad's small moves add up to one
            // (read before taking the memory: both lock the context, nested they hung the app)
            let id = ui.id().with("freq_wheel");
            let wheel = ui.input(|inp| inp.raw_scroll_delta.y);
            let acc = ui.ctx().data_mut(|d| {
                let a = d.get_temp_mut_or(id, 0.0f32);
                *a += wheel;
                std::mem::replace(a, if a.abs() >= 30.0 { 0.0 } else { *a })
            });
            if acc.abs() >= 30.0 {
                change = Some(step * acc.signum() as f64);
            }
        }
        let color = if i < first { Color32::from_gray(80) } else { Color32::WHITE };
        p.text(cell.center(), egui::Align2::CENTER_CENTER, ch, font.clone(), if over { AMBER } else { color });
        x += dw;
    }
    if hover.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text("Clic en haut d'un chiffre : +1 · en bas : −1 · molette dessus");
    change.map(|d| (hz + d).clamp(0.0, 9_999_999_999.0))
}

/// The decoders' status line as labelled rows, in French
fn status_rows(status: &str) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let quoted = |s: &str| s.split('"').nth(1).unwrap_or("").to_string();
    for group in status.split(" | ") {
        for item in group.split(", ") {
            let it = item.trim();
            let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
            let row = if let Some(v) = it.strip_prefix("DAB: ") {
                pair("Synchro", if v == "synced" { "oui" } else { "recherche" })
            } else if let Some(v) = it.strip_prefix("offset ") {
                pair("Décalage", v)
            } else if let Some(v) = it.strip_prefix("SNR ") {
                pair("SNR", v)
            } else if let Some(v) = it.strip_prefix("resyncs ") {
                pair("Resynchros", v)
            } else if it.starts_with("ensemble ") {
                pair("Multiplex", &quoted(it))
            } else if let Some(v) = it.strip_suffix(" services") {
                pair("Services", v)
            } else if let Some(v) = it.strip_prefix("FIC ") {
                pair("FIC", v.trim_end_matches(" ok"))
            } else if it.starts_with("playing ") {
                let name = quoted(it);
                let rest = it.rsplit('"').next().unwrap_or("").trim().to_string();
                rows.push(pair("Station", &name));
                pair("Flux", &rest)
            } else if it.starts_with("waiting for ") {
                pair("En attente de", &quoted(it))
            } else if let Some(v) = it.strip_prefix("superframes ") {
                pair("Superframes", v)
            } else if let Some(v) = it.strip_prefix("RS fixed ") {
                pair("Reed-Solomon", &(v.replace(" / failed ", " corrigés · ") + " échecs"))
            } else if let Some(v) = it.strip_prefix("AU ok ") {
                pair("Trames audio", &(v.replace(" / CRC ", " bonnes · ") + " CRC faux"))
            } else if let Some(v) = it.strip_prefix("AAC errors ") {
                pair("Erreurs AAC", v)
            } else if let Some(v) = it.strip_prefix("concealed ") {
                pair("Comblées", v)
            } else if let Some(v) = it.strip_prefix("mode ") {
                pair("Mode DRM", v)
            } else if let Some(v) = it.strip_prefix("guard corr ") {
                pair("Corrélation garde", v)
            } else if let Some(v) = it.strip_prefix("clock ") {
                pair("Horloge", v)
            } else if let Some(v) = it.strip_prefix("frame sync ") {
                pair("Synchro trame", if v == "yes" { "oui" } else { "non" })
            } else if let Some(v) = it.strip_suffix(" frames") {
                pair("Trames", v)
            } else if let Some(v) = it.strip_prefix("FAC ") {
                pair("FAC", &v.replace(" ok / ", " bons · ").replace(" bad", " mauvais"))
            } else if let Some(v) = it.strip_prefix("SDC ") {
                pair("SDC", &v.replace(" ok / ", " bons · ").replace(" bad", " mauvais"))
            } else if let Some(v) = it.strip_prefix("audio frames ") {
                pair("Trames audio", &v.replace(" ok / ", " bonnes · ").replace(" bad", " perdues"))
            } else if it.ends_with(" Hz") && it.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                pair("Échantillonnage", it)
            } else {
                pair(it, "")
            };
            rows.push(row);
        }
    }
    rows
}

/// Band III DAB channels (name, kHz)
const DAB_CHANNELS: [(&str, u32); 38] = [
    ("5A", 174_928), ("5B", 176_640), ("5C", 178_352), ("5D", 180_064), ("6A", 181_936), ("6B", 183_648), ("6C", 185_360),
    ("6D", 187_072), ("7A", 188_928), ("7B", 190_640), ("7C", 192_352), ("7D", 194_064), ("8A", 195_936), ("8B", 197_648),
    ("8C", 199_360), ("8D", 201_072), ("9A", 202_928), ("9B", 204_640), ("9C", 206_352), ("9D", 208_064), ("10A", 209_936),
    ("10B", 211_648), ("10C", 213_360), ("10D", 215_072), ("11A", 216_928), ("11B", 218_640), ("11C", 220_352),
    ("11D", 222_064), ("12A", 223_936), ("12B", 225_648), ("12C", 227_360), ("12D", 229_072), ("13A", 230_784),
    ("13B", 232_496), ("13C", 234_208), ("13D", 235_776), ("13E", 237_488), ("13F", 239_200),
];

fn khz(hz: f64) -> String {
    if hz >= 1e6 { format!("{:.3} MHz", hz / 1e6) } else { format!("{:.1} kHz", hz / 1e3) }
}

fn channel_at(hz: f64) -> Option<usize> {
    DAB_CHANNELS.iter().position(|c| (c.1 as f64 * 1e3 - hz).abs() < 1e3)
}

/// Command line: [--file iq.wav] [--mode N] [--no-audio] [--shot out.png]
#[derive(Default, Clone)]
struct Args {
    file: Option<String>,
    mode: Option<i32>,
    /// Save a screenshot of the window after a few seconds, then quit (tests; silent)
    shot: Option<String>,
    /// No sound output at all
    no_audio: bool,
    /// Tab opened at start: radio, recepteur, technique
    tab: Option<String>,
    /// Seconds before the --shot screenshot (default 6)
    shot_after: Option<u64>,
    /// Space opened at start: sdr, fm, dab, drm, lrpt, adsb, vor (tests)
    space: Option<String>,
    /// Show the welcome screen again
    welcome: bool,
    /// Window size at start, WxH (tests)
    size: Option<(f32, f32)>,
    /// Open the settings at start
    settings: bool,
}

fn args() -> Args {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--file" => a.file = it.next(),
            "--mode" => a.mode = it.next().and_then(|v| v.parse().ok()),
            "--shot" => a.shot = it.next(),
            "--no-audio" => a.no_audio = true,
            "--tab" => a.tab = it.next(),
            "--space" => a.space = it.next(),
            "--size" => a.size = it.next().and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))),
            "--welcome" => a.welcome = true,
            "--settings" => a.settings = true,
            "--shot-after" => a.shot_after = it.next().and_then(|v| v.parse().ok()),
            "-h" | "--help" => {
                println!("littlesdr-desktop [--file iq.wav] [--mode 0-13] [--space sdr|fm|dab|drm|lrpt|adsb|vor] [--tab radio|recepteur|decodeurs|technique] [--welcome] [--no-audio] [--shot screenshot.png [--shot-after s]]");
                std::process::exit(0);
            }
            other => eprintln!("unknown option {other}"),
        }
    }
    a
}

fn main() -> eframe::Result<()> {
    let args = args();
    let root = std::env::var("XDG_DATA_HOME")
        .map(|d| format!("{d}/littlesdr"))
        .unwrap_or_else(|_| format!("{}/.local/share/littlesdr", std::env::var("HOME").unwrap_or_default()));
    let svc = Service::init(&root, 8192);
    // Tests (--shot) never play through the speakers
    let _audio = if args.no_audio || args.shot.is_some() { None } else { start_audio(svc) };
    if let Some(f) = &args.file {
        // An IQ recording as the receiver, played at once
        svc.select_source("Fichier IQ");
        svc.source_menu("file_path", false, 0, 0.0, f);
        if let Some(m) = args.mode {
            svc.set_mode(m);
        }
        if let Err(e) = svc.try_start() {
            eprintln!("{f}: {e}");
        }
    } else if let Some(m) = args.mode {
        svc.set_mode(m);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(args.size.map(|(w, h)| [w, h]).unwrap_or([1280.0, 820.0]))
            .with_min_inner_size([900.0, 620.0])
            .with_title("LittleSDR")
            .with_decorations(false)
            .with_transparent(true),
        ..Default::default()
    };
    let shot = args.shot.clone();
    let tab = match args.tab.as_deref() {
        Some("recepteur") => Tab::Receiver,
        Some("technique") => Tab::Technical,
        Some("decodeurs") => Tab::Decoders,
        _ => Tab::Radio,
    };
    eframe::run_native(
        "LittleSDR",
        options,
        Box::new(move |cc| {
            // The welcome screen the first time (not in screenshot tests unless asked)
            let first = !std::path::Path::new(&format!("{root}/desktop_welcome")).exists() && shot.is_none();
            let mut app = App::new(cc, svc, root, shot);
            if first || args.welcome {
                app.welcome = Some(welcome::Welcome::new());
            }
            app.settings_open = args.settings;
            app.tab = tab;
            let sp = match args.space.as_deref() {
                Some("fm") => Some(Space::Fm),
                Some("dab") => Some(Space::Dab),
                Some("drm") => Some(Space::Drm),
                Some("lrpt") => Some(Space::Lrpt),
                Some("adsb") => Some(Space::Adsb),
                Some("vor") => Some(Space::Vor),
                Some("sdr") => Some(Space::Sdr),
                _ => None,
            };
            if let Some(sp) = sp {
                let st = svc.state();
                app.switch_space(sp, &st);
            }
            app.shot_after = Duration::from_secs(args.shot_after.unwrap_or(6));
            Ok(Box::new(app))
        }),
    )
}

/// 48 kHz stereo output reading the engine's ring (it is resampled to 48 kHz already)
fn start_audio(svc: &'static Service) -> Option<cpal::Stream> {
    let host = cpal::default_host();
    let dev = host.default_output_device()?;
    let cfg = cpal::StreamConfig { channels: 2, sample_rate: cpal::SampleRate(48_000), buffer_size: cpal::BufferSize::Default };
    let ring = svc.audio();
    let stream = dev
        .build_output_stream(&cfg, move |data: &mut [f32], _| ring.read(data, 2), |e| eprintln!("audio: {e}"), None)
        .map_err(|e| eprintln!("audio output: {e}"))
        .ok()?;
    stream.play().ok()?;
    Some(stream)
}

/// Turbo colormap (Anton Mikhailov's polynomial, Apache-2.0)
fn turbo(x: f32) -> Color32 {
    let x = x.clamp(0.0, 1.0);
    let (x2, x3, x4, x5) = (x * x, x * x * x, x * x * x * x, x * x * x * x * x);
    let r = 0.135_721_38 + 4.615_392_6 * x - 42.660_32 * x2 + 132.131_08 * x3 - 152.942_39 * x4 + 59.286_38 * x5;
    let g = 0.091_402_61 + 2.194_188_4 * x + 4.842_966_6 * x2 - 14.185_033 * x3 + 4.277_298_6 * x4 + 2.829_566 * x5;
    let b = 0.106_673_3 + 12.641_946 * x - 60.582_05 * x2 + 110.362_77 * x3 - 89.903_11 * x4 + 27.348_25 * x5;
    let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgb(c(r), c(g), c(b))
}

/// Multiplex scan in progress: one channel at a time
struct Scan {
    idx: usize,
    since: Instant,
    synced_at: Option<Instant>,
    found: BTreeMap<String, String>,
    catalog: BTreeMap<String, Vec<(String, String)>>,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Radio,
    Receiver,
    Technical,
    Decoders,
}

/// The interfaces, as the Android app's spaces
#[derive(PartialEq, Clone, Copy)]
enum Space {
    Sdr,
    Fm,
    Dab,
    Drm,
    Lrpt,
    Adsb,
    Vor,
}

impl Space {
    const ALL: [(Space, &'static str); 7] =
        [(Space::Sdr, "SDR"), (Space::Fm, "FM"), (Space::Dab, "DAB+"), (Space::Drm, "DRM"), (Space::Lrpt, "LRPT"), (Space::Adsb, "ADS-B"), (Space::Vor, "VOR")];

    fn of_mode(m: usize) -> Space {
        match m {
            DAB => Space::Dab,
            9 => Space::Drm,
            LRPT => Space::Lrpt,
            ADSB => Space::Adsb,
            VOR => Space::Vor,
            _ => Space::Sdr,
        }
    }

    /// The space works in this mode (FM shares WFM with the SDR space)
    fn accepts(self, m: usize) -> bool {
        match self {
            Space::Fm => m == 1,
            Space::Sdr => !matches!(m, DAB | 9 | LRPT | ADSB | VOR),
            other => Space::of_mode(m) == other,
        }
    }
}

/// Band name, wavelength and ITU range of a frequency, for the bar under the spectrum
fn band_info(hz: f64) -> String {
    const BANDS: [(f64, f64, &str); 33] = [
        (148.5e3, 283.5e3, "Grandes ondes"),
        (526.5e3, 1606.5e3, "Petites ondes"),
        (1.81e6, 2.0e6, "Radioamateur 160 m"),
        (2.3e6, 2.495e6, "Radiodiffusion 120 m"),
        (3.2e6, 3.4e6, "Radiodiffusion 90 m"),
        (3.5e6, 3.8e6, "Radioamateur 80 m"),
        (3.9e6, 4.0e6, "Radiodiffusion 75 m"),
        (4.75e6, 5.06e6, "Radiodiffusion 60 m"),
        (5.3515e6, 5.3665e6, "Radioamateur 60 m"),
        (5.9e6, 6.2e6, "Radiodiffusion 49 m"),
        (7.0e6, 7.2e6, "Radioamateur 40 m"),
        (7.2e6, 7.45e6, "Radiodiffusion 41 m"),
        (9.4e6, 9.9e6, "Radiodiffusion 31 m"),
        (10.1e6, 10.15e6, "Radioamateur 30 m"),
        (11.6e6, 12.1e6, "Radiodiffusion 25 m"),
        (13.57e6, 13.87e6, "Radiodiffusion 22 m"),
        (14.0e6, 14.35e6, "Radioamateur 20 m"),
        (15.1e6, 15.8e6, "Radiodiffusion 19 m"),
        (17.48e6, 17.9e6, "Radiodiffusion 16 m"),
        (18.068e6, 18.168e6, "Radioamateur 17 m"),
        (21.0e6, 21.45e6, "Radioamateur 15 m"),
        (21.45e6, 21.85e6, "Radiodiffusion 13 m"),
        (24.89e6, 24.99e6, "Radioamateur 12 m"),
        (26.965e6, 27.405e6, "CB"),
        (28.0e6, 29.7e6, "Radioamateur 10 m"),
        (50.0e6, 52.0e6, "Radioamateur 6 m"),
        (87.5e6, 108.0e6, "FM"),
        (108.0e6, 137.0e6, "Aviation"),
        (137.0e6, 138.0e6, "Satellites météo"),
        (144.0e6, 146.0e6, "Radioamateur 2 m"),
        (156.0e6, 162.05e6, "Marine"),
        (174.0e6, 240.0e6, "DAB (bande III)"),
        (430.0e6, 440.0e6, "Radioamateur 70 cm"),
    ];
    let name = if (446.0e6..=446.2e6).contains(&hz) { "PMR446" } else { BANDS.iter().find(|b| (b.0..=b.1).contains(&hz)).map_or("", |b| b.2) };
    let m = 299.792_458e6 / hz.max(1.0);
    let lambda = if m >= 10.0 { format!("{m:.0} m") } else if m >= 1.0 { format!("{m:.1} m").replace(".0 m", " m") } else { format!("{:.0} cm", m * 100.0) };
    let itu = match hz {
        f if f < 300e3 => "LF",
        f if f < 3e6 => "MF",
        f if f < 30e6 => "HF",
        f if f < 300e6 => "VHF",
        f if f < 3e9 => "UHF",
        _ => "SHF",
    };
    [name, &lambda, itu].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  ·  ")
}

/// Vertical fade (a band of `color` going transparent), for the edges of a scrolled list
fn fade(painter: &egui::Painter, rect: Rect, color: Color32, down: bool) {
    let mut mesh = egui::Mesh::default();
    let clear = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    let (top, bottom) = if down { (color, clear) } else { (clear, color) };
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}

#[derive(PartialEq, Clone, Copy)]
enum DabView {
    Car,
    Spectrum,
}

struct App {
    svc: &'static Service,
    root: String,
    // waterfall
    wf: Vec<Color32>,
    wf_width: usize,
    wf_head: usize,
    wf_tex: Option<TextureHandle>,
    wf_key: (usize, u64, u64, u64),
    seen: u64,
    trace: Vec<f32>,
    db_min: f32,
    db_max: f32,
    /// Zoom: Hz shown across the width (0 = whole span), centre offset from the hardware centre
    view_bw: f64,
    view_off: f64,
    // controls
    freq_text: String,
    menu: Vec<Value>,
    menu_at: Instant,
    texts: std::collections::HashMap<String, String>,
    digital: Value,
    rds: Value,
    info_at: Instant,
    error: Option<String>,
    tab: Tab,
    space: Space,
    squelch_on: bool,
    squelch: f32,
    // DAB car radio
    dab_view: DabView,
    scan: Option<Scan>,
    found: BTreeMap<String, String>,
    catalog: BTreeMap<String, Vec<(String, String)>>,
    search: String,
    slide_id: u64,
    slide_tex: Option<TextureHandle>,
    // Meteor LRPT
    lrpt: Value,
    lrpt_tex: Option<TextureHandle>,
    lrpt_packets: u64,
    lrpt_at: Instant,
    note: Option<String>,
    // FM, ADS-B, VOR, M17, decoders
    fm: spaces::Fm,
    adsb: Value,
    adsb_sel: Option<String>,
    map: geo::MapView,
    vor: Value,
    m17: Value,
    dec: decoders::Decoders,
    /// The operator's place (locator), for distances
    home: Option<(f64, f64)>,
    locator_text: String,
    /// First launch: the welcome screen
    welcome: Option<welcome::Welcome>,
    /// Settings: open, waterfall palette
    settings_open: bool,
    palette: usize,
    // tests
    shot: Option<String>,
    started: Instant,
    shot_asked: bool,
    shot_after: Duration,
}

impl App {
    fn new(cc: &eframe::CreationContext, svc: &'static Service, root: String, shot: Option<String>) -> App {
        theme(&cc.egui_ctx);
        let st = svc.state();
        let saved: Value = std::fs::read_to_string(format!("{root}/desktop_dab.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let found = serde_json::from_value(saved["found"].clone()).unwrap_or_default();
        let catalog = serde_json::from_value(saved["catalog"].clone()).unwrap_or_default();
        let opts: Value = serde_json::from_str(&svc.options_json()).unwrap_or(Value::Null);
        let loc = opts["operator"]["location"].as_str().unwrap_or("").to_string();
        let fm = spaces::Fm::load(&root);
        let prefs = settings::load(&root);
        App {
            svc,
            root,
            wf: Vec::new(),
            wf_width: 0,
            wf_head: 0,
            wf_tex: None,
            wf_key: (0, 0, 0, 0),
            seen: 0,
            trace: Vec::new(),
            db_min: prefs["dbMin"].as_f64().unwrap_or(-110.0) as f32,
            db_max: prefs["dbMax"].as_f64().unwrap_or(-30.0) as f32,
            view_bw: 0.0,
            view_off: 0.0,
            freq_text: format!("{:.6}", st[0] / 1e6),
            menu: Vec::new(),
            menu_at: Instant::now() - Duration::from_secs(10),
            texts: Default::default(),
            digital: Value::Null,
            rds: Value::Null,
            info_at: Instant::now(),
            error: None,
            tab: Tab::Radio,
            space: Space::of_mode(st[6] as usize),
            squelch_on: st[8] != 0.0,
            squelch: st[9] as f32,
            dab_view: DabView::Car,
            scan: None,
            found,
            catalog,
            search: String::new(),
            slide_id: 0,
            slide_tex: None,
            lrpt: Value::Null,
            lrpt_tex: None,
            lrpt_packets: u64::MAX,
            lrpt_at: Instant::now(),
            note: None,
            fm,
            adsb: Value::Null,
            adsb_sel: None,
            map: geo::MapView::default(),
            vor: Value::Null,
            m17: Value::Null,
            dec: decoders::Decoders::default(),
            home: geo::locator(&loc),
            locator_text: loc,
            welcome: None,
            settings_open: false,
            palette: prefs["palette"].as_u64().unwrap_or(0) as usize,
            shot,
            started: Instant::now(),
            shot_asked: false,
            shot_after: Duration::from_secs(6),
        }
    }

    fn save_dab(&self) {
        let v = json!({"found": self.found, "catalog": self.catalog});
        let _ = std::fs::create_dir_all(&self.root);
        let _ = std::fs::write(format!("{}/desktop_dab.json", self.root), v.to_string());
    }

    fn refresh_menu(&mut self, action: Option<(&str, bool, i32, f32, &str)>) {
        let (id, b, i, f, s) = action.unwrap_or(("", false, 0, 0.0, ""));
        let json = self.svc.source_menu(id, b, i, f, s);
        self.menu = serde_json::from_str::<Value>(&json).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        self.menu_at = Instant::now();
    }

    // ------------------------------------------------------------------ zoom

    /// Visible window (left Hz, width Hz) for a span and centre
    fn window(&self, center: f64, rate: f64) -> (f64, f64) {
        let vb = if self.view_bw > 0.0 { self.view_bw.min(rate) } else { rate };
        (center + self.view_off - vb / 2.0, vb)
    }

    fn clamp_view(&mut self, rate: f64) {
        if rate <= 0.0 {
            return;
        }
        if self.view_bw <= 0.0 || self.view_bw >= rate {
            self.view_bw = 0.0;
            self.view_off = 0.0;
            return;
        }
        let max_off = (rate - self.view_bw) / 2.0;
        self.view_off = self.view_off.clamp(-max_off, max_off);
    }

    /// Zoom by `factor` (< 1: in) keeping the frequency `at` at the same place on screen
    fn zoom(&mut self, factor: f64, at: f64, st: &[f64; 12]) {
        let (center, rate) = (st[1], st[2].max(1.0));
        let (left, vb) = self.window(center, rate);
        let frac = ((at - left) / vb).clamp(0.0, 1.0);
        let nvb = (vb * factor).clamp(2_000.0, rate);
        self.view_bw = nvb;
        self.view_off = at - frac * nvb + nvb / 2.0 - center;
        self.clamp_view(rate);
    }

    // ------------------------------------------------------------------ display data

    /// New FFT lines -> waterfall rows over the visible window; the whole waterfall is redone
    /// from the history when the window changes (zoom stays sharp)
    fn update_display(&mut self, width: usize, st: &[f64; 12]) {
        let (center, rate) = (st[1], st[2].max(1.0));
        let (left, vb) = self.window(center, rate);
        let h = self.svc.history().lock().unwrap();
        if h.bins == 0 {
            return;
        }
        let key = (width, h.generation, vb.to_bits(), (left - center).to_bits());
        if key != self.wf_key || width != self.wf_width {
            self.wf_key = key;
            self.wf_width = width;
            self.wf = vec![Color32::BLACK; width * WF_ROWS];
            self.wf_head = 0;
            self.seen = h.written.saturating_sub(WF_ROWS.min(h.rows) as u64);
        }
        let n = h.bins as f64;
        let b0 = (left - (center - rate / 2.0)) / rate * n;
        let b1 = b0 + vb / rate * n;
        // Zoomed out: the trace keeps the highest bin per pixel (narrow carriers stay visible),
        // the waterfall the average power (the highest of many noise bins is sand)
        let resample = |line: &[f32], out: &mut Vec<f32>, avg: bool| {
            out.clear();
            let last = line.len() - 1;
            for x in 0..width {
                let a = b0 + (b1 - b0) * x as f64 / width as f64;
                let b = b0 + (b1 - b0) * (x + 1) as f64 / width as f64;
                if b - a < 1.0 {
                    // zoomed in: interpolate between bins
                    let c = ((a + b) / 2.0 - 0.5).clamp(0.0, last as f64);
                    let (i, t) = (c.floor() as usize, (c - c.floor()) as f32);
                    let j = (i + 1).min(last);
                    out.push(line[i] * (1.0 - t) + line[j] * t);
                } else {
                    let (i, j) = ((a.floor() as usize).min(last), (b.ceil() as usize).clamp(1, line.len()));
                    let bins = &line[i..j.max(i + 1)];
                    if avg {
                        let p = bins.iter().map(|&d| 10f32.powf(d / 10.0)).sum::<f32>() / bins.len() as f32;
                        out.push(10.0 * p.max(1e-30).log10());
                    } else {
                        out.push(bins.iter().copied().fold(f32::MIN, f32::max));
                    }
                }
            }
        };
        let mut row = Vec::with_capacity(width);
        let first = self.seen.max(h.written.saturating_sub(h.rows as u64));
        let span = (self.db_max - self.db_min).max(1.0);
        for r in first..h.written {
            let off = (r % h.rows as u64) as usize * h.bins;
            resample(&h.lines[off..off + h.bins], &mut row, true);
            self.wf_head = (self.wf_head + WF_ROWS - 1) % WF_ROWS;
            let base = self.wf_head * width;
            for (x, v) in row.iter().enumerate() {
                self.wf[base + x] = settings::palette(self.palette, (v - self.db_min) / span);
            }
        }
        self.seen = h.written;
        resample(&h.latest, &mut self.trace, false);
    }

    fn waterfall_image(&self) -> ColorImage {
        let w = self.wf_width.max(1);
        let mut px = Vec::with_capacity(w * WF_ROWS);
        for i in 0..WF_ROWS {
            let r = (self.wf_head + i) % WF_ROWS;
            px.extend_from_slice(&self.wf[r * w..(r + 1) * w]);
        }
        ColorImage { size: [w, WF_ROWS], pixels: px }
    }

    // ------------------------------------------------------------------ top bar

    // ------------------------------------------------------------------ window

    /// The whole window: rounded frame (full screen: edge to edge), notch, window buttons,
    /// the spectrum card with its band bar, the control panel and the spaces
    fn draw_window(&mut self, ctx: &egui::Context, st: &[f64; 12]) {
        if ctx.input(|i| i.key_pressed(egui::Key::F11)) {
            let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
        }
        let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false) || i.viewport().maximized.unwrap_or(false));
        let radius = if full { 0.0 } else { 28.0 };
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let win = ui.max_rect();
            ui.painter().rect_filled(win, radius, BG);
            if !full {
                self.resize_edges(ui, win);
            }
            // Title strip: drag to move, double click to maximise; notch in the middle
            let strip = Rect::from_min_size(win.min, Vec2::new(win.width(), 48.0));
            let drag = ui.interact(strip, ui.id().with("titlebar"), Sense::click_and_drag());
            if drag.drag_started() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
            }
            self.notch(ui, strip, st);
            self.top_left(ui, strip, st);
            self.window_buttons(ui, ctx, strip);

            let inner = Rect::from_min_max(Pos2::new(win.left() + 16.0, strip.bottom() + 4.0), Pos2::new(win.right() - 16.0, win.bottom() - 16.0));
            // The decoders (lists, map, pictures) want room: the spectrum gives some
            // The control panel gets what it needs (more for the decoders' lists and maps), the
            // spectrum the rest; neither under its minimum in a small window
            let decoders = self.tab == Tab::Decoders && self.space == Space::Sdr;
            // The panel's content has a fixed height: more would only be empty space
            let want = if decoders { inner.height() * 0.6 } else { 312.0 };
            let bottom_h = want.min(inner.height() - 232.0).max(250.0);
            let top_h = (inner.height() - bottom_h - 12.0).max(200.0);
            let top = Rect::from_min_size(inner.min, Vec2::new(inner.width(), top_h));
            let bottom = Rect::from_min_max(Pos2::new(inner.left(), top.bottom() + 12.0), inner.max);
            let pill_w = 112.0;
            let control = Rect::from_min_max(bottom.min, Pos2::new(bottom.right() - pill_w - 12.0, bottom.bottom()));
            let pill = Rect::from_min_max(Pos2::new(bottom.right() - pill_w, bottom.top()), bottom.max);
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(top), |ui| self.top_card(ui, st));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(control), |ui| self.control_card(ui, st));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(pill), |ui| self.spaces_pill(ui, st));
        });
    }

    /// Edges of the borderless window: the cursor shows the direction, a drag resizes
    fn resize_edges(&mut self, ui: &mut egui::Ui, win: Rect) {
        use egui::viewport::ResizeDirection as D;
        let e = 6.0;
        let zones = [
            (Rect::from_min_max(win.left_top(), Pos2::new(win.left() + e * 2.0, win.top() + e * 2.0)), D::NorthWest, egui::CursorIcon::ResizeNorthWest),
            (Rect::from_min_max(Pos2::new(win.right() - e * 2.0, win.top()), Pos2::new(win.right(), win.top() + e * 2.0)), D::NorthEast, egui::CursorIcon::ResizeNorthEast),
            (Rect::from_min_max(Pos2::new(win.left(), win.bottom() - e * 2.0), Pos2::new(win.left() + e * 2.0, win.bottom())), D::SouthWest, egui::CursorIcon::ResizeSouthWest),
            (Rect::from_min_max(win.right_bottom() - Vec2::splat(e * 2.0), win.right_bottom()), D::SouthEast, egui::CursorIcon::ResizeSouthEast),
            (Rect::from_min_max(win.left_top(), Pos2::new(win.right(), win.top() + e)), D::North, egui::CursorIcon::ResizeVertical),
            (Rect::from_min_max(Pos2::new(win.left(), win.bottom() - e), win.right_bottom()), D::South, egui::CursorIcon::ResizeVertical),
            (Rect::from_min_max(win.left_top(), Pos2::new(win.left() + e, win.bottom())), D::West, egui::CursorIcon::ResizeHorizontal),
            (Rect::from_min_max(Pos2::new(win.right() - e, win.top()), win.right_bottom()), D::East, egui::CursorIcon::ResizeHorizontal),
        ];
        for (i, (rect, dir, cursor)) in zones.into_iter().enumerate() {
            let r = ui.interact(rect, ui.id().with(("edge", i)), Sense::drag());
            if r.hovered() || r.dragged() {
                ui.ctx().set_cursor_icon(cursor);
            }
            if r.drag_started() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    /// The notch at the top: RDS in FM, the station in DAB+ / DRM, else the frequency
    fn notch(&self, ui: &mut egui::Ui, strip: Rect, st: &[f64; 12]) {
        let mode = st[6] as usize;
        let ps = self.rds["ps"].as_str().unwrap_or("").trim().to_string();
        let rt = self.rds["rt"].as_str().unwrap_or("").trim().to_string();
        let station = match mode {
            DAB => self.digital["playing"].as_str().unwrap_or("").to_string(),
            9 => self.digital["station"].as_str().unwrap_or("").to_string(),
            _ => String::new(),
        };
        let freq = format!("{:.4} MHz  ·  {}", st[0] / 1e6, MODES.get(mode).unwrap_or(&""));
        let (main, sub) = if mode == 1 && !ps.is_empty() {
            (ps, if rt.is_empty() { freq } else { rt })
        } else if !station.is_empty() {
            (station, freq)
        } else {
            (freq, String::new())
        };
        let w = notch_width(strip.width());
        let rect = Rect::from_center_size(Pos2::new(strip.center().x, strip.top() + 22.0), Vec2::new(w, 44.0));
        let p = ui.painter();
        p.rect_filled(rect, egui::CornerRadius { nw: 0, ne: 0, sw: 22, se: 22 }, SURFACE);
        let t = ui.input(|i| i.time);
        if sub.is_empty() {
            marquee(p, rect.shrink2(Vec2::new(18.0, 0.0)), rect.center().y, &main, 17.0, Color32::WHITE, t);
        } else {
            marquee(p, rect.shrink2(Vec2::new(18.0, 0.0)), rect.top() + 14.0, &main, 15.0, Color32::WHITE, t);
            marquee(p, rect.shrink2(Vec2::new(18.0, 0.0)), rect.top() + 32.0, &sub, 12.0, DIM, t);
        }
    }

    /// − ▢ × in a pill at the top right
    fn window_buttons(&self, ui: &mut egui::Ui, ctx: &egui::Context, strip: Rect) {
        let rect = Rect::from_min_size(Pos2::new(strip.right() - 150.0, strip.top() + 8.0), Vec2::new(134.0, 34.0));
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(rect), |ui| {
            egui::Frame::default().fill(SURFACE).corner_radius(17.0).inner_margin(egui::Margin::symmetric(6, 2)).show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // Drawn, not glyphs: the interface font has no ▢ or ✕
                    let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    if window_icon(ui, 0, fs).on_hover_text("Réduire").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    }
                    if window_icon(ui, 1, fs).on_hover_text("Plein écran (F11)").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                    }
                    if window_icon(ui, 2, fs).on_hover_text("Fermer").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
    }

    /// The big card: spectrum + waterfall + band bar; the car radio display in DAB+, the
    /// picture in LRPT
    fn top_card(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        match self.space {
            Space::Dab if self.dab_view == DabView::Car => {
                ui.horizontal(|ui| {
                    if pill(ui, true, "🚗  Autoradio").clicked() {}
                    if pill(ui, false, "〰  Spectre").clicked() {
                        self.dab_view = DabView::Spectrum;
                    }
                });
                ui.add_space(6.0);
                self.car_head(ui, st);
            }
            Space::Lrpt => self.lrpt_view(ui, st),
            Space::Adsb => self.adsb_view(ui, st),
            _ => {
                card(ui, SURFACE, |ui| {
                    let h = ui.available_height() - 40.0;
                    ui.allocate_ui(Vec2::new(ui.available_width(), h.max(120.0)), |ui| self.spectrum(ui, st));
                    // Band bar: name, wavelength, ITU range
                    ui.horizontal(|ui| {
                        self.zoom_bar(ui, st);
                        if self.space == Space::Dab && pill(ui, false, "🚗  Autoradio").clicked() {
                            self.dab_view = DabView::Car;
                        }
                        ui.with_layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight), |ui| {
                            ui.label(RichText::new(band_info(st[0])).size(15.0).color(ON_CONTAINER));
                        });
                    });
                });
            }
        }
    }

    /// The control panel under the spectrum, by space
    fn control_card(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        card(ui, SURFACE, |ui| {
            ui.set_min_size(ui.available_size());
            match self.space {
                Space::Dab => self.car_stations(ui, st),
                Space::Fm => self.fm_panel(ui, st),
                Space::Adsb => self.adsb_panel(ui, st),
                Space::Vor => self.vor_panel(ui, st),
                _ => {
                    // Frequency and modes on the left, the tabs on the right; the decoders
                    // (lists, map, pictures) get the larger share
                    let full = ui.available_rect_before_wrap();
                    // The left column keeps a reasonable width on a wide screen: the tabs get the rest
                    let left_w = if self.tab == Tab::Decoders && self.space == Space::Sdr { (full.width() * 0.34).clamp(330.0, 430.0) } else { (full.width() * 0.46).clamp(340.0, 560.0) };
                    let left = Rect::from_min_size(full.min, Vec2::new(left_w, full.height()));
                    let right = Rect::from_min_max(Pos2::new(full.left() + left_w + 16.0, full.top()), full.max);
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(left), |ui| {
                        // Scrolls in a small window rather than cutting the modes off
                        egui::ScrollArea::vertical().id_salt("left_col").auto_shrink([false, false]).show(ui, |ui| {
                        // Frequency, play, modes
                        ui.horizontal(|ui| {
                            // The frequency is the centrepiece, as on the phone
                            let size = (ui.available_width() / 9.5).clamp(30.0, 46.0);
                            if let Some(f) = frequency_dial(ui, st[0], size) {
                                self.svc.tune(f);
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let playing = st[7] != 0.0;
                                if neu::play(ui, playing, AMBER).on_hover_text(if playing { "Arrêter" } else { "Écouter" }).clicked() {
                                    self.toggle_play(playing);
                                }
                            });
                        });
                        let mode = MODES.get(st[6] as usize).unwrap_or(&"?");
                        ui.label(RichText::new(format!("{mode} · {} · span {}", khz(st[4]), khz(st[2]))).color(DIM));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Aller à").color(DIM));
                            let r = ui.add(egui::TextEdit::singleline(&mut self.freq_text).desired_width(120.0).font(egui::TextStyle::Monospace));
                            ui.label(RichText::new("MHz").color(DIM));
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                if let Ok(mhz) = self.freq_text.replace(',', ".").trim().parse::<f64>() {
                                    self.svc.tune(mhz * 1e6);
                                }
                            }
                            if !r.has_focus() {
                                self.freq_text = format!("{:.6}", st[0] / 1e6);
                            }
                        });
                        if self.space == Space::Sdr {
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                                let m = st[6] as usize;
                                for i in SDR_MODES {
                                    if pill(ui, m == i, MODES[i]).clicked() {
                                        self.svc.set_mode(i as i32);
                                    }
                                }
                            });
                        }
                        ui.add_space(8.0);
                        });
                    });
                    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(right), |ui| {
                        // Tabs (on two lines when narrow)
                        ui.horizontal_wrapped(|ui| {
                            for (t, name) in [(Tab::Radio, "Radio"), (Tab::Receiver, "Récepteur"), (Tab::Decoders, "Décodeurs"), (Tab::Technical, "Technique")] {
                                // The decoders listen to the SDR space's sound
                                if t == Tab::Decoders && self.space != Space::Sdr {
                                    continue;
                                }
                                if pill(ui, self.tab == t, name).clicked() {
                                    self.tab = t;
                                }
                            }
                        });
                        // The decoders scroll their own lists
                        if self.tab == Tab::Decoders {
                            self.decoders_tab(ui, st);
                        } else {
                            // Sliders as long as the column allows
                            ui.spacing_mut().slider_width = (ui.available_width() - 60.0).clamp(140.0, 720.0);
                            egui::ScrollArea::vertical().id_salt("tab").auto_shrink([false, false]).show(ui, |ui| match self.tab {
                                Tab::Radio => self.radio_tab(ui, st),
                                Tab::Receiver => self.source_panel(ui),
                                Tab::Technical => self.technical_tab(ui, st),
                                Tab::Decoders => {}
                            });
                        }
                    });
                }
            }
        });
    }

    /// SDR / DAB+ / DRM / LRPT in a vertical pill; the list fades out at its edges
    fn spaces_pill(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 30.0, SURFACE);
        let inner = rect.shrink2(Vec2::new(10.0, 14.0));
        let mut chosen = None;
        ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner), |ui| {
            let out = egui::ScrollArea::vertical().id_salt("spaces").auto_shrink([false, false]).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                ui.vertical_centered_justified(|ui| {
                    ui.add_space(6.0);
                    for (sp, name) in Space::ALL {
                        let on = self.space == sp;
                        // Narrower than the list: the scroll area clips, the shadows need room
                        let w = ui.available_width() - 16.0;
                        ui.vertical_centered(|ui| {
                            if neu::button(ui, RichText::new(name).size(15.0).strong(), on, Vec2::new(w, 52.0), AMBER).clicked() {
                                chosen = Some(sp);
                            }
                        });
                        ui.add_space(8.0);
                    }
                    ui.add_space(6.0);
                });
            });
            // Fades where the list goes on, and a chevron while there is more below
            let (off, content, view) = (out.state.offset.y, out.content_size.y, out.inner_rect.height());
            let p = ui.painter();
            if off > 1.0 {
                fade(p, Rect::from_min_size(inner.min, Vec2::new(inner.width(), 26.0)), SURFACE, true);
            }
            if off + view < content - 1.0 {
                let r = Rect::from_min_max(Pos2::new(inner.left(), inner.bottom() - 30.0), inner.max);
                fade(p, r, SURFACE, false);
                let (cx, cy) = (inner.center().x, inner.bottom() - 10.0);
                p.line_segment([Pos2::new(cx - 7.0, cy - 4.0), Pos2::new(cx, cy + 3.0)], Stroke::new(2.0_f32, DIM));
                p.line_segment([Pos2::new(cx, cy + 3.0), Pos2::new(cx + 7.0, cy - 4.0)], Stroke::new(2.0_f32, DIM));
            }
        });
        if let Some(sp) = chosen {
            self.switch_space(sp, st);
        }
    }

    /// Changes the interface and the receiver mode with it
    fn switch_space(&mut self, sp: Space, st: &[f64; 12]) {
        if sp == self.space {
            return;
        }
        self.space = sp;
        if self.tab == Tab::Decoders && sp != Space::Sdr {
            self.tab = Tab::Radio;
        }
        let mode = st[6] as usize;
        match sp {
            Space::Sdr if !Space::Sdr.accepts(mode) => self.svc.set_mode(1),
            Space::Fm => {
                self.svc.set_mode(1);
                // In the broadcast band, where it was last listened to
                if !(spaces::FM_LO..=spaces::FM_HI).contains(&st[0]) {
                    self.svc.tune(self.fm.last_freq.filter(|f| (spaces::FM_LO..=spaces::FM_HI).contains(f)).unwrap_or(98.0e6));
                }
            }
            Space::Dab => self.svc.set_mode(DAB as i32),
            Space::Drm => self.svc.set_mode(9),
            Space::Lrpt => self.svc.set_mode(LRPT as i32),
            Space::Adsb => {
                self.svc.set_mode(ADSB as i32);
                self.svc.tune(spaces::ADSB_HZ);
            }
            Space::Vor => {
                self.svc.set_mode(VOR as i32);
                // The nearest beacon, else the middle of the band
                let hz = self.home.and_then(|h| geo::nearest_vors(h, 1).first().map(|b| b.0.hz)).unwrap_or(113.0e6);
                self.svc.tune(hz);
            }
            _ => {}
        }
    }

    fn radio_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let mode = st[6] as usize;
        ui.label(RichText::new("Volume").color(DIM));
        let mut vol = st[10] as f32;
        if ui.add(egui::Slider::new(&mut vol, 0.0..=1.5).show_value(false)).changed() {
            self.svc.set_volume(vol);
        }
        // Channel width, for the modes that have one
        let range = match mode {
            2 => Some((1_000.0, 30_000.0)),
            3 => Some((1_000.0, 20_000.0)),
            4 | 6 => Some((500.0, 6_000.0)),
            5 => Some((50.0, 1_000.0)),
            _ => None,
        };
        if let Some((lo, hi)) = range {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Bande passante · {}", khz(st[4]))).color(DIM));
            let mut bw = st[4] as f32;
            if ui.add(egui::Slider::new(&mut bw, lo..=hi).show_value(false)).drag_stopped() {
                self.svc.set_bandwidth(bw);
            }
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Squelch").color(DIM));
            if ui.checkbox(&mut self.squelch_on, "").changed() {
                self.svc.set_squelch(self.squelch_on, self.squelch);
            }
            ui.label(RichText::new(format!("{:.0} dB", self.squelch)).color(DIM));
        });
        if ui.add_enabled(self.squelch_on, egui::Slider::new(&mut self.squelch, -130.0..=-20.0).show_value(false)).drag_stopped() {
            self.svc.set_squelch(self.squelch_on, self.squelch);
        }
        if mode == LRPT {
            ui.add_space(8.0);
            let mut oq = self.lrpt["oqpsk"].as_bool().unwrap_or(true);
            if ui.checkbox(&mut oq, "OQPSK (Meteor-M N2-3 / N2-4)").changed() {
                self.svc.lrpt_set("oqpsk", if oq { 1.0 } else { 0.0 });
            }
            if ui.add_enabled(self.lrpt["packets"].as_u64().unwrap_or(0) > 0, egui::Button::new("💾  Enregistrer les images")).clicked() {
                let files = self.svc.lrpt_save();
                self.note = Some(if files.is_empty() { "Pas encore d'image".into() } else { format!("Enregistré :\n{files}") });
            }
            if let Some(n) = &self.note {
                ui.small(n);
            }
        }
        ui.add_space(8.0);
        self.info_panel(ui, st);
    }

    /// Everything measurable about the stream and the decoder
    fn technical_tab(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let (bins, written, rows) = {
            let h = self.svc.history().lock().unwrap();
            (h.bins, h.written, h.rows)
        };
        let ring = self.svc.audio();
        let buffered = ring.ring.lock().map(|r| r.len()).unwrap_or(0);
        let underruns = ring.underruns.load(std::sync::atomic::Ordering::Relaxed);
        let rate = st[2].max(1.0);
        let mut flow: Vec<(String, String)> = vec![
            ("Source".into(), self.svc.selected_source()),
            ("État".into(), if st[7] != 0.0 { "réception".into() } else { "arrêté".into() }),
            ("Débit IQ".into(), format!("{:.3} MS/s", rate / 1e6)),
            ("Centre".into(), format!("{:.6} MHz", st[1] / 1e6)),
            ("Fréquence".into(), format!("{:.6} MHz", st[0] / 1e6)),
            ("Écart au centre".into(), format!("{:+.1} kHz", st[3] / 1e3)),
            ("Bande du canal".into(), khz(st[4])),
            ("Niveau dans le canal".into(), format!("{:.1} dB", st[5])),
            ("FFT".into(), format!("{bins} points · {:.1} Hz/case", rate / bins.max(1) as f64)),
            ("Lignes de cascade".into(), format!("{written} reçues · {rows} gardées")),
            ("Tampon audio".into(), format!("{:.0} ms", buffered as f64 / 48.0)),
            ("Coupures audio".into(), underruns.to_string()),
        ];
        if st[6] as usize == 1 {
            flow.push(("RDS PI".into(), self.rds["pi"].as_str().unwrap_or("—").to_string()));
            flow.push(("RDS PTY".into(), self.rds["pty"].as_str().unwrap_or("—").to_string()));
        }
        let grid = |ui: &mut egui::Ui, id: &str, rows: &[(String, String)]| {
            egui::Grid::new(id).num_columns(2).spacing([18.0, 4.0]).min_row_height(20.0).striped(false).show(ui, |ui| {
                for (k, v) in rows {
                    ui.label(RichText::new(k).color(DIM));
                    ui.label(RichText::new(v).monospace());
                    ui.end_row();
                }
            });
        };
        ui.label(RichText::new("Flux").strong().color(AMBER));
        grid(ui, "flow", &flow);
        if st[6] as usize == LRPT && self.lrpt["active"].as_bool().unwrap_or(false) {
            let l = &self.lrpt;
            let chans: Vec<String> = l["channels"].as_array().map(|a| a.iter().map(|c| c.to_string()).collect()).unwrap_or_default();
            let rows = vec![
                ("Trames".to_string(), if l["locked"].as_bool().unwrap_or(false) { "accrochées".to_string() } else { "recherche".to_string() }),
                ("Porteuse".to_string(), format!("{:+.0} Hz", l["carrier"].as_f64().unwrap_or(0.0))),
                ("Ouverture de l'œil".to_string(), format!("{:.2}", l["eye"].as_f64().unwrap_or(0.0))),
                ("Modulation".to_string(), if l["oqpsk"].as_bool().unwrap_or(true) { "OQPSK".to_string() } else { "QPSK".to_string() }),
                ("Reed-Solomon".to_string(), format!("{} bonnes · {} ratées", l["framesOk"].as_u64().unwrap_or(0), l["framesBad"].as_u64().unwrap_or(0))),
                ("Paquets image".to_string(), l["packets"].as_u64().unwrap_or(0).to_string()),
                ("Canaux (APID)".to_string(), if chans.is_empty() { "—".to_string() } else { chans.join(", ") }),
                ("Lignes".to_string(), l["lines"].as_u64().unwrap_or(0).to_string()),
            ];
            ui.add_space(10.0);
            ui.label(RichText::new("Décodeur LRPT").strong().color(AMBER));
            grid(ui, "lrpt", &rows);
        }
        if let Some(status) = self.digital["status"].as_str().filter(|_| matches!(st[6] as usize, DAB | 9)) {
            ui.add_space(10.0);
            ui.label(RichText::new(if st[6] as usize == DAB { "Décodeur DAB+" } else { "Décodeur DRM" }).strong().color(AMBER));
            grid(ui, "decoder", &status_rows(status));
        }
    }

    /// ➕ ➖ ⤢ and the width shown, at the left of the band bar
    fn zoom_bar(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        if pill(ui, false, "➕").on_hover_text("Zoomer (ou molette sur le spectre)").clicked() {
            self.zoom(0.5, st[0], st);
        }
        if pill(ui, false, "➖").on_hover_text("Dézoomer").clicked() {
            self.zoom(2.0, st[0], st);
        }
        if pill(ui, self.view_bw <= 0.0, "Tout").on_hover_text("Toute la bande").clicked() {
            self.view_bw = 0.0;
            self.view_off = 0.0;
        }
        let rate = st[2].max(1.0);
        let shown = if self.view_bw > 0.0 { self.view_bw.min(rate) } else { rate };
        ui.label(RichText::new(khz(shown)).color(DIM));
    }

    fn toggle_play(&mut self, playing: bool) {
        if playing {
            self.scan = None;
            self.svc.stop();
        } else if let Err(e) = self.svc.try_start() {
            self.error = Some(e);
        }
    }

    // ------------------------------------------------------------------ spectrum

    fn spectrum(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let avail = ui.available_size();
        let width = avail.x.max(100.0) as usize;
        self.clamp_view(st[2]);
        self.update_display(width, st);
        // The curve a third of the height, the waterfall the rest (a short window keeps both readable)
        let spec_h = (avail.y * 0.32).clamp(70.0, 260.0);
        let (resp, painter) = ui.allocate_painter(Vec2::new(avail.x, spec_h), Sense::click_and_drag());
        let rect = resp.rect;
        painter.rect_filled(rect, 4.0, Color32::from_rgb(14, 15, 24));
        let span = (self.db_max - self.db_min).max(1.0);
        // A dB line every 10, 20 or 30 dB: at least 22 px apart, the label at the right
        let step = [10, 20, 30, 50].into_iter().find(|s| *s as f32 / span * rect.height() >= 22.0).unwrap_or(50);
        for db in ((self.db_min as i32 / step * step)..=(self.db_max as i32)).step_by(step as usize) {
            let y = rect.bottom() - (db as f32 - self.db_min) / span * rect.height();
            if y > rect.top() + 8.0 && y < rect.bottom() - 14.0 {
                painter.hline(rect.x_range(), y, Stroke::new(1.0_f32, Color32::from_gray(34)));
                painter.text(Pos2::new(rect.right() - 6.0, y - 2.0), egui::Align2::RIGHT_BOTTOM, format!("{db} dB"), egui::FontId::proportional(11.0), Color32::from_gray(120));
            }
        }
        let (center, rate, freq, bw) = (st[1], st[2].max(1.0), st[0], st[4]);
        let (left, vb) = self.window(center, rate);
        let fx = |f: f64| rect.left() + ((f - left) / vb) as f32 * rect.width();
        let xf = |x: f32| left + ((x - rect.left()) / rect.width()) as f64 * vb;
        // Frequency scale: a round step for the width shown
        let step = [1e3, 2e3, 5e3, 10e3, 20e3, 50e3, 100e3, 200e3, 500e3, 1e6].into_iter().find(|s| vb / s <= 10.0).unwrap_or(2e6);
        let mut f = (left / step).ceil() * step;
        while f < left + vb {
            let x = fx(f);
            painter.vline(x, rect.y_range(), Stroke::new(1.0_f32, Color32::from_gray(30)));
            painter.text(Pos2::new(x + 2.0, rect.bottom() - 2.0), egui::Align2::LEFT_BOTTOM, format!("{:.3}", f / 1e6), egui::FontId::monospace(10.0), Color32::GRAY);
            f += step;
        }
        if !self.trace.is_empty() && st[7] != 0.0 {
            let pts: Vec<Pos2> = self
                .trace
                .iter()
                .enumerate()
                .map(|(x, v)| Pos2::new(rect.left() + x as f32 * rect.width() / self.trace.len() as f32, rect.bottom() - ((v - self.db_min) / span).clamp(0.0, 1.0) * rect.height()))
                .collect();
            // Filled under the curve, the accent fading toward the bottom
            let mut mesh = egui::Mesh::default();
            for (i, p) in pts.iter().enumerate() {
                mesh.colored_vertex(*p, Color32::from_rgba_unmultiplied(246, 179, 85, 70));
                mesh.colored_vertex(Pos2::new(p.x, rect.bottom()), Color32::from_rgba_unmultiplied(246, 179, 85, 4));
                if i > 0 {
                    let k = (2 * i) as u32;
                    mesh.add_triangle(k - 2, k - 1, k);
                    mesh.add_triangle(k - 1, k + 1, k);
                }
            }
            painter.add(egui::Shape::mesh(mesh));
            painter.add(egui::Shape::line(pts, Stroke::new(1.5_f32, AMBER)));
        }
        let mode = st[6] as usize;
        let (lo, hi) = match mode {
            4 => (freq, freq + bw), // USB: passband above the dial
            6 => (freq - bw, freq), // LSB
            _ => (freq - bw / 2.0, freq + bw / 2.0),
        };
        let band = Rect::from_x_y_ranges(fx(lo).max(rect.left())..=fx(hi).min(rect.right()), rect.y_range());
        if band.width() > 0.0 {
            painter.rect_filled(band, 0.0, Color32::from_rgba_unmultiplied(246, 179, 85, 28));
        }
        painter.vline(fx(freq), rect.y_range(), Stroke::new(1.5_f32, AMBER));
        // Waterfall
        let wf_h = ui.available_height().max(50.0);
        let (wresp, wpainter) = ui.allocate_painter(Vec2::new(avail.x, wf_h), Sense::click_and_drag());
        let img = self.waterfall_image();
        match &mut self.wf_tex {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.wf_tex = Some(ui.ctx().load_texture("waterfall", img, TextureOptions::LINEAR)),
        }
        if let Some(t) = &self.wf_tex {
            wpainter.image(t.id(), wresp.rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        wpainter.vline(fx(freq), wresp.rect.y_range(), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(246, 179, 85, 160)));
        if st[7] == 0.0 {
            wpainter.text(wresp.rect.center(), egui::Align2::CENTER_CENTER, "Appuie sur ▶ pour écouter", egui::FontId::proportional(16.0), Color32::from_gray(110));
        }
        // Mouse: click tunes, wheel zooms around the pointer, drag pans
        for r in [&resp, &wresp] {
            if let Some(p) = r.interact_pointer_pos().filter(|_| r.clicked()) {
                let step = if mode == 1 { 100e3 } else { 100.0 };
                self.svc.tune((xf(p.x) / step).round() * step);
            }
            if r.dragged() {
                self.view_off -= r.drag_delta().x as f64 / rect.width() as f64 * vb;
                if self.view_bw <= 0.0 {
                    self.view_bw = rate; // panning needs a window
                }
            }
            if r.hovered() {
                let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                if scroll.abs() > 0.5 {
                    if let Some(p) = r.hover_pos() {
                        self.zoom((0.9f64).powf(scroll as f64 / 20.0), xf(p.x), st);
                    }
                }
            }
        }
    }

    // ------------------------------------------------------------------ DAB car radio

    fn dab_services(&self) -> Vec<(String, String, bool)> {
        let mut v: Vec<(String, String, bool)> = self.digital["services"]
            .as_array()
            .map(|a| a.iter().map(|s| (s["sid"].as_str().unwrap_or("").to_string(), s["label"].as_str().unwrap_or("").to_string(), s["dabPlus"].as_bool().unwrap_or(true))).collect())
            .unwrap_or_default();
        v.sort_by_key(|s| s.1.to_lowercase());
        v
    }

    /// ⏮ ⏭: previous / next station of the multiplex
    fn step_station(&self, dir: i32) {
        let list: Vec<_> = self.dab_services().into_iter().filter(|s| s.2).collect();
        if list.is_empty() {
            return;
        }
        let playing = self.digital["playing"].as_str().unwrap_or("");
        let i = list.iter().position(|s| s.1 == playing);
        let n = list.len() as i32;
        let next = match i {
            Some(i) => ((i as i32 + dir).rem_euclid(n)) as usize,
            None if dir > 0 => 0,
            None => list.len() - 1,
        };
        self.svc.dab_select(&list[next].0);
    }

    /// Next / previous channel: among the multiplexes found once there are some
    fn step_channel(&self, st: &[f64; 12], dir: i32) {
        let here = channel_at(st[0]);
        let pool: Vec<usize> = if self.found.is_empty() {
            (0..DAB_CHANNELS.len()).collect()
        } else {
            DAB_CHANNELS.iter().enumerate().filter(|(_, c)| self.found.contains_key(c.0)).map(|(i, _)| i).collect()
        };
        let pos = here.and_then(|h| pool.iter().position(|&p| p == h));
        let n = pool.len() as i32;
        let next = match pos {
            Some(p) => pool[((p as i32 + dir).rem_euclid(n)) as usize],
            None => pool[if dir > 0 { 0 } else { pool.len() - 1 }],
        };
        self.svc.tune(DAB_CHANNELS[next].1 as f64 * 1e3);
    }

    /// The scan, one step per poll
    fn run_scan(&mut self) {
        let Some(s) = &mut self.scan else { return };
        let synced = self.digital["synced"].as_bool().unwrap_or(false);
        let ensemble = self.digital["ensemble"].as_str().unwrap_or("").to_string();
        let mut advance = false;
        if s.synced_at.is_none() && s.since.elapsed() > Duration::from_millis(1300) {
            if synced {
                s.synced_at = Some(Instant::now());
            } else {
                advance = true;
            }
        }
        if let Some(t) = s.synced_at {
            if !ensemble.is_empty() && t.elapsed() > Duration::from_millis(1500) {
                let ch = DAB_CHANNELS[s.idx].0.to_string();
                s.found.insert(ch.clone(), ensemble);
                let svcs = self.digital["services"]
                    .as_array()
                    .map(|a| a.iter().map(|x| (x["sid"].as_str().unwrap_or("").to_string(), x["label"].as_str().unwrap_or("").to_string())).collect())
                    .unwrap_or_default();
                s.catalog.insert(ch, svcs);
                advance = true;
            } else if t.elapsed() > Duration::from_secs(5) {
                advance = true;
            }
        }
        if !advance {
            return;
        }
        s.idx += 1;
        s.since = Instant::now();
        s.synced_at = None;
        if s.idx < DAB_CHANNELS.len() {
            self.svc.tune(DAB_CHANNELS[s.idx].1 as f64 * 1e3);
            return;
        }
        let done = self.scan.take().unwrap();
        if done.found.is_empty() {
            self.error = Some("Aucun multiplex DAB trouvé".into());
            return;
        }
        // A scan replaces the list: no multiplex from another region left
        self.found = done.found;
        self.catalog = done.catalog;
        self.save_dab();
        if let Some(c) = DAB_CHANNELS.iter().find(|c| self.found.contains_key(c.0)) {
            self.svc.tune(c.1 as f64 * 1e3);
        }
    }

    fn start_scan(&mut self, st: &[f64; 12]) {
        if self.scan.is_some() {
            self.scan = None;
            return;
        }
        if st[7] == 0.0 {
            if let Err(e) = self.svc.try_start() {
                self.error = Some(e);
                return;
            }
        }
        self.svc.tune(DAB_CHANNELS[0].1 as f64 * 1e3);
        self.scan = Some(Scan { idx: 0, since: Instant::now(), synced_at: None, found: BTreeMap::new(), catalog: BTreeMap::new() });
    }

    /// Keeps the list of multiplexes up to date while listening
    fn learn_multiplex(&mut self, st: &[f64; 12]) {
        if self.scan.is_some() || st[6] as usize != DAB || !self.digital["synced"].as_bool().unwrap_or(false) {
            return;
        }
        let Some(ch) = channel_at(st[0]).map(|i| DAB_CHANNELS[i].0.to_string()) else { return };
        let ens = self.digital["ensemble"].as_str().unwrap_or("").to_string();
        let svcs: Vec<(String, String)> = self.dab_services().into_iter().map(|s| (s.0, s.1)).collect();
        if ens.is_empty() || svcs.is_empty() {
            return;
        }
        if self.found.get(&ch) != Some(&ens) || self.catalog.get(&ch) != Some(&svcs) {
            self.found.insert(ch.clone(), ens);
            self.catalog.insert(ch, svcs);
            self.save_dab();
        }
    }

    fn update_slide(&mut self, ctx: &egui::Context) {
        let id = self.digital["slide"].as_u64().unwrap_or(0);
        if id == self.slide_id {
            return;
        }
        self.slide_id = id;
        if id == 0 {
            self.slide_tex = None;
            return;
        }
        let bytes = self.svc.dab_slide();
        if let Ok(img) = image::load_from_memory(&bytes) {
            let rgba = img.to_rgba8();
            let ci = ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
            self.slide_tex = Some(ctx.load_texture("slide", ci, TextureOptions::LINEAR));
        }
    }

    /// The head unit: multiplex, signal, artwork, station, text, ⏮ ▶ ⏭
    fn car_head(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let playing = st[7] != 0.0;
        let d = self.digital.clone();
        let station = d["playing"].as_str().unwrap_or("").to_string();
        let here = channel_at(st[0]);
            egui::Frame::default().fill(SURFACE).corner_radius(24.0).inner_margin(24.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let where_ = format!("{} · {}", here.map(|i| DAB_CHANNELS[i].0).unwrap_or("—"), d["ensemble"].as_str().filter(|s| !s.is_empty()).unwrap_or("…"));
                    ui.label(RichText::new(where_).size(16.0).color(Color32::GRAY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let snr = d["snr"].as_f64().unwrap_or(0.0);
                        let bars = if !playing || !d["synced"].as_bool().unwrap_or(false) {
                            0
                        } else if snr < 6.0 {
                            1
                        } else if snr < 10.0 {
                            2
                        } else if snr < 15.0 {
                            3
                        } else {
                            4
                        };
                        let (r, p) = ui.allocate_painter(Vec2::new(34.0, 22.0), Sense::hover());
                        for i in 0..4 {
                            let h = 6.0 + i as f32 * 5.0;
                            let x = r.rect.left() + i as f32 * 8.0;
                            p.rect_filled(Rect::from_min_max(Pos2::new(x, r.rect.bottom() - h), Pos2::new(x + 5.0, r.rect.bottom())), 1.5, if i < bars { AMBER } else { Color32::from_gray(70) });
                        }
                        r.on_hover_text(format!("SNR {snr:.1} dB\n{}", d["status"].as_str().unwrap_or("")));
                    });
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let side = 180.0;
                    let (r, p) = ui.allocate_painter(Vec2::splat(side), Sense::hover());
                    p.rect_filled(r.rect, 20.0, SURFACE_HIGH);
                    if let Some(t) = &self.slide_tex {
                        let s = t.size_vec2();
                        let k = (side / s.x).min(side / s.y);
                        let img = Rect::from_center_size(r.rect.center(), s * k);
                        p.image(t.id(), img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    } else {
                        p.text(r.rect.center(), egui::Align2::CENTER_CENTER, "📻", egui::FontId::proportional(64.0), AMBER);
                    }
                    ui.add_space(16.0);
                    let w = ui.available_width().max(160.0);
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        let title = if !playing {
                            "Radio à l'arrêt".to_string()
                        } else if station.is_empty() {
                            "Choisis une station".to_string()
                        } else {
                            station.clone()
                        };
                        ui.label(RichText::new(title).size(34.0).strong());
                        if playing {
                            ui.label(RichText::new(d["text"].as_str().unwrap_or("")).size(18.0).color(AMBER));
                        }
                        if let Some(s) = &self.scan {
                            ui.label(RichText::new(format!("Recherche : canal {} ({}/{})", DAB_CHANNELS[s.idx].0, s.idx + 1, DAB_CHANNELS.len())).color(AMBER));
                        }
                    });
                });
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let big = |t: &str| egui::Button::new(RichText::new(t).size(28.0)).fill(SURFACE_HIGH).min_size(Vec2::new(76.0, 60.0)).corner_radius(30.0);
                    if ui.add_enabled(playing, big("⏮")).on_hover_text("Station précédente").clicked() {
                        self.step_station(-1);
                    }
                    let play = egui::Button::new(RichText::new(if playing { "⏹" } else { "▶" }).size(30.0).color(if playing { ON_CONTAINER } else { Color32::BLACK }))
                        .fill(if playing { PRIMARY_CONTAINER } else { AMBER })
                        .min_size(Vec2::new(92.0, 60.0))
                        .corner_radius(30.0);
                    if ui.add(play).clicked() {
                        self.toggle_play(playing);
                    }
                    if ui.add_enabled(playing, big("⏭")).on_hover_text("Station suivante").clicked() {
                        self.step_station(1);
                    }
                });
            });

    }

    /// Multiplex bar, search, station tiles
    fn car_stations(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        let playing = st[7] != 0.0;
        let station = self.digital["playing"].as_str().unwrap_or("").to_string();
        let here = channel_at(st[0]);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new("◀").size(20.0)).min_size(Vec2::splat(40.0))).on_hover_text("Multiplex précédent").clicked() {
                    self.step_channel(st, -1);
                }
                let label = here.map(|i| DAB_CHANNELS[i].0).unwrap_or("—");
                let ens = here.and_then(|i| self.found.get(DAB_CHANNELS[i].0)).cloned().unwrap_or_default();
                egui::ComboBox::from_id_salt("channel").selected_text(RichText::new(format!("{label}  {ens}")).size(18.0)).width(220.0).show_ui(ui, |ui| {
                    for (n, khz) in DAB_CHANNELS {
                        let t = match self.found.get(n) {
                            Some(e) => format!("{n} · {e}"),
                            None => n.to_string(),
                        };
                        if ui.selectable_label(Some(n) == here.map(|i| DAB_CHANNELS[i].0), t).clicked() {
                            self.svc.tune(khz as f64 * 1e3);
                        }
                    }
                });
                if ui.add(egui::Button::new(RichText::new("▶").size(20.0)).min_size(Vec2::splat(40.0))).on_hover_text("Multiplex suivant").clicked() {
                    self.step_channel(st, 1);
                }
                let scan_label = if self.scan.is_some() { "⏹ Arrêter" } else { "📡 Rechercher" };
                if ui.add(egui::Button::new(RichText::new(scan_label).size(16.0)).min_size(Vec2::new(120.0, 40.0))).on_hover_text("Recherche des multiplex, canal par canal").clicked() {
                    self.start_scan(st);
                }
            });
            ui.add_space(6.0);
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("🔍 Chercher une station…").desired_width(f32::INFINITY));
            ui.add_space(6.0);
            let q = self.search.trim().to_lowercase();
            let here_name = here.map(|i| DAB_CHANNELS[i].0.to_string());
            // (sid, name, channel when elsewhere, DAB+)
            let mut tiles: Vec<(String, String, Option<String>, bool)> = Vec::new();
            for (sid, label, plus) in self.dab_services() {
                if q.is_empty() || label.to_lowercase().contains(&q) {
                    tiles.push((sid, label, None, plus));
                }
            }
            if !q.is_empty() {
                for (ch, list) in &self.catalog {
                    if Some(ch) == here_name.as_ref() {
                        continue;
                    }
                    for (sid, label) in list {
                        if label.to_lowercase().contains(&q) {
                            tiles.push((sid.clone(), label.clone(), Some(ch.clone()), true));
                        }
                    }
                }
            } else if tiles.is_empty() {
                // stopped or not synced yet: the stations already known on this channel
                if let Some(list) = here_name.as_ref().and_then(|c| self.catalog.get(c)) {
                    tiles.extend(list.iter().map(|(s, l)| (s.clone(), l.clone(), here_name.clone(), true)));
                }
            }
            if tiles.is_empty() {
                let hint = if !q.is_empty() {
                    "Aucune station de ce nom dans les multiplex trouvés"
                } else if playing {
                    "Lecture de la liste des stations…"
                } else {
                    "Appuie sur ▶, ou lance une recherche"
                };
                ui.label(RichText::new(hint).color(Color32::GRAY));
            }
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(10.0);
                    for (sid, name, other, plus) in tiles {
                        let elsewhere = other.as_ref().filter(|c| Some(*c) != here_name.as_ref());
                        let current = elsewhere.is_none() && name == station;
                        let text = match elsewhere {
                            Some(ch) => format!("{name}\n{ch} · {}", self.found.get(ch).cloned().unwrap_or_default()),
                            None => name.clone(),
                        };
                        let b = egui::Button::new(RichText::new(text).size(16.0).strong().color(if current { ON_CONTAINER } else { Color32::from_gray(230) }))
                            .min_size(Vec2::new(176.0, 70.0))
                            .corner_radius(18.0)
                            .fill(if current { PRIMARY_CONTAINER } else { SURFACE_HIGH });
                        if ui.add_enabled(plus, b).clicked() {
                            self.svc.dab_select(&sid);
                            if let Some(ch) = elsewhere.and_then(|c| DAB_CHANNELS.iter().find(|x| x.0 == c.as_str())) {
                                self.svc.tune(ch.1 as f64 * 1e3);
                            }
                            if st[7] == 0.0 {
                                self.toggle_play(false);
                            }
                            self.search.clear();
                        }
                    }
                });
            });
    }

    // ------------------------------------------------------------------ Meteor LRPT

    /// New picture lines -> texture (at most every 2 s: the picture is big)
    fn update_lrpt(&mut self, ctx: &egui::Context) {
        self.lrpt = serde_json::from_str(&self.svc.lrpt_json()).unwrap_or(Value::Null);
        let packets = self.lrpt["packets"].as_u64().unwrap_or(0);
        if packets == self.lrpt_packets || self.lrpt_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.lrpt_packets = packets;
        self.lrpt_at = Instant::now();
        let px = self.svc.lrpt_image();
        let (w, h) = (px.first().copied().unwrap_or(0) as usize, px.get(1).copied().unwrap_or(0) as usize);
        if w == 0 || h == 0 || px.len() < 2 + w * h {
            return;
        }
        let pixels = px[2..2 + w * h].iter().map(|&c| {
            let c = c as u32;
            Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
        });
        let img = ColorImage { size: [w, h], pixels: pixels.collect() };
        match &mut self.lrpt_tex {
            Some(t) => t.set(img, TextureOptions::LINEAR),
            None => self.lrpt_tex = Some(ctx.load_texture("lrpt", img, TextureOptions::LINEAR)),
        }
    }

    /// Spectrum strip on top, the picture as it comes down below (newest lines kept in view)
    fn lrpt_view(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        card(ui, SURFACE, |ui| {
            ui.allocate_ui(Vec2::new(ui.available_width(), 200.0), |ui| self.spectrum(ui, st));
        });
        ui.add_space(10.0);
        card(ui, SURFACE, |ui| {
            ui.set_width(ui.available_width());
            let l = &self.lrpt;
            let locked = l["locked"].as_bool().unwrap_or(false);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Meteor-M · LRPT").size(18.0).strong());
                let (txt, col) = if st[7] == 0.0 {
                    ("arrêté", DIM)
                } else if locked {
                    ("trames accrochées", AMBER)
                } else {
                    ("recherche du signal", DIM)
                };
                ui.label(RichText::new(txt).color(col));
                ui.label(RichText::new(format!("{} lignes", l["lines"].as_u64().unwrap_or(0))).color(DIM));
            });
            match &self.lrpt_tex {
                Some(t) => {
                    let s = t.size_vec2();
                    let w = ui.available_width();
                    let h = s.y * w / s.x;
                    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                        ui.image((t.id(), Vec2::new(w, h)));
                    });
                }
                None => {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("🛰").size(48.0).color(AMBER));
                        ui.label(RichText::new(if st[7] == 0.0 { "Appuie sur ▶ au début d'un passage" } else { "L'image apparaît dès que les trames sont accrochées" }).color(DIM));
                    });
                }
            }
        });
    }

    // ------------------------------------------------------------------ side panel

    /// The source's settings, built from the engine's menu (combo, checkbox, slider, text)
    fn source_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading(format!("Récepteur : {}", self.svc.selected_source()));
        let mut action: Option<(String, bool, i32, f32, String)> = None;
        for w in self.menu.clone() {
            let id = w["id"].as_str().unwrap_or("").to_string();
            let label = w["label"].as_str().unwrap_or("");
            match w["t"].as_str().unwrap_or("") {
                "combo" => {
                    let items: Vec<String> = w["items"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
                    let cur = w["value"].as_i64().unwrap_or(0) as usize;
                    egui::ComboBox::from_label(label).selected_text(items.get(cur).cloned().unwrap_or_default()).show_ui(ui, |ui| {
                        for (i, it) in items.iter().enumerate() {
                            if ui.selectable_label(i == cur, it).clicked() {
                                action = Some((id.clone(), false, i as i32, 0.0, String::new()));
                            }
                        }
                    });
                }
                "checkbox" => {
                    let mut v = w["value"].as_bool().unwrap_or(false);
                    if ui.checkbox(&mut v, label).changed() {
                        action = Some((id, v, 0, 0.0, String::new()));
                    }
                }
                "slider_float" => {
                    let mut v = w["value"].as_f64().unwrap_or(0.0) as f32;
                    let (lo, hi) = (w["min"].as_f64().unwrap_or(0.0) as f32, w["max"].as_f64().unwrap_or(1.0) as f32);
                    let dis = w["disabled"].as_bool().unwrap_or(false);
                    ui.label(label);
                    if ui.add_enabled(!dis, egui::Slider::new(&mut v, lo..=hi)).drag_stopped() {
                        action = Some((id, false, 0, v, String::new()));
                    }
                }
                "input_text" => {
                    let entry = self.texts.entry(id.clone()).or_insert_with(|| w["value"].as_str().unwrap_or("").to_string());
                    ui.label(label);
                    let r = ui.text_edit_singleline(entry);
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some((id.clone(), false, 0, 0.0, entry.clone()));
                    }
                }
                "text" => {
                    ui.small(w["value"].as_str().unwrap_or(""));
                }
                _ => {}
            }
        }
        if let Some((id, b, i, f, s)) = action {
            self.refresh_menu(Some((&id, b, i, f, &s)));
        }
    }

    fn info_panel(&mut self, ui: &mut egui::Ui, st: &[f64; 12]) {
        match st[6] as usize {
            M17 => self.m17_card(ui),
            1 => {
                ui.heading("RDS");
                let ps = self.rds["ps"].as_str().unwrap_or("");
                let rt = self.rds["rt"].as_str().unwrap_or("");
                ui.label(RichText::new(if ps.is_empty() { "—" } else { ps }).size(22.0).strong());
                ui.label(rt);
            }
            9 => {
                ui.heading("DRM");
                let d = &self.digital;
                ui.label(RichText::new(d["station"].as_str().unwrap_or("Recherche…")).size(22.0).strong());
                ui.label(d["info"].as_str().unwrap_or(""));
                ui.label(d["text"].as_str().unwrap_or(""));
            }
            _ => {}
        }
        if matches!(st[6] as usize, DAB | 9) {
            if let Some(s) = self.digital["status"].as_str() {
                ui.separator();
                ui.small(s);
            }
        }
    }
}

impl eframe::App for App {
    /// A transparent window background: the rounded corners of the floating window show the
    /// desktop behind (the window draws its own rounded fill; edge to edge when maximised)
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let st = self.svc.state();
        // The mode changed elsewhere (a recording, the receiver): the space follows
        if !self.space.accepts(st[6] as usize) {
            self.space = Space::of_mode(st[6] as usize);
        }
        // A recording plays its own band: a frequency outside it comes back to its centre
        if st[7] != 0.0 && st[2] > 0.0 && (st[0] - st[1]).abs() > st[2] / 2.0 && self.svc.selected_source() == "Fichier IQ" {
            self.svc.tune(st[1]);
        }
        if self.menu_at.elapsed() > Duration::from_secs(2) {
            self.refresh_menu(None);
        }
        let every = if self.scan.is_some() || self.fm.progress.is_some() { 200 } else { 700 };
        if self.info_at.elapsed() > Duration::from_millis(every) {
            self.info_at = Instant::now();
            self.digital = serde_json::from_str(&self.svc.digital_json()).unwrap_or(Value::Null);
            self.rds = serde_json::from_str(&self.svc.rds_json()).unwrap_or(Value::Null);
            let e = self.svc.source_error();
            if !e.is_empty() && st[7] == 0.0 {
                self.error = Some(e);
            }
            self.run_scan();
            self.learn_multiplex(&st);
            self.update_slide(ctx);
            if st[6] as usize == LRPT {
                self.update_lrpt(ctx);
            }
            match self.space {
                Space::Fm => self.fm_watch(&st),
                Space::Adsb => self.adsb = serde_json::from_str(&self.svc.adsb_json()).unwrap_or(Value::Null),
                Space::Vor => self.vor = serde_json::from_str(&self.svc.vor_json()).unwrap_or(Value::Null),
                _ => {}
            }
            if st[6] as usize == M17 {
                self.m17 = serde_json::from_str(&self.svc.m17_json()).unwrap_or(Value::Null);
            }
        }
        if self.tab == Tab::Decoders && self.space == Space::Sdr {
            self.poll_decoders(ctx);
        }
        self.draw_window(ctx, &st);
        self.settings_window(ctx);
        self.welcome_screen(ctx);
        if let Some(e) = self.error.clone() {
            egui::Window::new("Réception").collapsible(false).show(ctx, |ui| {
                ui.label(e);
                if ui.button("OK").clicked() {
                    self.error = None;
                }
            });
        }
        // --shot: photograph the window after 6 s, save it as PNG, quit
        if let Some(path) = self.shot.clone() {
            if !self.shot_asked && self.started.elapsed() > self.shot_after {
                self.shot_asked = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let img = ctx.input(|i| {
                i.raw.events.iter().find_map(|e| match e {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = img {
                let rgb: Vec<u8> = img.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
                let _ = std::fs::write(&path, littlesdr::lrpt::image::png(img.size[0], img.size[1], 3, &rgb));
                self.svc.stop();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }
}
