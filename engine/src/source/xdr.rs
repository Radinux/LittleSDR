//! Hardware FM/AM tuners speaking the XDR protocol of XDR-GTK: the TEF6686 / TEF6687 radios
//! (ESP32 firmware) over Wi-Fi, xdrd in front of an XDR-F1HD. The tuner demodulates; the sound
//! comes into an audio input (line in, USB sound card) and goes through the end of the chain
//! (Engine::process_line).
//!
//! Text lines over TCP (7373 by default). With a password, the server first sends a 16
//! character salt and wants SHA-1(salt + password) in hex; "a0" means refused.
//! - to the tuner: `T<kHz>` tune, `M0` FM / `M1` AM, `F-1` automatic filter, `x` (start),
//!   `Sa<kHz>` `Sb<kHz>` `Sc<kHz>` then `S`: a band scan;
//! - from it: `T<kHz>` tuned, `S<m|s><dBf>[,…]` signal (s: stereo), `P<PI>`, `R<B C D
//!   errors>` RDS groups (12 hex digits and an error byte, 2 bits per block), `U<kHz>=<dBf>,…`
//!   the scan's levels.
//!
//! The spectrum shown is a map of the band: each frequency's last known level, from the
//! scans and from the signal of whatever is tuned.

use super::kiwisdr::WfRow;
use super::linein::{LineIn, RATE};
use super::{IqBlock, Source, SourceConfig, SourceCtl};
use crate::dsp::C32;
use crate::rds::RdsDecoder;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 7373;
/// dBf (fW into 75 Ω) to dBm
const DBF_TO_DBM: f32 = -120.0;
/// Level of a frequency never measured (dBm)
const FLOOR: f32 = -125.0;

/// The map of the band the spectrum shows: from `start`, one level per `step`
pub struct Band {
    pub start: f64,
    pub step: f64,
    pub dbm: Vec<f32>,
}

impl Band {
    /// FM broadcast band, else a 1 MHz window of 1 kHz around `hz` (AM)
    fn around(hz: f64) -> Band {
        if (64e6..=108.5e6).contains(&hz) {
            let (start, step) = (87.5e6, 100e3);
            Band { start, step, dbm: vec![FLOOR; 206] }
        } else {
            let start = ((hz - 500e3) / 1e3).floor().max(100.0) * 1e3;
            Band { start, step: 1e3, dbm: vec![FLOOR; 1001] }
        }
    }
    fn contains(&self, hz: f64) -> bool {
        hz >= self.start - self.step / 2.0 && hz < self.start + self.step * (self.dbm.len() as f64 - 0.5)
    }
    fn set(&mut self, hz: f64, dbm: f32) {
        if self.contains(hz) {
            let i = (((hz - self.start) / self.step).round() as usize).min(self.dbm.len() - 1);
            self.dbm[i] = dbm;
        }
    }
}

#[derive(Default)]
pub struct XdrStatus {
    pub message: String,
    pub connected: bool,
    /// Tuned frequency (Hz) as the tuner confirms it
    pub freq: f64,
    pub dbf: f32,
    pub stereo: bool,
    pub scanning: bool,
    rds_at: Option<Instant>,
}

/// What the service and the display share with the running source
pub struct XdrShared {
    pub status: Mutex<XdrStatus>,
    pub rds: Mutex<RdsDecoder>,
    pub band: Mutex<Band>,
    cmds: Mutex<Vec<String>>,
    freq: AtomicU64,
    last_row: Mutex<Option<Instant>>,
}

impl XdrShared {
    fn new() -> XdrShared {
        XdrShared {
            status: Mutex::default(),
            rds: Mutex::new(RdsDecoder::new(171_000.0)),
            band: Mutex::new(Band::around(100e6)),
            cmds: Mutex::default(),
            freq: AtomicU64::new(0),
            last_row: Mutex::default(),
        }
    }

    /// A command for the tuner (sent by the source's thread)
    pub fn send(&self, cmd: impl Into<String>) {
        self.cmds.lock().unwrap().push(cmd.into());
    }

    /// FM (true) or AM
    pub fn set_fm(&self, fm: bool) {
        self.send(if fm { "M0" } else { "M1" });
    }

    /// The tuner's RDS in the app's rdsJson format, with the stereo light
    pub fn rds_json(&self) -> String {
        let st = self.status.lock().unwrap();
        let active = st.rds_at.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let j = self.rds.lock().unwrap().info.to_json(active);
        format!("{},\"stereo\":{}}}", &j[..j.len() - 1], st.stereo && st.connected)
    }
}

/// The band map as the display's server spectrum, ten lines a second
pub struct XdrWide(pub Arc<XdrShared>);

impl super::WideSpectrum for XdrWide {
    fn set_view(&self, _center: f64, _span: f64) {}
    fn take_rows(&self) -> Vec<WfRow> {
        let mut last = self.0.last_row.lock().unwrap();
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(100)) || !self.0.status.lock().unwrap().connected {
            return Vec::new();
        }
        *last = Some(Instant::now());
        let b = self.0.band.lock().unwrap();
        vec![WfRow { start: b.start - b.step / 2.0, bin_hz: b.step, dbm: b.dbm.clone() }]
    }
    fn scan(&self) -> bool {
        let b = self.0.band.lock().unwrap();
        let (a, z) = (b.start / 1e3, (b.start + b.step * (b.dbm.len() - 1) as f64) / 1e3);
        let step = (b.step / 1e3).max(1.0);
        drop(b);
        for c in [format!("Sa{a:.0}"), format!("Sb{z:.0}"), format!("Sc{step:.0}"), "S".into()] {
            self.0.send(c);
        }
        self.0.status.lock().unwrap().scanning = true;
        true
    }
    fn scanning(&self) -> bool {
        self.0.status.lock().unwrap().scanning
    }
}

pub struct Xdr {
    pub host: String,
    pub password: String,
    pub shared: Arc<XdrShared>,
}

impl Xdr {
    pub fn new(host: &str, password: &str) -> Xdr {
        Xdr { host: host.trim().to_string(), password: password.to_string(), shared: Arc::new(XdrShared::new()) }
    }
}

fn khz(hz: f64) -> String {
    format!("{:.0}", hz / 1e3)
}

impl Source for Xdr {
    fn name(&self) -> String {
        format!("XDR {}", self.host)
    }

    fn run(self: Box<Self>, cfg: SourceConfig, out: SyncSender<IqBlock>, ctl: Receiver<SourceCtl>) -> Result<(), String> {
        let sh = self.shared.clone();
        let say = |m: String| sh.status.lock().unwrap().message = m;
        let hp = if self.host.contains(':') { self.host.clone() } else { format!("{}:{PORT}", self.host) };
        say(format!("connexion à {hp}…"));
        let addr = hp.to_socket_addrs().map_err(|e| format!("{hp} : {e}"))?.next().ok_or_else(|| format!("{hp} : adresse introuvable"))?;
        let mut w = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| {
            let m = format!("{hp} : {e}");
            say(m.clone());
            m
        })?;
        w.set_nodelay(true).ok();
        let mut r = BufReader::new(w.try_clone().map_err(|e| e.to_string())?);
        let io = |e: std::io::Error| format!("réseau : {e}");

        // A salt first when the server wants a password (xdrd, the TEF firmware's Wi-Fi mode)
        w.set_read_timeout(Some(Duration::from_millis(1500))).ok();
        let mut line = String::new();
        let first = r.read_line(&mut line).ok().map(|_| line.trim().to_string()).unwrap_or_default();
        line.clear();
        let mut pending = Vec::new();
        if first.len() == 16 && first.chars().all(|c| c.is_ascii_alphanumeric()) {
            writeln!(w, "{}", sha1_hex(format!("{first}{}", self.password).as_bytes())).map_err(io)?;
        } else if !first.is_empty() {
            pending.push(first);
        }

        // The sound: 20 ms blocks from the audio input, labelled with the tuned frequency;
        // silence at the same pace when there is no input
        sh.freq.store((cfg.center as f64).to_bits(), Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        let audio = {
            let (sh, stop, out) = (sh.clone(), stop.clone(), out.clone());
            std::thread::Builder::new()
                .name("xdr audio".into())
                .spawn(move || {
                    let mut input = match LineIn::open() {
                        Ok(i) => Some(i),
                        Err(e) => {
                            sh.status.lock().unwrap().message = format!("pas d'entrée son : {e}");
                            None
                        }
                    };
                    let frames = (RATE * 0.02) as usize;
                    while !stop.load(Ordering::Relaxed) {
                        let mut v = Vec::with_capacity(frames + 64);
                        match input.as_mut().map(|i| i.read(frames, &mut v)) {
                            Some(Ok(())) => {}
                            Some(Err(e)) => {
                                sh.status.lock().unwrap().message = e;
                                input = None;
                            }
                            None => {
                                std::thread::sleep(Duration::from_millis(20));
                                v.resize(frames, C32::new(0.0, 0.0));
                            }
                        }
                        let center = f64::from_bits(sh.freq.load(Ordering::Relaxed));
                        if !v.is_empty() && out.send(IqBlock { samples: v, rate: RATE, center, settle_ms: 0.0, time: None }).is_err() {
                            break;
                        }
                    }
                })
                .map_err(|e| e.to_string())?
        };
        let finish = |audio: std::thread::JoinHandle<()>| {
            stop.store(true, Ordering::Relaxed);
            let _ = audio.join();
        };

        let fm = |hz: f64| (64e6..=108.5e6).contains(&hz);
        let mut freq = cfg.center as f64;
        *sh.band.lock().unwrap() = Band::around(freq);
        for c in ["x".to_string(), format!("M{}", if fm(freq) { 0 } else { 1 }), "F-1".into(), format!("T{}", khz(freq))] {
            if let Err(e) = writeln!(w, "{c}") {
                finish(audio);
                return Err(io(e));
            }
        }
        w.set_read_timeout(Some(Duration::from_millis(50))).ok();
        let mut last_data = Instant::now();
        let result: Result<(), String> = 'run: loop {
            loop {
                match ctl.try_recv() {
                    Ok(SourceCtl::Center(f)) => {
                        let f = f as f64;
                        if (f - freq).abs() >= 1e3 {
                            freq = f;
                            sh.freq.store(freq.to_bits(), Ordering::Relaxed);
                            if !sh.band.lock().unwrap().contains(freq) || fm(freq) != fm(sh.band.lock().unwrap().start) {
                                *sh.band.lock().unwrap() = Band::around(freq);
                            }
                            sh.rds.lock().unwrap().reset();
                            sh.status.lock().unwrap().rds_at = None;
                            sh.send(format!("T{}", khz(freq)));
                        }
                    }
                    Ok(SourceCtl::Stop) | Err(TryRecvError::Disconnected) => break 'run Ok(()),
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                }
            }
            let cmds: Vec<String> = std::mem::take(&mut *sh.cmds.lock().unwrap());
            for c in cmds {
                if let Err(e) = writeln!(w, "{c}") {
                    break 'run Err(io(e));
                }
            }
            // Lines: a read cut by the timeout keeps what it had in `line`
            let mut got = std::mem::take(&mut pending);
            match r.read_line(&mut line) {
                Ok(0) => break 'run Err("le tuner a fermé la connexion".into()),
                Ok(_) if line.ends_with('\n') => {
                    got.push(line.trim().to_string());
                    line.clear();
                }
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(e) => break 'run Err(io(e)),
            }
            for l in got {
                last_data = Instant::now();
                if let Err(e) = handle(&sh, &l, freq) {
                    break 'run Err(e);
                }
            }
            if last_data.elapsed() > Duration::from_secs(10) {
                break 'run Err("le tuner ne répond plus".into());
            }
        };
        finish(audio);
        let mut st = sh.status.lock().unwrap();
        st.connected = false;
        if let Err(e) = &result {
            st.message = e.clone();
        }
        result
    }
}

/// One line from the tuner
fn handle(sh: &XdrShared, l: &str, freq: f64) -> Result<(), String> {
    let (c, rest) = match l.chars().next() {
        Some(c) => (c, &l[c.len_utf8()..]),
        None => return Ok(()),
    };
    let mut st = sh.status.lock().unwrap();
    match c {
        'a' if rest == "0" => return Err("mot de passe refusé par le tuner".into()),
        'a' => {}
        'T' => {
            if let Ok(k) = rest.trim().parse::<f64>() {
                st.freq = k * 1e3;
                if !st.connected || st.message.starts_with("connexion") {
                    st.message = format!("tuner XDR : réception sur {:.2} MHz", st.freq / 1e6);
                }
                st.connected = true;
            }
        }
        'S' => {
            // S<m|s|M|S><dBf>[,cci,aci]
            let mut ch = rest.chars();
            let flag = ch.next().unwrap_or('m');
            let num: String = ch.as_str().split(',').next().unwrap_or("").to_string();
            if let Ok(dbf) = num.trim().parse::<f32>() {
                st.dbf = dbf;
                st.stereo = flag == 's' || flag == 'S';
                st.connected = true;
                let f = if st.freq > 0.0 { st.freq } else { freq };
                drop(st);
                sh.band.lock().unwrap().set(f, dbf + DBF_TO_DBM);
                return Ok(());
            }
        }
        'P' => {
            if let Ok(pi) = u16::from_str_radix(rest.trim_end_matches('?'), 16) {
                let mut rds = sh.rds.lock().unwrap();
                if rds.info.pi != Some(pi) {
                    rds.info.pi = Some(pi);
                }
            }
        }
        'R' => {
            let h = rest.trim();
            if h.len() >= 14 {
                let word = |i: usize| u16::from_str_radix(&h[i..i + 4], 16).ok();
                let err = u8::from_str_radix(&h[12..14], 16).unwrap_or(0xFF);
                let ok = |shift: u8| (err >> shift) & 3 <= 1;
                let pi = sh.rds.lock().unwrap().info.pi;
                let blocks = [pi, word(0).filter(|_| ok(4)), word(4).filter(|_| ok(2)), word(8).filter(|_| ok(0))];
                if blocks[1].is_some() {
                    st.rds_at = Some(Instant::now());
                    drop(st);
                    sh.rds.lock().unwrap().feed_group(blocks);
                    return Ok(());
                }
            }
        }
        'U' => {
            // Scan: kHz=dBf pairs
            st.scanning = false;
            drop(st);
            let mut b = sh.band.lock().unwrap();
            for e in rest.split(',') {
                if let Some((f, v)) = e.split_once('=') {
                    if let (Ok(f), Ok(v)) = (f.trim().parse::<f64>(), v.trim().parse::<f32>()) {
                        b.set(f * 1e3, v + DBF_TO_DBM);
                    }
                }
            }
            return Ok(());
        }
        _ => {}
    }
    Ok(())
}

/// SHA-1 in hex (xdrd's password answer)
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut m = data.to_vec();
    let bits = (data.len() as u64).wrapping_mul(8);
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend_from_slice(&bits.to_be_bytes());
    for chunk in m.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(v);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_known_values() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(sha1_hex(b"The quick brown fox jumps over the lazy dog"), "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12");
    }

    #[test]
    fn lines_fill_status_band_and_rds() {
        let sh = XdrShared::new();
        handle(&sh, "T95000", 95e6).unwrap();
        handle(&sh, "Ss46.5,0,3", 95e6).unwrap();
        handle(&sh, "PF201", 95e6).unwrap();
        // 0A group, segment 0 (B 0000), C unused, D "FR", no error
        handle(&sh, "R00000000465200", 95e6).unwrap();
        handle(&sh, "U95000=46.5,95100=10,96000=30", 95e6).unwrap();
        let st = sh.status.lock().unwrap();
        assert!(st.connected && st.stereo && (st.freq - 95e6).abs() < 1.0 && (st.dbf - 46.5).abs() < 0.01);
        drop(st);
        let b = sh.band.lock().unwrap();
        let at = |hz: f64| b.dbm[((hz - b.start) / b.step).round() as usize];
        assert!((at(95e6) - (46.5 - 120.0)).abs() < 0.01 && (at(96e6) - (30.0 - 120.0)).abs() < 0.01);
        drop(b);
        let rds = sh.rds.lock().unwrap();
        assert_eq!(rds.info.pi, Some(0xF201));
        assert!(rds.info.ps.starts_with("FR"), "{:?}", rds.info.ps);
        drop(rds);
        assert!(handle(&sh, "a0", 95e6).is_err());
    }
}
