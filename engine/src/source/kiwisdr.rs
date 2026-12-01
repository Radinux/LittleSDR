//! KiwiSDR receiver over the network: 12 kHz of IQ (20.25 kHz on wideband servers) around
//! the tuned frequency, 0-30 MHz, anywhere in the world.
//!
//! Protocol (WebSocket "/kiwi/<ms>/SND"): a few "SET ..." text commands, then "SND" binary
//! packets: 3 bytes "SND", flags (0x08 = IQ), sequence (4), S-meter (2), GPS header (10), then
//! 512 IQ pairs in 16-bit big-endian. "MSG" packets carry the state (sample rate, too busy,
//! password needed ...).
//!
//! Some servers accept only their own web page: their admin allows no channel to other
//! applications ("ext_api_nchans" = 0), and the server sends "too_busy=0" then closes about
//! 10 s in. That is the admin's choice; such servers are reported as refusing applications.
//!
//! Playout, as SDR++ (Brown) does it: the network thread only fills a buffer; a feeder hands
//! the engine 1/60 s of samples at a time on a steady clock, twice as fast while more than
//! 2 s are buffered, starts again cleanly after an underflow, and the oldest samples go past
//! 3 s. Network bursts and stalls no longer reach the sound. Each block carries a monotonic
//! stream time (capture time, ~0.5 s before arrival) so FT8 slots fall on the right seconds.

use super::ws::{Message, WebSocket};
use super::{IqBlock, Source, SourceConfig, SourceCtl};
use crate::dsp::C32;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Start of the error when a KiwiSDR turns applications away (the app remembers those servers)
pub const KIWI_REFUSED: &str = "Pas de place pour les applications";

/// IQ passband requested from the server (Hz each side), as SDR++
const HALF_BAND: f64 = 7_000.0;
/// Buffer the feeder aims below (s): above, it plays twice as fast to catch up
const NETWORK_BUFFER_S: f64 = 2.0;
/// Samples waited for before playing (after the start, a retune or an underflow): 1/4 s
/// absorbs the usual jitter (SDR++ waits for 200 samples only, and stutters more)
const PREBUFFER_S: f64 = 0.25;
/// Time from capture on the server to arrival here, for the stream time (SDR++: 500 ms)
const LATENCY_S: f64 = 0.5;

/// What the network thread fills and the feeder empties
struct Playout {
    buf: VecDeque<C32>,
    rate: f64,
    center: f64,
    /// Wall time (s) the newest samples arrived
    arrived: f64,
}

fn wall_s() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Hands the buffered samples to the engine on a steady clock (SDR++'s feeder thread)
fn feeder(play: Arc<Mutex<Playout>>, out: SyncSender<IqBlock>, stop: Arc<AtomicBool>) {
    let mut next: Option<Instant> = None;
    // Stream time of the next sample to hand out (UTC s)
    let mut stream_t: Option<f64> = None;
    while !stop.load(Ordering::Relaxed) {
        let (len, rate) = {
            let p = play.lock().unwrap();
            (p.buf.len(), p.rate)
        };
        let chunk = (rate / 60.0).round().max(1.0) as usize; // 200 samples at 12 kHz
        match next {
            None => {
                if (len as f64) < PREBUFFER_S * rate {
                    std::thread::sleep(Duration::from_millis(16));
                    continue; // waiting for the initial batch
                }
                next = Some(Instant::now());
            }
            Some(t) => {
                if let Some(d) = t.checked_duration_since(Instant::now()) {
                    std::thread::sleep(d);
                }
            }
        }
        let (samples, left, center, est) = {
            let mut p = play.lock().unwrap();
            if p.buf.len() < chunk {
                (Vec::new(), 0, p.center, 0.0)
            } else {
                // Capture time of this chunk's first sample, from when the buffer's end arrived
                let est = p.arrived - LATENCY_S - p.buf.len() as f64 / rate;
                let s: Vec<C32> = p.buf.drain(..chunk).collect();
                (s, p.buf.len(), p.center, est)
            }
        };
        if samples.is_empty() {
            next = None; // underflow: wait for a new batch
            continue;
        }
        let period = chunk as f64 / rate;
        let step = if left as f64 > NETWORK_BUFFER_S * rate { period / 2.0 } else { period };
        next = next.map(|t| t + Duration::from_secs_f64(step));
        // Stream time only moves forward (SDR++): jumps ahead after a gap, never back
        let t = match stream_t {
            Some(t) if t >= est => t,
            _ => est,
        };
        stream_t = Some(t + period);
        if out.send(IqBlock { samples, rate, center, settle_ms: 0.0, time: Some(t) }).is_err() {
            return;
        }
    }
}

#[derive(Default, Debug, Clone)]
pub struct KiwiStatus {
    pub connected: bool,
    pub rate: f64,
    pub message: String,
    /// S-meter (dBm) from the server
    pub rssi: f32,
}

pub struct KiwiSdr {
    /// "host:port" (port 8073 if left out)
    pub site: String,
    pub password: String,
    pub status: Arc<Mutex<KiwiStatus>>,
    /// Session number in the URLs ("/kiwi/<n>/SND"): the waterfall shares it, so the server
    /// pairs it with this sound connection (some refuse a lone waterfall)
    pub session: u128,
}

/// A new session number (milliseconds since 1970, as the KiwiSDR web page uses)
pub fn new_session() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

impl KiwiSdr {
    pub fn new(site: &str) -> KiwiSdr {
        KiwiSdr { site: site.trim().trim_start_matches("http://").trim_end_matches('/').to_string(), password: String::new(), status: Arc::default(), session: new_session() }
    }
}

fn tune_cmd(freq: f64) -> String {
    format!("SET mod=iq low_cut={:.0} high_cut={:.0} freq={:.3}", -HALF_BAND, HALF_BAND, freq / 1000.0)
}

/// "key=value key2=value2" of a MSG packet
fn msg_value<'a>(msg: &'a str, key: &str) -> Option<&'a str> {
    msg.split(' ').find_map(|kv| kv.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
}

impl Source for KiwiSdr {
    fn name(&self) -> String {
        format!("KiwiSDR {}", self.site)
    }

    fn run(self: Box<Self>, cfg: SourceConfig, out: SyncSender<IqBlock>, ctl: Receiver<SourceCtl>) -> Result<(), String> {
        let (host, port) = match self.site.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().map_err(|_| format!("bad port in {}", self.site))?),
            None => (self.site.clone(), 8073u16),
        };
        let st = self.status.clone();
        let set_msg = |m: &str| st.lock().unwrap().message = m.to_string();
        set_msg("connexion…");
        let ms = self.session;
        let mut ws = WebSocket::connect(&host, port, &format!("/kiwi/{ms}/SND"), Duration::from_secs(8))?;
        let center = cfg.center as f64;
        for c in [
            format!("SET auth t=kiwi p={}", if self.password.is_empty() { "#" } else { &self.password }),
            "SET AR OK in=12000 out=48000".to_string(),
            "SERVER DE CLIENT LittleSDR SND".to_string(),
            "SET compression=0".to_string(),
            // The server's AGC, as its web page does (a fixed gain overloads on strong stations)
            "SET agc=1 hang=0 thresh=-100 slope=6 decay=1000 manGain=50".to_string(),
            "SET squelch=0 max=0".to_string(),
            tune_cmd(center),
        ] {
            ws.send_text(&c)?;
        }
        st.lock().unwrap().connected = true;
        set_msg("connecté, en attente des données");
        let play = Arc::new(Mutex::new(Playout { buf: VecDeque::new(), rate: 12_000.0, center, arrived: wall_s() }));
        let stop = Arc::new(AtomicBool::new(false));
        let feed = {
            let (play, stop) = (play.clone(), stop.clone());
            std::thread::Builder::new().name("kiwi feeder".into()).spawn(move || feeder(play, out, stop)).map_err(|e| e.to_string())?
        };
        let r = self.receive(&mut ws, &ctl, &play, center);
        stop.store(true, Ordering::Relaxed);
        let _ = feed.join();
        st.lock().unwrap().connected = false;
        r
    }
}

impl KiwiSdr {
    /// Network side: commands, server messages, sound packets into the playout buffer
    fn receive(&self, ws: &mut WebSocket, ctl: &Receiver<SourceCtl>, play: &Mutex<Playout>, mut center: f64) -> Result<(), String> {
        let st = &self.status;
        let set_msg = |m: &str| st.lock().unwrap().message = m.to_string();
        let mut last_keepalive = Instant::now();
        let mut receiving = false;
        loop {
            loop {
                match ctl.try_recv() {
                    Ok(SourceCtl::Stop) | Err(TryRecvError::Disconnected) => return Ok(()),
                    Ok(SourceCtl::Center(f)) => {
                        center = f as f64;
                        ws.send_text(&tune_cmd(center))?;
                        // The old frequency's buffered sound would play on for up to 2 s
                        let mut p = play.lock().unwrap();
                        p.buf.clear();
                        p.center = center;
                    }
                    Ok(SourceCtl::Gain(g)) => {
                        // The server's manual gain (dB), or its AGC
                        let c = match g {
                            Some(db) => format!("SET agc=0 hang=0 thresh=-100 slope=6 decay=1000 manGain={:.0}", db.clamp(0.0, 120.0)),
                            None => "SET agc=1 hang=0 thresh=-100 slope=6 decay=1000 manGain=50".into(),
                        };
                        ws.send_text(&c)?;
                    }
                    Ok(_) => {} // the server fixes rate, bias-tee etc.
                    Err(TryRecvError::Empty) => break,
                }
            }
            if last_keepalive.elapsed() > Duration::from_secs(4) {
                ws.send_text("SET keepalive")?;
                last_keepalive = Instant::now();
            }
            let m = match ws.recv() {
                Ok(m) => m,
                Err(e) => {
                    set_msg(&format!("déconnecté : {e}"));
                    return Err(e);
                }
            };
            let Message::Binary(b) = m else { continue };
            if b.len() < 3 {
                continue;
            }
            match &b[..3] {
                b"MSG" => {
                    let text = String::from_utf8_lossy(&b[4.min(b.len())..]).into_owned();
                    if let Some(r) = msg_value(&text, "sample_rate").and_then(|v| v.parse::<f64>().ok()) {
                        play.lock().unwrap().rate = r;
                        st.lock().unwrap().rate = r;
                    }
                    // "too_busy=N": N = channels its admin allows to applications (not to its web
                    // page), all taken. 0 = its web page only. Often N slots held for good by the
                    // owner's own decoders (WSPR, FT8 skimmers): the server lets anyone in for
                    // ~10 s, then cuts. The admin's choice: reported, not worked around.
                    match msg_value(&text, "too_busy") {
                        Some("0") => {
                            set_msg("refuse les applications");
                            return Err(format!("{KIWI_REFUSED} : ce KiwiSDR n'accepte que sa propre page web. Choisis-en un autre."));
                        }
                        Some(n) => {
                            set_msg("places pour applications prises");
                            return Err(format!(
                                "{KIWI_REFUSED} : ce KiwiSDR ne laisse que {n} connexion(s) aux applications et elles sont prises, souvent par ses propres décodeurs automatiques. Choisis-en un autre."
                            ));
                        }
                        None => {}
                    }
                    match msg_value(&text, "badp") {
                        Some("1") => {
                            set_msg("mot de passe requis");
                            return Err("Ce KiwiSDR demande un mot de passe (ses voies libres sont prises)".into());
                        }
                        // BADP_NO_MULTIPLE_CONNS: one connection per address, one is already open
                        // from here (another device on the same box, a browser tab...)
                        Some("5") => {
                            set_msg("une seule connexion par adresse");
                            return Err("Ce KiwiSDR n'accepte qu'une connexion par adresse IP, et une autre est déjà ouverte depuis chez toi (autre appareil, onglet du navigateur…)".into());
                        }
                        _ => {}
                    }
                    if msg_value(&text, "down").is_some() {
                        set_msg("serveur arrêté");
                        return Err("Ce KiwiSDR est arrêté".into());
                    }
                }
                b"SND" if b.len() >= 20 && b[3] & 0x08 != 0 => {
                    let smeter = u16::from_be_bytes([b[8], b[9]]);
                    st.lock().unwrap().rssi = 0.1 * smeter as f32 - 127.0;
                    let mut p = play.lock().unwrap();
                    p.buf.extend(b[20..].as_chunks::<4>().0.iter().map(|q| {
                        C32::new(i16::from_be_bytes([q[0], q[1]]) as f32 / 32768.0, i16::from_be_bytes([q[2], q[3]]) as f32 / 32768.0)
                    }));
                    p.arrived = wall_s();
                    // Past 3 s, the oldest go (SDR++: 1.5 x the 2 s buffer)
                    let cap = (1.5 * NETWORK_BUFFER_S * p.rate) as usize;
                    if p.buf.len() > cap {
                        let extra = p.buf.len() - cap;
                        p.buf.drain(..extra);
                    }
                    let rate = p.rate;
                    drop(p);
                    if !receiving {
                        receiving = true;
                        set_msg("réception");
                        eprintln!("[source] KiwiSDR {}: receiving, {:.3} kS/s around {:.3} kHz", self.site, rate / 1e3, center / 1e3);
                    }
                }
                _ => {}
            }
        }
    }
}

/// One waterfall line from the server: power (dBm) of `bins.len()` bins from `start` Hz,
/// each `bin_hz` wide
#[derive(Clone, Debug)]
pub struct WfRow {
    pub start: f64,
    pub bin_hz: f64,
    pub dbm: Vec<f32>,
}

/// The server's own waterfall: the whole 0-30 MHz band or any zoom on it, independent of the
/// 12 kHz that are listened to (SDR++ only shows those 12 kHz)
pub struct KiwiWaterfall {
    rows: Arc<Mutex<std::collections::VecDeque<WfRow>>>,
    view: Arc<Mutex<Option<(f64, f64)>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    pub status: Arc<Mutex<String>>,
}

pub const KIWI_SPAN: f64 = 30e6;
const ONE_CONNECTION: &str = "pas de waterfall du serveur";
const WF_BINS: f64 = 1024.0;
const ZOOM_MAX: u32 = 14;

/// Zoom level for a wanted span (each level halves the 30 MHz)
pub fn zoom_for(span: f64) -> u32 {
    let mut z = 0;
    while z < ZOOM_MAX && KIWI_SPAN / 2f64.powi(z as i32 + 1) >= span * 0.999 {
        z += 1;
    }
    z
}

impl KiwiWaterfall {
    /// Starts the waterfall connection (a second WebSocket, next to the sound)
    pub fn start(site: &str) -> KiwiWaterfall {
        Self::start_session(site, new_session())
    }

    /// The waterfall of a listening session (same session number as its sound connection)
    pub fn start_session(site: &str, session: u128) -> KiwiWaterfall {
        Self::start_after(site, session, None)
    }

    /// The waterfall of a listening session, opened once its sound comes (`sound`: its
    /// status): some servers take only one connection per address and would refuse the sound
    /// if the waterfall came first
    pub fn start_after(site: &str, session: u128, sound: Option<Arc<Mutex<KiwiStatus>>>) -> KiwiWaterfall {
        let site = site.trim().trim_start_matches("http://").trim_end_matches('/').to_string();
        let w = KiwiWaterfall { rows: Arc::default(), view: Arc::new(Mutex::new(Some((15e6, 30e6)))), stop: Arc::default(), status: Arc::default() };
        let (rows, view, stop, status) = (w.rows.clone(), w.view.clone(), w.stop.clone(), w.status.clone());
        std::thread::Builder::new()
            .name("kiwi waterfall".into())
            .spawn(move || {
                if let Some(snd) = &sound {
                    while snd.lock().unwrap().message != "réception" {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                // Refused or cut: again in 30 s (a waterfall channel may free up), the view kept
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let last = *view.lock().unwrap();
                    if let Err(e) = wf_loop(&site, session, &rows, &view, &stop, &status) {
                        let single = e.starts_with(ONE_CONNECTION);
                        *status.lock().unwrap() = e;
                        // One connection per address: the sound has it, never fight for it
                        if single {
                            return;
                        }
                    }
                    if view.lock().unwrap().is_none() {
                        *view.lock().unwrap() = last;
                    }
                    for _ in 0..300 {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .expect("spawn waterfall thread");
        w
    }

    /// What to show: centre and width (Hz). The server snaps the width to 30 MHz / 2^n.
    pub fn set_view(&self, center: f64, span: f64) {
        *self.view.lock().unwrap() = Some((center, span));
    }

    /// Lines received since the last call
    pub fn take_rows(&self) -> Vec<WfRow> {
        self.rows.lock().unwrap().drain(..).collect()
    }
}

impl super::WideSpectrum for KiwiWaterfall {
    /// Its dBm sit below the display's range (HF noise floor near -115 dBm): raised so the
    /// floor falls near -100, dark at the bottom of the default range (-110 … -30) with the
    /// signals standing out, as the local spectrum looked. A fixed shift: the 12 kHz stream it
    /// could be compared to rides the server's AGC, so its level drifts
    fn shift_db(&self) -> f32 {
        15.0
    }
    fn set_view(&self, center: f64, span: f64) {
        KiwiWaterfall::set_view(self, center, span)
    }
    fn take_rows(&self) -> Vec<WfRow> {
        KiwiWaterfall::take_rows(self)
    }
}

impl Drop for KiwiWaterfall {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn wf_loop(
    site: &str,
    ms: u128,
    rows: &Mutex<std::collections::VecDeque<WfRow>>,
    view: &Mutex<Option<(f64, f64)>>,
    stop: &std::sync::atomic::AtomicBool,
    status: &Mutex<String>,
) -> Result<(), String> {
    let (host, port) = match site.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse().map_err(|_| format!("bad port in {site}"))?),
        None => (site.to_string(), 8073u16),
    };
    let mut ws = WebSocket::connect(&host, port, &format!("/kiwi/{ms}/W/F"), Duration::from_secs(8))?;
    for c in ["SET auth t=kiwi p=#", "SERVER DE CLIENT LittleSDR W/F", "SET send_dB=1", "SET maxdb=0 mindb=-100", "SET wf_speed=4", "SET wf_comp=0"] {
        ws.send_text(c)?;
    }
    let mut cal = -13.0f32;
    let mut last_msg = String::new();
    let mut last_view: Option<(f64, f64)> = None;
    let mut last_keepalive = Instant::now();
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let want = *view.lock().unwrap();
        if let Some((center, span)) = want {
            // Asked once; kept in `view` (as None) for a reconnection to ask again
            *view.lock().unwrap() = None;
            last_view = Some((center, span));
            let z = zoom_for(span);
            let width = KIWI_SPAN / 2f64.powi(z as i32);
            let cf = center.clamp(width / 2.0, KIWI_SPAN - width / 2.0);
            ws.send_text(&format!("SET zoom={z} cf={:.3}", cf / 1000.0))?;
        }
        if last_keepalive.elapsed() > Duration::from_secs(4) {
            ws.send_text("SET keepalive")?;
            last_keepalive = Instant::now();
        }
        let b = match ws.recv() {
            Ok(Message::Binary(b)) => b,
            Ok(_) => continue,
            // The server's last word says why (busy, waterfall not allowed...)
            Err(e) => {
                // Ask for the same view after a reconnection
                if view.lock().unwrap().is_none() {
                    *view.lock().unwrap() = last_view;
                }
                return Err(if last_msg.contains("badp=5") {
                    format!("{ONE_CONNECTION} : ce serveur ne prend qu'une connexion par adresse, gardée pour le son")
                } else if last_msg.contains("badp=1") {
                    "le serveur ne donne pas son waterfall pour l'instant (voies occupées ou protégées)".into()
                } else if last_msg.is_empty() {
                    e
                } else {
                    format!("{e} — {last_msg}")
                });
            }
        };
        if b.len() < 3 {
            continue;
        }
        match &b[..3] {
            b"MSG" => {
                let text = String::from_utf8_lossy(&b[4.min(b.len())..]).into_owned();
                if let Some(c) = msg_value(&text, "wf_cal").and_then(|v| v.parse().ok()) {
                    cal = c;
                }
                last_msg = text.chars().take(120).collect();
            }
            b"W/F" if b.len() > 16 => {
                // "W/F", 1 byte, start bin at the deepest zoom (u32), zoom + flags (u32), sequence
                let x_bin = u32::from_le_bytes(b[4..8].try_into().unwrap()) as f64;
                let zoom = (u32::from_le_bytes(b[8..12].try_into().unwrap()) & 0xFFFF).min(ZOOM_MAX);
                let data = &b[16..];
                let span = KIWI_SPAN / 2f64.powi(zoom as i32);
                let start = x_bin * KIWI_SPAN / (WF_BINS * 2f64.powi(ZOOM_MAX as i32));
                let dbm = data.iter().map(|&v| v as f32 - 255.0 + cal).collect();
                if !status.lock().unwrap().is_empty() {
                    status.lock().unwrap().clear();
                }
                let mut r = rows.lock().unwrap();
                r.push_back(WfRow { start, bin_hz: span / data.len() as f64, dbm });
                while r.len() > 100 {
                    r.pop_front(); // nobody reading: keep only recent lines
                }
            }
            _ => {}
        }
    }
    Ok(())
}
