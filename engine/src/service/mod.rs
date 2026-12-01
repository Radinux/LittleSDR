//! The engine as a service for the app: one receiver at a time (source + DSP thread),
//! the display spectrum, the sound for the platform's output, the state the UI polls, the
//! settings (persisted as JSON in the app's folder) and every decoder's JSON. Platform-free:
//! the Android module (JNI, AAudio, Vulkan) and tests sit on top of it.

pub mod cty;
pub mod fft;
pub mod sources;

use crate::audio::{AudioSink, RingShared, RingSink};
use crate::dsp::Frame;
use crate::engine::{Engine, EngineCtl, Mode};
use crate::source::{self, IqBlock, SourceConfig, SourceCtl, SourceHandle};
use fft::{DisplayFft, FftHistory};
use serde_json::{json, Value};
use sources::{Change, Handles, SourceSettings};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The app's demodulator numbering (SDR++'s, kept): NFM, WFM, AM, DSB, USB, CW, LSB, RAW, then
/// ours: DAB, DRM, LRPT, ADS-B, VOR, M17
pub fn mode_of(i: i32) -> Mode {
    match i {
        0 => Mode::Nfm,
        1 => Mode::Wfm,
        4 => Mode::Usb,
        5 => Mode::Cw,
        6 => Mode::Lsb,
        8 => Mode::Dab,
        9 => Mode::Drm,
        10 => Mode::Lrpt,
        11 => Mode::Adsb,
        12 => Mode::Vor,
        13 => Mode::M17,
        _ => Mode::Am,
    }
}

/// What the digital receivers hand out once (programme text, slideshow, DRM text), kept
/// for the UI until the station changes
#[derive(Default)]
struct Digital {
    label: String,
    slide: Vec<u8>,
    /// MOT content name of the slide ("logo.png", "cover_1234.jpg"...)
    slide_name: String,
    slide_id: u64,
    drm_text: String,
}

/// Shared with the DSP thread
struct Shared {
    digital: Mutex<Digital>,
    engine: Mutex<Engine>,
    hist: Mutex<FftHistory>,
    display: Mutex<Display>,
    squelch: Mutex<(bool, f32)>,
    /// Rate and centre of the latest block (f64 bits)
    rate: AtomicU64,
    center: AtomicU64,
    /// The server's own spectrum when it sends one (KiwiSDR): what the display covers (centre,
    /// span) and when its last line came. The display follows it instead of the received IQ.
    wide: Mutex<Option<(f64, f64, Instant)>>,
    /// That server spectrum's controls, while the source has one
    wide_ctl: Mutex<Option<Arc<dyn crate::source::WideSpectrum>>>,
}

impl Shared {
    /// The server spectrum's frame (centre, span), while its lines keep coming
    fn wide_frame(&self) -> Option<(f64, f64)> {
        self.wide.lock().unwrap().filter(|w| w.2.elapsed() < Duration::from_secs(3)).map(|w| (w.0, w.1))
    }
}

struct Display {
    fft: DisplayFft,
    smoothing: f32,
    peak_decay: f32,
}

struct Running {
    src: SourceHandle,
    worker: JoinHandle<()>,
    stop: Arc<AtomicBool>,
    handles: Handles,
}

struct Inner {
    root: String,
    kind: String,
    settings: SourceSettings,
    usb_fd: Option<i32>,
    mode_idx: i32,
    freq: f64,
    center: f64,
    bandwidth: [f64; 12],
    volume: f32,
    options: Value,
    running: Option<Running>,
    last_save: Instant,
    view: (f64, f64),
    /// A remote receiver's position (KiwiSDR, SpyServer), told by the app: distances (FT8,
    /// ADS-B) are measured from the antenna, not from the operator. Not saved.
    remote_pos: Option<(f64, f64)>,
    /// RTTY text decoded so far (the app shows the end of it)
    rtty_text: String,
}

pub struct Service {
    inner: Mutex<Inner>,
    shared: Arc<Shared>,
    /// The ring the platform's audio callback reads, for the whole life of the app
    pub audio: Arc<RingShared>,
}

static SERVICE: OnceLock<Service> = OnceLock::new();

pub fn service() -> Option<&'static Service> {
    SERVICE.get()
}

fn default_options() -> Value {
    json!({
        "input": {"decimation": 1, "dcBlocking": false, "invertIQ": false, "offset": 0.0},
        "fft": {"size": 4096, "rate": 25.0, "window": 2, "smoothing": 0.4, "peakHold": false, "peakDecay": 10.0},
        "audio": {"device": 0, "latency": 4},
        "operator": {"location": "", "callsign": ""},
        "recorder": {"path": ""},
        "demod": {"nb": false, "nbLevel": 8.0, "nr": false, "nrLevel": 12.0, "anotch": false, "stereo": true, "snapInterval": 1000.0},
    })
}

impl Service {
    /// Once at start: the app's folder (settings), and the FFT size of the display
    pub fn init(root: &str, fft_size: usize) -> &'static Service {
        cty::load(&format!("{root}/res/cty/cty.dat"));
        SERVICE.get_or_init(|| {
            let cfg: Value = std::fs::read_to_string(format!("{root}/littlesdr.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
            let mut options = default_options();
            if let Some(o) = cfg.get("options").and_then(Value::as_object) {
                for (k, v) in o {
                    if let (Some(dst), Some(src)) = (options.get_mut(k).and_then(Value::as_object_mut), v.as_object()) {
                        for (kk, vv) in src {
                            dst.insert(kk.clone(), whole(vv.clone()));
                        }
                    }
                }
            }
            if fft_size > 0 && cfg.get("options").is_none() {
                options["fft"]["size"] = json!(fft_size);
            }
            let fsz = options["fft"]["size"].as_f64().unwrap_or(4096.0) as usize;
            let mode_idx = cfg.get("mode").and_then(Value::as_i64).unwrap_or(1) as i32;
            let freq = cfg.get("freq").and_then(Value::as_f64).unwrap_or(100e6);
            let mut bandwidth = [0.0; 12];
            for (i, b) in bandwidth.iter_mut().enumerate() {
                *b = mode_of(i as i32).default_bandwidth().unwrap_or(0.0);
            }
            if let Some(bw) = cfg.get("bandwidth").and_then(Value::as_array) {
                for (i, v) in bw.iter().enumerate().take(12) {
                    if let Some(x) = v.as_f64() {
                        bandwidth[i] = x;
                    }
                }
            }
            let volume = cfg.get("volume").and_then(Value::as_f64).unwrap_or(0.8) as f32;
            let mut engine = Engine::new(mode_of(mode_idx), freq);
            engine.control(&EngineCtl::Volume(volume));
            let sq = cfg.get("squelch").and_then(Value::as_array).map(|a| (a[0].as_bool().unwrap_or(false), a[1].as_f64().unwrap_or(-60.0) as f32)).unwrap_or((false, -60.0));
            let shared = Arc::new(Shared {
                digital: Mutex::new(Digital::default()),
                engine: Mutex::new(engine),
                hist: Mutex::new(FftHistory::new(fsz)),
                display: Mutex::new(Display {
                    fft: DisplayFft::new(fsz, options["fft"]["rate"].as_f64().unwrap_or(25.0) as f32, options["fft"]["window"].as_f64().unwrap_or(2.0) as i32),
                    smoothing: options["fft"]["smoothing"].as_f64().unwrap_or(0.4) as f32,
                    peak_decay: options["fft"]["peakDecay"].as_f64().unwrap_or(10.0) as f32,
                }),
                squelch: Mutex::new(sq),
                rate: AtomicU64::new(0),
                center: AtomicU64::new(freq.to_bits()),
                wide: Mutex::new(None),
                wide_ctl: Mutex::new(None),
            });
            let audio = RingSink::new(48_000.0, 160.0).shared;
            let svc = Service {
                inner: Mutex::new(Inner {
                    root: root.to_string(),
                    kind: cfg.get("source").and_then(Value::as_str).filter(|k| sources::available().any(|s| s == *k)).unwrap_or("RTL-SDR").to_string(),
                    settings: cfg.get("sources").map(SourceSettings::from_json).unwrap_or_default(),
                    usb_fd: None,
                    mode_idx,
                    freq,
                    center: cfg.get("center").and_then(Value::as_f64).unwrap_or(freq),
                    bandwidth,
                    volume,
                    options,
                    running: None,
                    last_save: Instant::now(),
                    view: (0.0, 0.0),
                    remote_pos: None,
                    rtty_text: String::new(),
                }),
                shared,
                audio,
            };
            svc.apply_options();
            svc
        })
    }

    fn save(&self, i: &mut Inner) {
        i.last_save = Instant::now();
        let sq = *self.shared.squelch.lock().unwrap();
        let v = json!({
            "source": i.kind, "freq": i.freq, "center": i.center, "mode": i.mode_idx, "volume": i.volume,
            "bandwidth": i.bandwidth.to_vec(), "squelch": [sq.0, sq.1],
            "sources": i.settings.to_json(), "options": i.options,
        });
        let _ = std::fs::create_dir_all(&i.root);
        let _ = std::fs::write(format!("{}/littlesdr.json", i.root), v.to_string());
    }

    // ------------------------------------------------------------------ sources

    pub fn source_names(&self) -> Vec<String> {
        sources::available().map(|s| s.to_string()).collect()
    }

    pub fn selected_source(&self) -> String {
        self.inner.lock().unwrap().kind.clone()
    }

    pub fn select_source(&self, name: &str) {
        if !sources::available().any(|s| s == name) {
            return;
        }
        let was = self.stop();
        let mut i = self.inner.lock().unwrap();
        i.kind = name.to_string();
        self.save(&mut i);
        drop(i);
        if was {
            self.start();
        }
    }

    pub fn set_usb_device(&self, fd: Option<i32>) {
        self.inner.lock().unwrap().usb_fd = fd;
    }

    /// The settings form of the selected source, after applying an action if `id` is set
    pub fn source_menu(&self, id: &str, b: bool, idx: i32, f: f32, s: &str) -> String {
        let mut restart = false;
        {
            let mut i = self.inner.lock().unwrap();
            if !id.is_empty() {
                let kind = i.kind.clone();
                let info = i.running.as_ref().map(|r| r.handles.info()).unwrap_or_default();
                let change = sources::apply(&kind, &mut i.settings, &info, id, b, idx, f, s);
                let ctl = |c: SourceCtl| {
                    if let Some(r) = &i.running {
                        let _ = r.src.ctl.send(c);
                    }
                };
                match change {
                    Change::Rate(r) => ctl(SourceCtl::Rate(r as u32)),
                    Change::Gain(g) => ctl(SourceCtl::Gain(g)),
                    Change::BiasTee(on) => ctl(SourceCtl::BiasTee(on)),
                    Change::Amp(on) => ctl(SourceCtl::Amp(on)),
                    Change::DirectSampling(m) => ctl(SourceCtl::DirectSampling(m)),
                    Change::Restart => restart = i.running.is_some(),
                    Change::None => {}
                }
                self.save(&mut i);
            }
        }
        if restart {
            self.stop();
            self.start();
        }
        let i = self.inner.lock().unwrap();
        let info = i.running.as_ref().map(|r| r.handles.info()).unwrap_or_default();
        sources::menu(&i.kind, &i.settings, &info, i.usb_fd.is_some()).to_string()
    }

    pub fn kiwi_set_site(&self, host_port: &str) {
        let restart = {
            let mut i = self.inner.lock().unwrap();
            i.settings.kiwi_site = host_port.to_string();
            self.save(&mut i);
            i.kind == "KiwiSDR" && i.running.is_some()
        };
        if restart {
            self.stop();
            self.start();
        }
    }

    // ------------------------------------------------------------------ playback

    /// Receiving: started, and the source has not stopped by itself
    pub fn is_playing(&self) -> bool {
        self.inner.lock().unwrap().running.as_ref().is_some_and(|r| !r.src.thread.is_finished())
    }

    /// Why the source stopped by itself (empty if it did not)
    pub fn source_error(&self) -> String {
        let i = self.inner.lock().unwrap();
        i.running.as_ref().and_then(|r| r.src.error.lock().unwrap().clone()).unwrap_or_default()
    }

    /// Opens the source and starts the DSP thread. Err: why it could not start.
    pub fn start(&self) -> bool {
        self.try_start().is_ok()
    }

    pub fn try_start(&self) -> Result<(), String> {
        let mut i = self.inner.lock().unwrap();
        if i.running.as_ref().is_some_and(|r| r.src.thread.is_finished()) {
            // The source gave up on its own (refused, unplugged): clear it, start afresh
            drop(i);
            self.stop();
            i = self.inner.lock().unwrap();
        }
        if i.running.is_some() {
            return Ok(());
        }
        let kind = i.kind.clone();
        let (src, handles) = sources::open(&kind, &i.settings, i.usb_fd)?;
        let mode = mode_of(i.mode_idx);
        // A recording covers only its own band: tuned outside it, nothing would be heard.
        // Into the band (its centre) unless the frequency is already in it.
        if let Some((_, info)) = &handles.file {
            i.center = info.center;
            if (i.freq - info.center).abs() > 0.45 * info.rate {
                i.freq = info.center;
                self.shared.engine.lock().unwrap().control(&EngineCtl::Tune(info.center));
            }
        }
        let mut rate = i.settings.rate(&kind);
        if let (Some(r), true) = (mode.own_rate(), own_rate_source(&kind)) {
            rate = r;
        }
        if rate > 0.0 && (i.center - i.freq).abs() > 0.45 * rate {
            i.center = plan_center(i.freq, rate, mode);
        }
        let cfg = SourceConfig {
            rate: rate as u32,
            center: i.center as u64,
            gain: i.settings.gain(&kind),
            direct_sampling: if kind == "RTL-SDR" { i.settings.direct_sampling } else { 0 },
            bias_tee: i.settings.bias_tee && matches!(kind.as_str(), "RTL-SDR" | "RTL-TCP" | "Airspy" | "HackRF" | "SDRplay" | "SoapySDR"),
        };
        let (tx, rx) = sync_channel::<IqBlock>(64);
        let src = source::spawn(src, cfg, tx);
        // The server's waterfall: first around the frequency, a broadcast band wide (~1 MHz)
        let wf = handles.wide.clone();
        let line = handles.line;
        if let Some(w) = &wf {
            w.set_view(i.freq, 1e6);
        }
        *self.shared.wide.lock().unwrap() = None;
        *self.shared.wide_ctl.lock().unwrap() = wf.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let sh = self.shared.clone();
        let st = stop.clone();
        let lat = 40.0 * i.options["audio"]["latency"].as_f64().unwrap_or(4.0).clamp(1.0, 10.0);
        let mut sink = RingSink::with_shared(self.audio.clone(), 48_000.0, lat);
        self.audio.clear();
        let worker = std::thread::Builder::new()
            .name("dsp".into())
            .spawn(move || {
                let mut out: Vec<Frame> = Vec::new();
                let mut rows: Vec<Vec<f32>> = Vec::new();
                // A server spectrum in its own scale (SpyServer) is brought to the local one:
                // the offset between both where they overlap (median: the noise floor), kept
                // up to date a few times a second. Until known, the local spectrum is shown.
                let relative = wf.as_ref().is_some_and(|w| w.relative());
                let mut cal_fft = DisplayFft::new(1024, 4.0, 2);
                let mut cal_rows: Vec<Vec<f32>> = Vec::new();
                let mut cal: Option<f32> = None;
                let mut last_wide: Option<crate::source::kiwisdr::WfRow> = None;
                loop {
                    let block = match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(b) => b,
                        Err(RecvTimeoutError::Timeout) if !st.load(Ordering::Relaxed) => continue,
                        _ => break,
                    };
                    sh.rate.store(block.rate.to_bits(), Ordering::Relaxed);
                    sh.center.store(block.center.to_bits(), Ordering::Relaxed);
                    {
                        let mut d = sh.display.lock().unwrap();
                        rows.clear();
                        // The server's own lines (KiwiSDR waterfall), brought to the display's
                        // bins; the frame they cover becomes the display's
                        let wide = wf.as_ref().map(|w| w.take_rows()).unwrap_or_default();
                        if relative {
                            if let Some(r) = wide.last() {
                                last_wide = Some(r.clone());
                            }
                            cal_rows.clear();
                            cal_fft.feed(&block.samples, block.rate, &mut cal_rows);
                            if let (Some(local), Some(r)) = (cal_rows.last(), &last_wide) {
                                // Noise per bin follows the bin's width: brought to the display
                                // FFT's bins (the local spectrum it would show)
                                let bins = 10.0 * (d.fft.size as f32 / local.len() as f32).log10();
                                if let Some(est) = wide_offset(local, block.center, block.rate, r).map(|e| e - bins) {
                                    cal = Some(cal.map_or(est, |c| c * 0.8 + est * 0.2));
                                }
                            }
                        }
                        let shift = if relative { cal } else { wf.as_ref().map(|w| w.shift_db()) };
                        for r in wide.iter().filter(|_| shift.is_some()) {
                            let shift = shift.unwrap_or(0.0);
                            let size = d.fft.size;
                            let n = r.dbm.len();
                            if n < 2 {
                                continue;
                            }
                            let row: Vec<f32> = (0..size)
                                .map(|k| {
                                    let x = (k as f64 + 0.5) / size as f64 * n as f64 - 0.5;
                                    let i = (x.floor().max(0.0) as usize).min(n - 2);
                                    let f = (x - i as f64).clamp(0.0, 1.0) as f32;
                                    r.dbm[i] * (1.0 - f) + r.dbm[i + 1] * f + shift
                                })
                                .collect();
                            rows.push(row);
                            let span = r.bin_hz * n as f64;
                            *sh.wide.lock().unwrap() = Some((r.start + span / 2.0, span, Instant::now()));
                        }
                        // Else (or once they stop) the spectrum of what is received
                        // (a tuner's sound is not a spectrum: its band map stands in)
                        if sh.wide_frame().is_none() && !line {
                            d.fft.feed(&block.samples, block.rate, &mut rows);
                        }
                        let (sm, fall, size) = (d.smoothing, d.peak_decay / d.fft.rate, d.fft.size);
                        drop(d);
                        let mut h = sh.hist.lock().unwrap();
                        if h.bins != size {
                            h.resize(size);
                        }
                        for r in &rows {
                            h.push(r, sm, fall);
                        }
                    }
                    let (rate, center) = (block.rate, block.center);
                    out.clear();
                    let (lo, hi, off) = {
                        let mut e = sh.engine.lock().unwrap();
                        if line {
                            e.process_line(block, &mut out);
                        } else {
                            e.process(block, &mut out);
                        }
                        let (label, slide, _) = e.take_dab_news();
                        let text = e.take_drm_text();
                        if label.is_some() || slide.is_some() || text.is_some() {
                            let mut d = sh.digital.lock().unwrap();
                            if let Some(l) = label {
                                d.label = l.trim().to_string();
                            }
                            if let Some(s) = slide {
                                d.slide = s.data;
                                d.slide_name = s.name;
                                d.slide_id += 1;
                            }
                            if let Some(t) = text {
                                d.drm_text = t.trim().to_string();
                            }
                        }
                        let (lo, hi) = e.channel();
                        (lo, hi, e.frequency() - center)
                    };
                    let (sq_on, sq_lvl) = *sh.squelch.lock().unwrap();
                    // The level in the display's frame (the server's when it sends its spectrum)
                    let (span, off) = match sh.wide_frame() {
                        Some((c, s)) => (s, off + center - c),
                        None => (rate, off),
                    };
                    if sq_on && sh.hist.lock().unwrap().level(span, off + lo, off + hi) < sq_lvl {
                        out.iter_mut().for_each(|f| *f = Frame::default());
                    }
                    sink.write(&out);
                }
            })
            .map_err(|e| e.to_string())?;
        i.running = Some(Running { src, worker, stop, handles });
        Ok(())
    }

    /// Stops the receiver; true if it was running
    pub fn stop(&self) -> bool {
        let r = {
            let mut i = self.inner.lock().unwrap();
            self.save(&mut i);
            i.running.take()
        };
        let Some(r) = r else { return false };
        let _ = r.src.ctl.send(SourceCtl::Stop);
        r.stop.store(true, Ordering::Relaxed);
        let _ = r.src.thread.join();
        let _ = r.worker.join();
        self.audio.clear();
        // The server's waterfall ends with its source (its connection closes with the handle)
        *self.shared.wide_ctl.lock().unwrap() = None;
        *self.shared.wide.lock().unwrap() = None;
        true
    }

    /// The ring the platform's audio callback reads
    pub fn audio(&self) -> Arc<RingShared> {
        self.audio.clone()
    }

    // ------------------------------------------------------------------ tuning

    fn retune(&self, i: &mut Inner, freq: f64) {
        let mode = mode_of(i.mode_idx);
        let rate = f64::from_bits(self.shared.rate.load(Ordering::Relaxed));
        let rate = if rate > 0.0 { rate } else { i.settings.rate(&i.kind) };
        let fixed = i.kind == "Fichier IQ";
        // A tuner is tuned by every change of frequency
        let tuner = i.running.as_ref().is_some_and(|r| r.handles.line);
        if tuner {
            i.center = freq;
            if let Some(r) = &i.running {
                let _ = r.src.ctl.send(SourceCtl::Center(freq as u64));
            }
        } else if !fixed && rate > 0.0 && needs_retune(freq, i.center, rate, mode) {
            i.center = page_center(freq, i.freq, i.center, rate, mode);
            if let Some(r) = &i.running {
                let _ = r.src.ctl.send(SourceCtl::Center(i.center as u64));
            }
        }
        if (freq - i.freq).abs() > 1.0 {
            self.clear_digital();
        }
        // The server's spectrum follows a frequency that leaves it
        if let (Some((c, span)), Some(w)) = (self.shared.wide_frame(), self.shared.wide_ctl.lock().unwrap().clone()) {
            if (freq - c).abs() > span * 0.48 {
                // Stepping along: the next page, the frequency near its near side; a jump: centred
                let ahead = if (freq - i.freq).abs() < span * 0.25 { (freq - c).signum() * span * 0.4 } else { 0.0 };
                w.set_view(freq + ahead, span);
            }
        }
        i.freq = freq;
        let mut e = self.shared.engine.lock().unwrap();
        e.control(&EngineCtl::Tune(freq));
        drop(e);
        if i.last_save.elapsed() > Duration::from_secs(2) {
            self.save(i);
        }
    }

    pub fn tune(&self, hz: f64) {
        let mut i = self.inner.lock().unwrap();
        self.retune(&mut i, hz);
    }

    /// Moves the hardware centre, the tuned frequency with it
    pub fn tune_center(&self, hz: f64) {
        let mut i = self.inner.lock().unwrap();
        if i.kind != "Fichier IQ" {
            i.center = hz;
            if let Some(r) = &i.running {
                let _ = r.src.ctl.send(SourceCtl::Center(hz as u64));
            }
        }
        self.retune(&mut i, hz);
    }

    pub fn set_view(&self, bw: f64, offset: f64) {
        self.inner.lock().unwrap().view = (bw, offset);
        // With the server's spectrum, the view picks what it sends: zoomed well in, a finer
        // zoom on that part; asked wider than what is shown, a wider one
        if let (Some((c, span)), Some(w)) = (self.shared.wide_frame(), self.shared.wide_ctl.lock().unwrap().clone()) {
            // In: a finer step below 45 % of the span; out: a wider one as soon as the view
            // passes the span (the app caps the view there, so it never goes far past it)
            if bw > 0.0 && (bw < span * 0.45 || bw > span * 1.01) {
                w.set_view(c + offset, bw);
            }
        }
    }

    /// What the UI polls: [vfo, centre, span, vfo offset, channel width, level dB, mode,
    /// playing, squelch on, squelch level, volume, server spectrum (1: the frame is a server's,
    /// whose zoom changes the span)]
    pub fn state(&self) -> [f64; 12] {
        let i = self.inner.lock().unwrap();
        let rate = f64::from_bits(self.shared.rate.load(Ordering::Relaxed));
        let span = if rate > 0.0 { rate } else { i.settings.rate(&i.kind) };
        let center = if i.running.is_some() && rate > 0.0 { f64::from_bits(self.shared.center.load(Ordering::Relaxed)) } else { i.center };
        // The display's frame: the server's spectrum when it sends one (KiwiSDR, whole HF band
        // or a zoom on it), else the received band
        let (center, span, wide) = match self.shared.wide_frame() {
            Some((c, s)) if i.running.is_some() => (c, s, 1.0),
            _ => (center, span, 0.0),
        };
        let (lo, hi, bw) = {
            let e = self.shared.engine.lock().unwrap();
            let (lo, hi) = e.channel();
            (lo, hi, hi - lo)
        };
        let off = i.freq - center;
        let level = self.shared.hist.lock().unwrap().level(span, off + lo, off + hi) as f64;
        let (sq_on, sq) = *self.shared.squelch.lock().unwrap();
        [i.freq, center, span, off, bw, level, i.mode_idx as f64, i.running.as_ref().is_some_and(|r| !r.src.thread.is_finished()) as u8 as f64, sq_on as u8 as f64, sq as f64, i.volume as f64, wide]
    }

    // ------------------------------------------------------------------ demodulator

    pub fn set_mode(&self, m: i32) {
        let mut i = self.inner.lock().unwrap();
        let was = mode_of(i.mode_idx).own_rate();
        i.mode_idx = m;
        let mode = mode_of(m);
        self.clear_digital();
        let bw = i.bandwidth[(m as usize).min(11)];
        {
            let mut e = self.shared.engine.lock().unwrap();
            e.control(&EngineCtl::Mode(mode));
            if bw > 0.0 && mode.default_bandwidth().is_some() {
                e.control(&EngineCtl::Bandwidth(bw));
            }
        }
        // A tuner demodulates FM or AM itself
        if let Some(x) = i.running.as_ref().and_then(|r| r.handles.xdr.as_ref()) {
            x.set_fm(matches!(mode, Mode::Wfm | Mode::Nfm));
        }
        // DAB and ADS-B need their own sample rate on an RTL-SDR or an SDRplay
        if own_rate_source(&i.kind) && mode.own_rate() != was {
            let rate = mode.own_rate().unwrap_or_else(|| i.settings.rate(&i.kind));
            if let Some(r) = &i.running {
                let _ = r.src.ctl.send(SourceCtl::Rate(rate as u32));
            }
        }
        let f = i.freq;
        self.retune(&mut i, f);
        self.save(&mut i);
    }

    pub fn set_bandwidth(&self, hz: f32) {
        let mut i = self.inner.lock().unwrap();
        let m = (i.mode_idx as usize).min(11);
        if mode_of(i.mode_idx).default_bandwidth().is_none() {
            return; // fixed (FM, digital)
        }
        i.bandwidth[m] = hz as f64;
        self.shared.engine.lock().unwrap().control(&EngineCtl::Bandwidth(hz as f64));
        self.save(&mut i);
    }

    pub fn set_squelch(&self, on: bool, level: f32) {
        *self.shared.squelch.lock().unwrap() = (on, level);
    }

    pub fn set_volume(&self, v: f32) {
        let mut i = self.inner.lock().unwrap();
        i.volume = v;
        self.shared.engine.lock().unwrap().control(&EngineCtl::Volume(v));
    }

    pub fn estimate_bandwidth(&self, min: f64, max: f64) -> f32 {
        let i = self.inner.lock().unwrap();
        let rate = f64::from_bits(self.shared.rate.load(Ordering::Relaxed));
        let center = f64::from_bits(self.shared.center.load(Ordering::Relaxed));
        self.shared.hist.lock().unwrap().occupied(rate, i.freq - center, min, max)
    }

    // ------------------------------------------------------------------ options

    pub fn options_json(&self) -> String {
        let i = self.inner.lock().unwrap();
        let mut o = i.options.clone();
        let e = self.shared.engine.lock().unwrap();
        o["demod"]["demod"] = json!(format!("{:?}", e.mode()));
        o["demod"]["stereoAllowed"] = json!(e.mode() == Mode::Wfm);
        o["demod"]["nbAllowed"] = json!(true);
        // Noise reduction and automatic notch work on the sound: analogue modes only
        o["demod"]["nrAllowed"] = json!(!matches!(e.mode(), Mode::Lrpt | Mode::Dab | Mode::Drm | Mode::Adsb | Mode::Vor));
        o["demod"]["deempAllowed"] = json!(false);
        o["demod"]["ifnrAllowed"] = json!(false);
        o["fft"]["peakHold"] = json!(self.shared.hist.lock().unwrap().peak_hold);
        o.to_string()
    }

    fn apply_options(&self) {
        let i = self.inner.lock().unwrap();
        let o = &i.options;
        let mut e = self.shared.engine.lock().unwrap();
        e.control(&EngineCtl::Stereo(o["demod"]["stereo"].as_bool().unwrap_or(true)));
        let nb = o["demod"]["nb"].as_bool().unwrap_or(false);
        e.control(&EngineCtl::Blanker(nb, o["demod"]["nbLevel"].as_f64().map(|v| v as f32)));
        // NR: spectral noise reduction of the sound; AN: automatic notch (whistles, carriers)
        e.control(&EngineCtl::Param("nr".into(), "db".into(), o["demod"]["nrLevel"].as_f64().unwrap_or(12.0) as f32));
        e.control(&EngineCtl::Filter("nr".into(), o["demod"]["nr"].as_bool().unwrap_or(false)));
        e.control(&EngineCtl::Filter("anotch".into(), o["demod"]["anotch"].as_bool().unwrap_or(false)));
        let loc = o["operator"]["location"].as_str().unwrap_or("");
        e.ft8.home = i.remote_pos.or_else(|| crate::ft8::message::grid_latlon(loc));
        match e.ft8.home {
            Some((lat, lon)) => {
                e.control(&EngineCtl::Adsb("lat".into(), lat));
                e.control(&EngineCtl::Adsb("lon".into(), lon));
            }
            None => e.control(&EngineCtl::Adsb("nohome".into(), 0.0)),
        }
        let path = o["recorder"]["path"].as_str().unwrap_or("");
        if !path.is_empty() {
            e.rec.set_path(path);
            e.out_dir = path.into(); // LRPT pictures go with the recordings
        }
        drop(e);
        self.shared.hist.lock().unwrap().peak_hold = o["fft"]["peakHold"].as_bool().unwrap_or(false);
    }

    pub fn set_option(&self, key: &str, v: f64) {
        let mut i = self.inner.lock().unwrap();
        let Some((group, name)) = key.split_once('.') else { return };
        if !i.options[group].is_object() {
            return;
        }
        let val = match (group, name) {
            ("fft", "peakHold") | ("input", "dcBlocking") | ("input", "invertIQ") | ("demod", "nb") | ("demod", "nr") | ("demod", "anotch") | ("demod", "stereo") => json!(v != 0.0),
            // Whole numbers stay integers: the app reads size, window, latency... as Int
            _ if v.fract() == 0.0 && v.abs() < 1e15 => json!(v as i64),
            _ => json!(v),
        };
        i.options[group][name] = val;
        if group == "fft" {
            let o = &i.options["fft"];
            let mut d = self.shared.display.lock().unwrap();
            if name == "size" || name == "window" || name == "rate" {
                d.fft = DisplayFft::new(o["size"].as_f64().unwrap_or(4096.0) as usize, o["rate"].as_f64().unwrap_or(25.0) as f32, o["window"].as_f64().unwrap_or(2.0) as i32);
            }
            d.smoothing = o["smoothing"].as_f64().unwrap_or(0.4).clamp(0.0, 0.95) as f32;
            d.peak_decay = o["peakDecay"].as_f64().unwrap_or(10.0) as f32;
        }
        self.save(&mut i);
        drop(i);
        self.apply_options();
    }

    pub fn set_option_string(&self, key: &str, v: &str) {
        let mut i = self.inner.lock().unwrap();
        if key == "receiver.position" {
            // "lat,lon" of a remote receiver, "" for the operator's own locator
            i.remote_pos = v.split_once(',').and_then(|(a, b)| Some((a.trim().parse().ok()?, b.trim().parse().ok()?)));
            drop(i);
            self.apply_options();
            return;
        }
        match key {
            "operator.location" => i.options["operator"]["location"] = json!(v),
            "operator.callsign" => i.options["operator"]["callsign"] = json!(v),
            "recorder.path" => i.options["recorder"]["path"] = json!(v),
            _ => return,
        }
        self.save(&mut i);
        drop(i);
        self.apply_options();
    }

    // ------------------------------------------------------------------ decoders

    pub fn with_engine<T>(&self, f: impl FnOnce(&mut Engine) -> T) -> T {
        f(&mut self.shared.engine.lock().unwrap())
    }

    /// RTTY decoder: "enabled" (0/1), "clear" (the text), else a decoder setting: shift, baud,
    /// center (audio Hz), rev (-1 auto, 0 normal, 1 reversed), ita2, sql
    pub fn rtty_set(&self, key: &str, v: f64) {
        let mut i = self.inner.lock().unwrap();
        match key {
            "clear" => i.rtty_text.clear(),
            "enabled" => self.with_engine(|e| e.control(&EngineCtl::Rtty(v != 0.0))),
            _ => self.with_engine(|e| e.control(&EngineCtl::RttyParam(key.into(), v))),
        }
    }

    /// RTTY state, with the text decoded since the start (its last 4000 characters)
    pub fn rtty_json(&self) -> String {
        let mut i = self.inner.lock().unwrap();
        let mut e = self.shared.engine.lock().unwrap();
        let mode = e.mode();
        let Some(r) = e.rtty.as_mut() else {
            return json!({"enabled": false, "text": i.rtty_text, "mode": format!("{mode:?}")}).to_string();
        };
        let t = r.take_text();
        i.rtty_text.push_str(&t);
        let n = i.rtty_text.chars().count();
        if n > 4000 {
            i.rtty_text = i.rtty_text.chars().skip(n - 4000).collect();
        }
        json!({
            "enabled": true, "text": i.rtty_text, "mode": format!("{mode:?}"),
            "baud": r.baud, "shift": r.shift, "center": r.center,
            "polarity": match r.polarity { crate::rtty::Polarity::Auto => -1, crate::rtty::Polarity::Normal => 0, _ => 1 },
            "reversed": r.decoding() == crate::rtty::Polarity::Reversed,
            "ita2": r.ita2, "squelch": r.squelch, "open": r.open(), "tones": r.tones(),
        })
        .to_string()
    }

    pub fn ft8_json(&self) -> String {
        self.with_engine(|e| e.ft8.json())
    }
    pub fn ft8_set(&self, k: &str, v: f64) {
        self.with_engine(|e| e.ft8.set(k, v));
    }
    pub fn cw_json(&self) -> String {
        self.with_engine(|e| e.cw_json())
    }
    pub fn cw_set(&self, k: &str, v: f64) {
        self.with_engine(|e| e.cw.set(k, v));
    }
    pub fn rec_json(&self) -> String {
        self.with_engine(|e| e.rec.json())
    }
    pub fn rec_set(&self, k: &str, v: f64) {
        self.with_engine(|e| e.rec.set(k, v));
    }
    pub fn sstv_json(&self) -> String {
        self.with_engine(|e| e.sstv.json())
    }
    pub fn sstv_set(&self, k: &str, v: f64) {
        self.with_engine(|e| e.sstv.set(k, v));
    }
    /// [width, height, ARGB...]
    pub fn sstv_image(&self, which: i32) -> Vec<i32> {
        self.with_engine(|e| {
            let (px, w, h) = e.sstv.image(which);
            let mut v = Vec::with_capacity(px.len() + 2);
            v.push(w as i32);
            v.push(h as i32);
            v.extend(px.iter().map(|&p| p as i32));
            v
        })
    }
    pub fn rds_json(&self) -> String {
        // A tuner decodes RDS itself
        if let Some(x) = self.inner.lock().unwrap().running.as_ref().and_then(|r| r.handles.xdr.clone()) {
            return x.rds_json();
        }
        self.with_engine(|e| e.rds_json())
    }

    /// Has the hardware scan the band (a tuner): false when the source has no such scan
    pub fn band_scan(&self) -> bool {
        self.shared.wide_ctl.lock().unwrap().clone().is_some_and(|w| w.scan())
    }

    /// A hardware band scan is running
    pub fn band_scanning(&self) -> bool {
        self.shared.wide_ctl.lock().unwrap().clone().is_some_and(|w| w.scanning())
    }

    /// Span of the display (Hz): the stream's rate, else the configured one
    pub fn sample_rate(&self) -> f64 {
        if let Some((_, span)) = self.shared.wide_frame() {
            return span;
        }
        let r = f64::from_bits(self.shared.rate.load(Ordering::Relaxed));
        if r > 0.0 {
            return r;
        }
        let i = self.inner.lock().unwrap();
        i.settings.rate(&i.kind)
    }

    /// One numeric option ("audio", "device")
    pub fn option(&self, group: &str, name: &str) -> f64 {
        self.inner.lock().unwrap().options[group][name].as_f64().unwrap_or(0.0)
    }

    // ------------------------------------------------------------------ digital radio, satellites

    fn clear_digital(&self) {
        let mut d = self.shared.digital.lock().unwrap();
        let id = d.slide_id;
        *d = Digital { slide_id: id, ..Default::default() };
    }

    /// DAB+ or DRM reception: ensemble and services, station, texts, quality
    pub fn digital_json(&self) -> String {
        self.with_engine(|e| {
            let d = self.shared.digital.lock().unwrap();
            if let Some(rx) = e.dab() {
                let services: Vec<Value> = rx
                    .services()
                    .iter()
                    .filter(|s| !s.label.trim().is_empty())
                    .map(|s| json!({"sid": format!("{:04X}", s.sid), "label": s.label.trim(), "dabPlus": s.ascty == 63}))
                    .collect();
                // Bit rate of the service being played (kbit/s, EEP sub-channels only; 0: unknown)
                let bitrate = rx
                    .playing()
                    .and_then(|s| s.subch)
                    .and_then(|c| rx.fic.ensemble.subchannels.get(&c))
                    .and_then(|c| c.bitrate())
                    .unwrap_or(0);
                // Service following: where else the service being played (or asked for) is
                let sid = rx.playing().map(|s| s.sid).or_else(|| rx.wanted_id().and_then(|w| u32::from_str_radix(w, 16).ok()));
                let e = &rx.fic.ensemble;
                let af: Vec<u32> = sid.map(|s| e.alternatives(s)).unwrap_or_default();
                let fm: Vec<u32> = sid.map(|s| e.fm_alternatives(s)).unwrap_or_default();
                json!({
                    "kind": "dab", "synced": rx.ofdm.locked(), "snr": rx.ofdm.stats.snr_db,
                    "sid": sid.map(|s| format!("{s:04X}")), "af": af, "fm": fm,
                    "ensemble": rx.fic.ensemble.label.trim(), "services": services,
                    "playing": rx.playing().map(|s| s.label.trim().to_string()), "bitrate": bitrate,
                    "text": d.label, "slide": if d.slide.is_empty() { 0 } else { d.slide_id }, "slideName": d.slide_name, "status": rx.describe(),
                })
            } else if let Some(rx) = e.drm() {
                json!({"kind": "drm", "synced": rx.synced(), "quality": rx.quality(), "station": rx.label(), "info": rx.station(), "text": d.drm_text, "status": rx.status()})
            } else {
                json!({"kind": "none"})
            }
        })
        .to_string()
    }

    /// DAB: plays a service of the ensemble (SId in hex, or its name)
    pub fn dab_select(&self, what: &str) {
        self.clear_digital();
        self.with_engine(|e| e.control(&EngineCtl::DabSelect(what.to_string())));
    }

    /// DAB slideshow picture (JPEG or PNG bytes), empty if none
    pub fn dab_slide(&self) -> Vec<u8> {
        self.shared.digital.lock().unwrap().slide.clone()
    }

    /// Meteor LRPT: lock, frames, picture progress
    pub fn lrpt_json(&self) -> String {
        self.with_engine(|e| match e.lrpt() {
            Some(dec) => {
                let f = &dec.framer.stats;
                let ch = dec.imager.channels();
                let lines = ch.first().and_then(|&c| dec.imager.channel(c)).map_or(0, |c| c.1);
                json!({
                    "active": true, "locked": dec.framer.locked(), "carrier": dec.demod.freq_hz(), "eye": dec.demod.eye(),
                    "oqpsk": dec.demod.oqpsk, "framesOk": f.rs_ok, "framesBad": f.rs_fail, "packets": dec.imager.decoded,
                    "channels": ch, "lines": lines,
                })
            }
            None => json!({"active": false}),
        })
        .to_string()
    }

    /// The LRPT picture so far: [width, height, ARGB...]; colour (channels 64 + 65) when there
    pub fn lrpt_image(&self) -> Vec<i32> {
        self.with_engine(|e| {
            let Some(dec) = e.lrpt() else { return vec![0, 0] };
            let im = &dec.imager;
            let argb = |r: u8, g: u8, b: u8| (0xFF00_0000u32 | (r as u32) << 16 | (g as u32) << 8 | b as u32) as i32;
            let (w, h, px): (usize, usize, Vec<i32>) = match (im.channel(64), im.channel(65)) {
                (Some((w, h, b)), Some((_, h2, g))) => {
                    let h = h.min(h2);
                    (w, h, (0..w * h).map(|k| argb(g[k], g[k], b[k])).collect())
                }
                _ => match im.channels().first().and_then(|&c| im.channel(c)) {
                    Some((w, h, p)) => (w, h, p.iter().map(|&v| argb(v, v, v)).collect()),
                    None => return vec![0, 0],
                },
            };
            let mut v = Vec::with_capacity(px.len() + 2);
            v.push(w as i32);
            v.push(h as i32);
            v.extend(px);
            v
        })
    }

    /// Writes the LRPT pictures (PNG, with the recordings); the files, one per line
    pub fn lrpt_save(&self) -> String {
        self.with_engine(|e| e.save_lrpt(None)).join("\n")
    }

    /// ADS-B: aircraft in view, with their recent tracks (for the map)
    pub fn m17_json(&self) -> String {
        self.with_engine(|e| e.m17_json())
    }

    pub fn vor_json(&self) -> String {
        self.with_engine(|e| e.vor_json())
    }

    pub fn adsb_json(&self) -> String {
        self.with_engine(|e| e.adsb_json(true))
    }

    /// ADS-B setting: "clear"; "lat" / "lon" (receiver position, also set from the locator)
    pub fn adsb_set(&self, key: &str, v: f64) {
        self.with_engine(|e| e.control(&EngineCtl::Adsb(key.into(), v)));
    }

    pub fn lrpt_set(&self, key: &str, v: f64) {
        if key == "oqpsk" {
            self.with_engine(|e| e.control(&EngineCtl::LrptOqpsk(v != 0.0)));
        }
    }

    /// The display data for the renderer
    pub fn history(&self) -> &Mutex<FftHistory> {
        &self.shared.hist
    }

    /// FM broadcast stations in the band shown: channels of the 100 kHz grid (87.5 - 108 MHz)
    /// standing 12 dB out of the noise floor, each the strongest of its neighbours (a station
    /// spreads over ±100 kHz). (frequency, level dB)
    pub fn fm_stations(&self) -> Vec<(f64, f32)> {
        let i = self.inner.lock().unwrap();
        let running = i.running.is_some();
        drop(i);
        if !running {
            return Vec::new();
        }
        let rate = f64::from_bits(self.shared.rate.load(Ordering::Relaxed));
        let center = f64::from_bits(self.shared.center.load(Ordering::Relaxed));
        let (center, span) = self.shared.wide_frame().unwrap_or((center, rate));
        let h = self.shared.hist.lock().unwrap();
        if span <= 0.0 || h.written == 0 || h.latest.is_empty() {
            return Vec::new();
        }
        let mut v = h.latest.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        let floor = v[v.len() / 2];
        let lo = ((center - span * 0.45).max(87.5e6) / 100e3).ceil() as i64;
        let hi = ((center + span * 0.45).min(108.0e6) / 100e3).floor() as i64;
        let ch: Vec<(f64, f32)> = (lo..=hi)
            .map(|c| {
                let f = c as f64 * 100e3;
                (f, h.level(span, f - center - 40e3, f - center + 40e3))
            })
            .collect();
        (0..ch.len())
            .filter(|&k| {
                let l = ch[k].1;
                l > floor + 12.0 && (k == 0 || l >= ch[k - 1].1) && (k + 1 == ch.len() || l > ch[k + 1].1)
            })
            .map(|k| ch[k])
            .collect()
    }

    /// View (width shown, centre offset) as the UI set it
    pub fn view(&self) -> (f64, f64) {
        self.inner.lock().unwrap().view
    }
}

/// 8192.0 -> 8192: settings saved by 1.0 / 1.1.0 kept every number as a decimal, which the
/// app cannot read into its integer fields (the whole options parse failed: defaults shown)
fn whole(v: Value) -> Value {
    match v.as_f64() {
        Some(x) if v.is_f64() && x.fract() == 0.0 && x.abs() < 1e15 => json!(x as i64),
        _ => v,
    }
}

/// Receivers that can take the exact rate DAB / ADS-B want (others are resampled)
fn own_rate_source(kind: &str) -> bool {
    matches!(kind, "RTL-SDR" | "RTL-TCP" | "HackRF" | "SDRplay" | "SoapySDR")
}

/// Hardware centre for a frequency: off the DC spike of wide receivers
pub fn plan_center(freq: f64, rate: f64, mode: Mode) -> f64 {
    if rate >= 1e6 && !mode.fills_band() {
        freq - 250e3
    } else {
        freq
    }
}

/// dB to add to a server spectrum line `r` to match the local one (`local`: a line over
/// `rate` around `center`): the median difference over the part both cover, the middle 80 %
/// of the local band (its edges roll off)
fn wide_offset(local: &[f32], center: f64, rate: f64, r: &crate::source::kiwisdr::WfRow) -> Option<f32> {
    let n = local.len();
    if n < 16 || r.dbm.is_empty() || r.bin_hz <= 0.0 {
        return None;
    }
    let mut d: Vec<f32> = (n / 10..n * 9 / 10)
        .filter_map(|k| {
            let f = center + ((k as f64 + 0.5) / n as f64 - 0.5) * rate;
            let x = (f - r.start) / r.bin_hz;
            (x >= 0.0 && (x as usize) < r.dbm.len()).then(|| local[k] - r.dbm[x as usize])
        })
        .collect();
    if d.len() < n / 4 {
        return None;
    }
    d.sort_by(|a, b| a.total_cmp(b));
    Some(d[d.len() / 2])
}

/// Hardware centre once the frequency leaves the band. Stepping along it (joystick, wheel),
/// the band turns a page: the frequency comes in near the side it left by, the rest of the new
/// band ahead of it. A jump (typed frequency, preset, memory) is centred as usual.
pub fn page_center(freq: f64, prev: f64, center: f64, rate: f64, mode: Mode) -> f64 {
    let d = freq - center;
    let edge = rate * 0.45 - mode.half_band();
    if mode.fills_band() || d.abs() <= edge || (freq - prev).abs() > rate * 0.25 {
        return plan_center(freq, rate, mode);
    }
    let back = (edge - rate * 0.05).max(0.0);
    freq + d.signum() * back
}

/// The channel must fit in the clean part of the band, clear of the DC spike
pub fn needs_retune(freq: f64, center: f64, rate: f64, mode: Mode) -> bool {
    let d = (freq - center).abs();
    if mode.fills_band() {
        return d > 1.0;
    }
    let edge = rate * 0.45 - mode.half_band();
    let guard = if rate >= 1e6 { mode.half_band() + 5e3 } else { 0.0 };
    d > edge || d < guard
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stepping past the band's edge turns a page (the frequency near the side it came in by);
    /// a jump is centred
    #[test]
    fn band_pages() {
        let (rate, m) = (192_000.0, Mode::Am);
        let edge = rate * 0.45 - m.half_band();
        // Up by one 5 kHz step past the upper edge
        let f = 7_000_000.0 + edge + 1_000.0;
        let c = page_center(f, f - 5_000.0, 7_000_000.0, rate, m);
        assert!(c > f && !needs_retune(f, c, rate, m), "centre {c} for {f}");
        assert!((c - f) > rate * 0.3, "the frequency near the lower side of the new band");
        // Down
        let f = 7_000_000.0 - edge - 1_000.0;
        let c = page_center(f, f + 5_000.0, 7_000_000.0, rate, m);
        assert!(c < f && (f - c) > rate * 0.3 && !needs_retune(f, c, rate, m));
        // A jump: centred as before
        assert_eq!(page_center(9_000_000.0, 7_000_000.0, 7_000_000.0, rate, m), plan_center(9_000_000.0, rate, m));
        // Wide receiver: clear of the DC spike too
        let (rate, f) = (2.4e6, 100e6 + 2.4e6 * 0.45);
        let c = page_center(f, f - 100e3, 100e6, rate, Mode::Wfm);
        assert!(!needs_retune(f, c, rate, Mode::Wfm));
    }

    /// The whole service on a recorded IQ file: start, tune, state, sound, display, stop
    #[test]
    fn plays_a_file() {
        let dir = std::env::temp_dir().join(format!("littlesdr-svc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 1 s of a 1 kHz AM tone at +20 kHz in a 192 kS/s file
        let path = dir.join("2026-11-20_12-00-00_baseband_7000000Hz_192kHz.wav");
        let rate = 192_000u32;
        let mut d = Vec::new();
        let n = rate;
        d.extend_from_slice(b"RIFF");
        d.extend_from_slice(&(36 + n * 4).to_le_bytes());
        d.extend_from_slice(b"WAVEfmt ");
        for v in [16u32.to_le_bytes(), [1, 0, 2, 0], rate.to_le_bytes(), (rate * 4).to_le_bytes(), [4, 0, 16, 0]] {
            d.extend_from_slice(&v);
        }
        d.extend_from_slice(b"data");
        d.extend_from_slice(&(n * 4).to_le_bytes());
        for k in 0..n {
            let t = k as f64 / rate as f64;
            let a = 0.3 * (1.0 + 0.5 * (2.0 * std::f64::consts::PI * 1000.0 * t).sin());
            let p = 2.0 * std::f64::consts::PI * 20_000.0 * t;
            d.extend_from_slice(&((a * p.cos() * 32767.0) as i16).to_le_bytes());
            d.extend_from_slice(&((a * p.sin() * 32767.0) as i16).to_le_bytes());
        }
        std::fs::write(&path, d).unwrap();
        let svc = Service::init(dir.to_str().unwrap(), 2048);
        svc.select_source("Fichier IQ");
        svc.source_menu("file_path", false, 0, 0.0, path.to_str().unwrap());
        svc.set_mode(2);
        svc.tune(7_020_000.0);
        assert!(svc.start(), "start");
        std::thread::sleep(Duration::from_millis(700));
        let st = svc.state();
        assert_eq!((st[0], st[1], st[2], st[7]), (7_020_000.0, 7_000_000.0, 192_000.0, 1.0), "{st:?}");
        assert!(st[5] > -40.0, "level {}", st[5]);
        let mut buf = vec![0f32; 2 * 4800];
        let ring = svc.audio();
        std::thread::sleep(Duration::from_millis(300));
        ring.read(&mut buf, 2);
        let rms = (buf.iter().map(|x| x * x).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(rms > 0.01, "sound rms {rms}");
        assert!(svc.history().lock().unwrap().written > 5);
        assert!(svc.source_menu("", false, 0, 0.0, "").contains("file_path"));
        assert!(svc.stop());
        assert!(dir.join("littlesdr.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
