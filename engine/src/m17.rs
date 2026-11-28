//! M17: open digital voice for radio amateurs (2 m, 70 cm), https://m17project.org.
//!
//! 4FSK at 4800 symbols/s (deviation ±800 / ±2400 Hz), root-raised-cosine shaped (α 0.5),
//! 40 ms frames of 192 symbols: an 8-symbol sync word then 368 bits, randomized and
//! interleaved. The link setup frame (LSF: destination, source, type, 14 bytes of meta, CRC)
//! opens a transmission; stream frames carry a sixth of it each (LICH, Golay(24,12)) then a
//! frame number and 16 bytes of Codec2 voice, both under a K=5 convolutional code.
//!
//! The receiver here: FM discriminator (in units of 800 Hz: symbols ±1 / ±3), RRC matched
//! filter, sync words found by correlation (timing and levels taken from them, again at every
//! frame), soft bits, soft Viterbi and Golay, Codec2 3200 / 1600 to 8 kHz, then 48 kHz.
//! Constants and bit order as in the M17 specification and its reference library (libm17).

use crate::dsp::{lowpass, DecimFir, FmDemod, C32};
use libloading::Library;
use std::collections::VecDeque;
use std::ffi::{c_int, c_short, c_uchar, c_void};

/// Input: complex baseband at 48 kHz, the M17 channel at 0 Hz
pub const RATE: f64 = 48_000.0;
const SPS: usize = 10;
const SYMS_FRAME: usize = 192;
const FRAME: usize = SYMS_FRAME * SPS;
const PAYLOAD_BITS: usize = 368;

const SYNC_LSF: u16 = 0x55F7;
const SYNC_STR: u16 = 0xFF5D;
const SYNC_PKT: u16 = 0x75FF;
const EOT: u16 = 0x555D;

const RAND_SEQ: [u8; 46] = [
    0xD6, 0xB5, 0xE2, 0x30, 0x82, 0xFF, 0x84, 0x62, 0xBA, 0x4E, 0x96, 0x90, 0xD8, 0x98, 0xDD, 0x5D, 0x0C, 0xC8, 0x52, 0x43, 0x91, 0x1D, 0xF8, 0x6E,
    0x68, 0x2F, 0x35, 0xDA, 0x14, 0xEA, 0xCD, 0x76, 0x19, 0x8D, 0xD5, 0x80, 0xD1, 0x33, 0x87, 0x13, 0x57, 0x18, 0x2D, 0x29, 0x78, 0xC3,
];
const P1: [u8; 61] = [
    1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1,
    1, 0, 1, 1, 1, 0, 1, 1,
];
const P2: [u8; 12] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0];
const P3: [u8; 8] = [1, 1, 1, 1, 1, 1, 1, 0];
const GOLAY_MATRIX: [u16; 12] = [0x8eb, 0x93e, 0xa97, 0xdc6, 0x367, 0x6cd, 0xd99, 0x3da, 0x7b4, 0xf68, 0x63b, 0xc75];

/// Interleaver: type-4 bit n carries type-3 bit P(n)
fn interleave(n: usize) -> usize {
    (45 * n + 92 * n * n) % PAYLOAD_BITS
}

fn rand_bit(n: usize) -> bool {
    (RAND_SEQ[n / 8] >> (7 - n % 8)) & 1 == 1
}

/// CRC-16 of M17 (polynomial 0x5935, initial 0xFFFF, MSB first, no reflection)
pub fn crc(data: &[u8]) -> u16 {
    let mut c: u16 = 0xFFFF;
    for &b in data {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x5935 } else { c << 1 };
        }
    }
    c
}

pub fn golay24_encode(data: u16) -> u32 {
    let check = (0..12).filter(|i| data & (1 << i) != 0).fold(0u16, |c, i| c ^ GOLAY_MATRIX[i]);
    ((data as u32) << 12) | check as u32
}

/// Soft Golay(24,12): the codeword closest to the soft bits (+ = 1), if within 3 bit errors
fn golay24_decode(soft: &[f32]) -> Option<u16> {
    static CODE: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    let code = CODE.get_or_init(|| (0..4096u16).map(golay24_encode).collect());
    let hard: u32 = soft.iter().fold(0, |a, &s| (a << 1) | (s > 0.0) as u32);
    let mut best = (f32::MIN, 0usize);
    for (d, &c) in code.iter().enumerate() {
        let m: f32 = soft.iter().enumerate().map(|(i, &s)| if (c >> (23 - i)) & 1 == 1 { s } else { -s }).sum();
        if m > best.0 {
            best = (m, d);
        }
    }
    ((code[best.1] ^ hard).count_ones() <= 3).then_some(best.1 as u16)
}

/// Callsign from its 48-bit base-40 value; "ALL" for broadcast
pub fn callsign(v: u64) -> String {
    const CHARS: &[u8] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-/.";
    match v {
        0xFFFF_FFFF_FFFF => "ALL".into(),
        0 => "?".into(),
        _ if v >= 262_144_000_000_000 => format!("#{v:012X}"),
        _ => {
            let mut s = String::new();
            let mut v = v;
            while v > 0 {
                s.push(CHARS[(v % 40) as usize] as char);
                v /= 40;
            }
            s.trim().to_string()
        }
    }
}

/// Viterbi for M17's K=5 rate 1/2 code (G1 = 1+D³+D⁴, G2 = 1+D+D²+D⁴), soft inputs (+ = 1,
/// 0 = erased by puncturing), starting and ending in state 0
fn viterbi(soft: &[f32]) -> Vec<u8> {
    let steps = soft.len() / 2;
    let out = |reg: u8| -> (f32, f32) {
        let g1 = ((reg & 0b11001).count_ones() & 1) as f32 * 2.0 - 1.0;
        let g2 = ((reg & 0b10111).count_ones() & 1) as f32 * 2.0 - 1.0;
        (g1, g2)
    };
    let mut metric = [f32::MIN; 16];
    metric[0] = 0.0;
    let mut from = vec![[0u8; 16]; steps];
    for t in 0..steps {
        let (a, b) = (soft[2 * t], soft[2 * t + 1]);
        let mut next = [f32::MIN; 16];
        for (s, &m) in metric.iter().enumerate() {
            if m == f32::MIN {
                continue;
            }
            for bit in 0..2u8 {
                let reg = ((s as u8) << 1) | bit; // bit 0: this input, bit k: k steps ago
                let (e1, e2) = out(reg);
                let ns = (reg & 0x0F) as usize;
                let v = m + e1 * a + e2 * b;
                if v > next[ns] {
                    next[ns] = v;
                    from[t][ns] = s as u8;
                }
            }
        }
        metric = next;
    }
    let mut bits = vec![0u8; steps];
    let mut s = 0usize;
    for t in (0..steps).rev() {
        bits[t] = (s & 1) as u8;
        s = from[t][s] as usize;
    }
    bits
}

fn depuncture(soft: &[f32], pattern: &[u8], len: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(len);
    let mut it = soft.iter();
    for i in 0..len {
        out.push(if pattern[i % pattern.len()] == 1 { it.next().copied().unwrap_or(0.0) } else { 0.0 });
    }
    out
}

fn pack(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| (a << 1) | b)).collect()
}

/// A link setup frame's contents
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lsf {
    pub dst: String,
    pub src: String,
    /// TYPE: bit 0 stream, bits 1-2 data type, 3-4 encryption, 7-10 channel access number
    pub kind: u16,
    pub meta: [u8; 14],
}

impl Lsf {
    fn parse(b: &[u8]) -> Option<Lsf> {
        if b.len() < 30 || crc(&b[..28]) != u16::from_be_bytes([b[28], b[29]]) {
            return None;
        }
        let v = |o: usize| b[o..o + 6].iter().fold(0u64, |a, &x| (a << 8) | x as u64);
        let mut meta = [0u8; 14];
        meta.copy_from_slice(&b[14..28]);
        Some(Lsf { dst: callsign(v(0)), src: callsign(v(6)), kind: u16::from_be_bytes([b[12], b[13]]), meta })
    }
    /// 1 data, 2 voice (Codec2 3200), 3 voice + data (Codec2 1600)
    pub fn data_type(&self) -> u16 {
        (self.kind >> 1) & 3
    }
    pub fn encrypted(&self) -> bool {
        (self.kind >> 3) & 3 != 0
    }
    pub fn can(&self) -> u16 {
        (self.kind >> 7) & 0xF
    }
}

/// libcodec2, loaded when needed (the engine runs without it: no M17 voice then)
struct Codec2 {
    st: *mut c_void,
    mode: c_int,
    samples: usize,
    decode: unsafe extern "C" fn(*mut c_void, *mut c_short, *const c_uchar),
    destroy: unsafe extern "C" fn(*mut c_void),
    _lib: Library,
}

// The state is only used from the DSP thread that owns the decoder
unsafe impl Send for Codec2 {}

impl Codec2 {
    fn new(mode: c_int) -> Result<Codec2, String> {
        let lib = crate::source::airspy::load(if cfg!(target_os = "android") {
            &["libcodec2.so"]
        } else if cfg!(windows) {
            &["libcodec2.dll", "codec2.dll"]
        } else {
            &["libcodec2.so.1.2", "libcodec2.so.1.1", "libcodec2.so.1.0", "libcodec2.so"]
        })?;
        // SAFETY: libcodec2's C API (codec2.h); the library stays loaded with the state
        unsafe {
            let create: unsafe extern "C" fn(c_int) -> *mut c_void = *lib.get(b"codec2_create\0").map_err(|e| e.to_string())?;
            let decode = *lib.get(b"codec2_decode\0").map_err(|e| e.to_string())?;
            let destroy = *lib.get(b"codec2_destroy\0").map_err(|e| e.to_string())?;
            let spf: unsafe extern "C" fn(*mut c_void) -> c_int = *lib.get(b"codec2_samples_per_frame\0").map_err(|e| e.to_string())?;
            let st = create(mode);
            if st.is_null() {
                return Err("codec2 : mode indisponible".into());
            }
            Ok(Codec2 { st, mode, samples: spf(st).max(0) as usize, decode, destroy, _lib: lib })
        }
    }

    /// One coded frame (8 bytes) to 8 kHz samples
    fn decode(&mut self, bits: &[u8], out: &mut Vec<f32>) {
        let mut pcm = vec![0 as c_short; self.samples];
        // SAFETY: `bits` holds a whole frame of this mode, `pcm` its samples
        unsafe { (self.decode)(self.st, pcm.as_mut_ptr(), bits.as_ptr()) };
        out.extend(pcm.iter().map(|&s| s as f32 / 32768.0));
    }
}

impl Drop for Codec2 {
    fn drop(&mut self) {
        // SAFETY: created by codec2_create, destroyed once
        unsafe { (self.destroy)(self.st) }
    }
}

/// Someone heard: callsigns, when, for how long
#[derive(Clone, Debug, Default)]
pub struct Heard {
    pub src: String,
    pub dst: String,
    pub can: u16,
    pub voice: bool,
    pub encrypted: bool,
    /// Unix seconds of the start and of the last frame
    pub start: f64,
    pub last: f64,
}

#[derive(Default)]
pub struct M17Status {
    /// A transmission is being received (a frame in the last half second)
    pub receiving: bool,
    pub current: Option<Heard>,
    pub heard: Vec<Heard>,
    pub frames: u64,
    pub lsf_ok: u64,
    /// Bit error rate of the last frames (re-encoded against what came in)
    pub ber: f32,
    /// Codec2 could not be loaded
    pub codec_error: Option<String>,
}

pub struct M17Decoder {
    fm: FmDemod,
    rrc: DecimFir<f32>,
    /// Matched-filter output and the absolute index of its first sample
    y: VecDeque<f32>,
    base: u64,
    /// Next sample to look for a sync at; where the next frame's sync is expected
    scan: u64,
    expect: Option<u64>,
    /// LICH chunks of the current transmission (by counter), to rebuild its LSF
    lich: [Option<[u8; 5]>; 6],
    lsf: Option<Lsf>,
    codec: Option<Codec2>,
    /// Voice at 8 kHz waiting to be brought to 48 kHz
    up: DecimFir<f32>,
    pub audio: VecDeque<f32>,
    last_frame: f64,
    errs: (u32, u32),
    /// Frames in a row that decoded badly while locked
    bad_run: u32,
    pub status: M17Status,
    /// Payloads received (tests)
    #[cfg(test)]
    got: Vec<[u8; 16]>,
    #[cfg(test)]
    pcm8: Vec<f32>,
}

impl Default for M17Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Root-raised-cosine taps (α 0.5, 10 samples a symbol, 8 symbols long)
fn rrc_taps() -> Vec<f32> {
    let (a, n) = (0.5f64, 8 * SPS as i32);
    let t = |i: i32| (i - n / 2) as f64 / SPS as f64;
    let pi = std::f64::consts::PI;
    let taps: Vec<f64> = (0..=n)
        .map(|i| {
            let x = t(i);
            if x == 0.0 {
                1.0 - a + 4.0 * a / pi
            } else if (x.abs() - 1.0 / (4.0 * a)).abs() < 1e-9 {
                a / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * a)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * a)).cos())
            } else {
                ((pi * x * (1.0 - a)).sin() + 4.0 * a * x * (pi * x * (1.0 + a)).cos()) / (pi * x * (1.0 - (4.0 * a * x).powi(2)))
            }
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter().map(|v| (v / sum) as f32).collect()
}

fn sync_pattern(w: u16) -> [f32; 8] {
    let mut p = [0f32; 8];
    for (i, v) in p.iter_mut().enumerate() {
        let dibit = (w >> (14 - 2 * i)) & 3;
        *v = [1.0, 3.0, -1.0, -3.0][dibit as usize];
    }
    p
}

/// Pearson correlation of 8 symbol samples with a pattern (offset and scale free), and the
/// fit y = a·p + b
fn corr(x: &[f32; 8], p: &[f32; 8]) -> (f32, f32, f32) {
    let mx = x.iter().sum::<f32>() / 8.0;
    let mp = p.iter().sum::<f32>() / 8.0;
    let (mut sxy, mut sxx, mut spp) = (0.0, 0.0, 0.0);
    for i in 0..8 {
        sxy += (x[i] - mx) * (p[i] - mp);
        sxx += (x[i] - mx) * (x[i] - mx);
        spp += (p[i] - mp) * (p[i] - mp);
    }
    let r = sxy / (sxx * spp).sqrt().max(1e-12);
    let a = sxy / spp.max(1e-12);
    (r, a, mx - a * mp)
}

impl M17Decoder {
    pub fn new() -> M17Decoder {
        M17Decoder {
            fm: FmDemod::new(RATE, 800.0),
            rrc: DecimFir::new(rrc_taps(), 1),
            y: VecDeque::new(),
            base: 0,
            scan: 0,
            expect: None,
            lich: [None; 6],
            lsf: None,
            codec: None,
            // ×6 to 48 kHz: zeros between, then a 3.6 kHz low-pass (gain 6)
            up: DecimFir::new(lowpass(3_600.0 / RATE, 800.0 / RATE).iter().map(|t| t * 6.0).collect(), 1),
            audio: VecDeque::new(),
            last_frame: 0.0,
            errs: (0, 0),
            bad_run: 0,
            status: M17Status::default(),
            #[cfg(test)]
            got: Vec::new(),
            #[cfg(test)]
            pcm8: Vec::new(),
        }
    }

    /// Complex baseband at 48 kHz, the channel filtered (±7 kHz)
    pub fn process(&mut self, iq: &[C32], now: f64) {
        let mut f = Vec::with_capacity(iq.len());
        self.fm.process(iq, &mut f);
        let mut y = Vec::with_capacity(f.len());
        self.rrc.process(&f, &mut y);
        self.y.extend(y);
        let at = |d: &VecDeque<f32>, base: u64, n: u64| d[(n - base) as usize];
        let lsf_p = sync_pattern(SYNC_LSF);
        let str_p = sync_pattern(SYNC_STR);
        let pkt_p = sync_pattern(SYNC_PKT);
        let eot_p = sync_pattern(EOT);
        loop {
            let end = self.base + self.y.len() as u64;
            // A whole frame from `scan` (and a few samples more, for the local maximum)
            if self.scan + FRAME as u64 + 8 > end {
                break;
            }
            let sample8 = |n: u64| -> [f32; 8] {
                let mut x = [0f32; 8];
                for (k, v) in x.iter_mut().enumerate() {
                    *v = at(&self.y, self.base, n + (k * SPS) as u64);
                }
                x
            };
            // Expected sync (the previous frame's plus 40 ms): the best of ±3 samples, a lower bar
            let locked = self.expect.is_some();
            let (n, kind, a, b) = if let Some(e) = self.expect.take() {
                let mut best = (0f32, e, 0u16, 0f32, 0f32);
                for n in e.saturating_sub(3)..=e + 3 {
                    let x = sample8(n);
                    for (w, p) in [(SYNC_STR, &str_p), (SYNC_LSF, &lsf_p), (SYNC_PKT, &pkt_p), (EOT, &eot_p)] {
                        let (r, a, b) = corr(&x, p);
                        if r > best.0 && a > 0.0 {
                            best = (r, n, w, a, b);
                        }
                    }
                }
                if best.0 < 0.6 {
                    self.scan = e;
                    continue;
                }
                (best.1, best.2, best.3, best.4)
            } else {
                let x = sample8(self.scan);
                let mut found = None;
                for (w, p) in [(SYNC_LSF, &lsf_p), (SYNC_STR, &str_p), (SYNC_PKT, &pkt_p)] {
                    let (r, a, b) = corr(&x, p);
                    // A real sync: well correlated, upright, and centred (an offset under one
                    // symbol level, 800 Hz); data that looks like one is often off-centre
                    if r > 0.92 && a > 0.0 && b.abs() < a {
                        found = Some((w, p));
                    }
                }
                let Some((w, p)) = found else {
                    self.scan += 1;
                    continue;
                };
                // The peak within the next symbol
                let mut best = (0f32, self.scan, 0f32, 0f32);
                for n in self.scan..self.scan + SPS as u64 {
                    let (r, a, b) = corr(&sample8(n), p);
                    if r > best.0 {
                        best = (r, n, a, b);
                    }
                }
                (best.1, w, best.2, best.3)
            };
            if kind == EOT {
                self.end_of_transmission(now);
                self.scan = n + 8 * SPS as u64;
                continue;
            }
            // Sampling instant: the sync alone leaves it loose when the symbols around it look
            // alike (silence): the one, within ±4 samples, where the payload's symbols sit
            // closest to the four levels
            let end = self.base + self.y.len() as u64;
            let spread = |d: i64| -> f32 {
                (0..184)
                    .map(|k| {
                        let i = (n as i64 + d + ((8 + k) * SPS) as i64) as u64;
                        let v = (at(&self.y, self.base, i) - b) / (3.0 * a);
                        [1.0f32, 1.0 / 3.0, -1.0 / 3.0, -1.0].iter().map(|l| (v - l) * (v - l)).fold(f32::MAX, f32::min)
                    })
                    .sum()
            };
            let lo = -(4.min((n - self.base) as i64));
            let hi = 4.min((end - (n + (191 * SPS) as u64) - 1) as i64);
            let d = (lo..=hi).min_by(|&x, &y| spread(x).total_cmp(&spread(y))).unwrap_or(0);
            let n = (n as i64 + d) as u64;
            // The 184 payload symbols, levels from the sync: outer ±1, inner ±1/3
            let mut soft = vec![0f32; PAYLOAD_BITS];
            for k in 0..184 {
                let v = (at(&self.y, self.base, n + ((8 + k) * SPS) as u64) - b) / (3.0 * a);
                let (msb, lsb) = (-v, v.abs() - 2.0 / 3.0);
                for (j, s) in [msb, lsb].into_iter().enumerate() {
                    let i = 2 * k + j;
                    soft[interleave(i)] = if rand_bit(i) { -s } else { s };
                }
            }
            // A frame that does not decode is no frame: a sync found by searching may be data
            // that looks like one (silence repeats the same frame every 40 ms)
            let ber = frame_ber(kind, &soft);
            if ber > if locked { 0.15 } else { 0.08 } {
                self.bad_run += 1;
                if !locked || self.bad_run >= 3 {
                    self.bad_run = 0;
                    self.scan = if locked { n + FRAME as u64 } else { self.scan + 1 };
                    continue;
                }
            } else {
                self.bad_run = 0;
            }
            match kind {
                SYNC_LSF => self.on_lsf(&soft, now),
                SYNC_STR => self.on_stream(&soft, now),
                _ => {}
            }
            self.status.frames += 1;
            self.last_frame = now;
            self.expect = Some(n + FRAME as u64);
            self.scan = n + FRAME as u64;
        }
        // Keep what the next search still needs
        let keep_from = self.scan.saturating_sub(8).min(self.base + self.y.len() as u64);
        let drop = (keep_from - self.base) as usize;
        self.y.drain(..drop);
        self.base += drop as u64;
        if now - self.last_frame > 0.5 && self.status.receiving {
            self.end_of_transmission(now);
        }
    }

    fn count_errors(&mut self, soft: &[f32], bits: &[u8], pattern: &[u8]) {
        let re = conv_encode(bits, pattern);
        let mut it = soft.iter();
        let (mut e, mut n) = (0u32, 0u32);
        for &r in &re {
            if let Some(&s) = it.next() {
                n += 1;
                e += ((s > 0.0) as u8 != r) as u32;
            }
        }
        self.errs.0 = (self.errs.0 * 7 / 8) + e;
        self.errs.1 = (self.errs.1 * 7 / 8) + n;
        self.status.ber = self.errs.0 as f32 / self.errs.1.max(1) as f32;
    }

    fn on_lsf(&mut self, soft: &[f32], now: f64) {
        let d = depuncture(soft, &P1, 488);
        let bits = viterbi(&d);
        self.count_errors(soft, &bits[..240], &P1);
        if let Some(l) = Lsf::parse(&pack(&bits[..240])) {
            self.status.lsf_ok += 1;
            self.start(l, now);
        }
    }

    fn on_stream(&mut self, soft: &[f32], now: f64) {
        // LICH: a sixth of the LSF, and its counter
        let mut chunk = [0u8; 6];
        let mut ok = true;
        for w in 0..4 {
            match golay24_decode(&soft[w * 24..w * 24 + 24]) {
                Some(v) => {
                    let bitpos = w * 12;
                    for i in 0..12 {
                        if v & (1 << (11 - i)) != 0 {
                            chunk[(bitpos + i) / 8] |= 0x80 >> ((bitpos + i) % 8);
                        }
                    }
                }
                None => ok = false,
            }
        }
        if ok {
            let cnt = (chunk[5] >> 5) as usize;
            if cnt < 6 {
                self.lich[cnt] = Some(chunk[..5].try_into().unwrap());
                if self.lich.iter().all(Option::is_some) {
                    let b: Vec<u8> = self.lich.iter().flat_map(|c| c.unwrap()).collect();
                    if let Some(l) = Lsf::parse(&b) {
                        if self.lsf.as_ref() != Some(&l) {
                            self.start(l, now);
                        }
                    }
                    self.lich = [None; 6];
                }
            }
        }
        // Frame number and 16 bytes of payload
        let d = depuncture(&soft[96..], &P2, 296);
        let bits = viterbi(&d);
        self.count_errors(&soft[96..], &bits[..144], &P2);
        let b = pack(&bits[..144]);
        let fn_ = u16::from_be_bytes([b[0], b[1]]);
        let payload = &b[2..18];
        #[cfg(test)]
        self.got.push(payload.try_into().unwrap());
        self.status.receiving = true;
        if let Some(c) = self.status.current.as_mut() {
            c.last = now;
        } else {
            self.status.current = Some(Heard { src: "?".into(), dst: "?".into(), voice: true, start: now, last: now, ..Default::default() });
        }
        // Voice unless the LSF says otherwise; 3200 by default (two 8-byte frames)
        let (voice, encrypted, mode) = match &self.lsf {
            Some(l) => (l.data_type() >= 2, l.encrypted(), if l.data_type() == 3 { 2 } else { 0 }),
            None => (true, false, 0),
        };
        if voice && !encrypted {
            if self.codec.as_ref().is_none_or(|c| c.mode != mode) {
                match Codec2::new(mode) {
                    Ok(c) => self.codec = Some(c),
                    Err(e) => self.status.codec_error = Some(e),
                }
            }
            if let Some(c) = self.codec.as_mut() {
                let mut pcm = Vec::with_capacity(320);
                c.decode(&payload[..8], &mut pcm);
                if mode == 0 {
                    c.decode(&payload[8..16], &mut pcm);
                }
                #[cfg(test)]
                self.pcm8.extend(&pcm);
                // 8 -> 48 kHz
                let mut z = Vec::with_capacity(pcm.len() * 6);
                for s in pcm {
                    z.push(s);
                    z.extend([0.0; 5]);
                }
                let mut a = Vec::with_capacity(z.len());
                self.up.process(&z, &mut a);
                self.audio.extend(a);
                // Never more than half a second behind
                while self.audio.len() > 24_000 {
                    self.audio.pop_front();
                }
            }
        }
        if fn_ & 0x8000 != 0 {
            self.end_of_transmission(now);
        }
    }

    fn start(&mut self, l: Lsf, now: f64) {
        let same = self.status.current.as_ref().is_some_and(|c| c.src == l.src && c.dst == l.dst);
        if !same {
            if let Some(c) = self.status.current.take() {
                if c.src != "?" {
                    self.remember(c);
                }
            }
            self.status.current = Some(Heard { start: now, ..Default::default() });
        }
        if let Some(c) = self.status.current.as_mut() {
            c.src = l.src.clone();
            c.dst = l.dst.clone();
            c.can = l.can();
            c.voice = l.data_type() >= 2;
            c.encrypted = l.encrypted();
            c.last = now;
        }
        self.lsf = Some(l);
    }

    fn remember(&mut self, c: Heard) {
        self.status.heard.retain(|h| !(h.src == c.src && h.dst == c.dst));
        self.status.heard.insert(0, c);
        self.status.heard.truncate(20);
    }

    fn end_of_transmission(&mut self, _now: f64) {
        self.status.receiving = false;
        if let Some(c) = self.status.current.take() {
            if c.src != "?" {
                self.remember(c);
            }
        }
        self.lsf = None;
        self.lich = [None; 6];
    }

    pub fn json(&self) -> serde_json::Value {
        let h = |h: &Heard| {
            serde_json::json!({"src": h.src, "dst": h.dst, "can": h.can, "voice": h.voice, "encrypted": h.encrypted,
                "start": h.start, "last": h.last})
        };
        serde_json::json!({
            "active": true,
            "receiving": self.status.receiving,
            "current": self.status.current.as_ref().map(h),
            "heard": self.status.heard.iter().map(h).collect::<Vec<_>>(),
            "frames": self.status.frames,
            "ber": self.status.ber,
            "codecError": self.status.codec_error,
        })
    }

    pub fn describe(&self) -> String {
        let c = self.status.current.as_ref().map_or("—".to_string(), |c| format!("{} → {}", c.src, c.dst));
        format!(
            "{} {c} | {} trames, {} LSF, BER {:.1} % | entendus : {}{}",
            if self.status.receiving { "émission" } else { "veille" },
            self.status.frames,
            self.status.lsf_ok,
            self.status.ber * 100.0,
            self.status.heard.iter().map(|h| format!("{}→{}", h.src, h.dst)).collect::<Vec<_>>().join(", "),
            self.status.codec_error.as_ref().map_or(String::new(), |e| format!(" | codec2 : {e}"))
        )
    }
}

/// Share of the received bits that disagree with the decoded frame re-encoded
fn frame_ber(kind: u16, soft: &[f32]) -> f32 {
    let (soft, pattern, len, bits) = match kind {
        SYNC_LSF => (soft, &P1[..], 488, 240),
        SYNC_STR => (&soft[96..], &P2[..], 296, 144),
        // Packet frames: 200 bits of data, an end flag and a 5-bit counter
        SYNC_PKT => (soft, &P3[..], 420, 206),
        _ => return 0.0,
    };
    let decoded = viterbi(&depuncture(soft, pattern, len));
    let re = conv_encode(&decoded[..bits], pattern);
    let errs = re.iter().zip(soft).filter(|(&r, &s)| (s > 0.0) as u8 != r).count();
    errs as f32 / re.len().max(1) as f32
}

/// Convolutional encoding with puncturing (as the transmitter does), for the error count and
/// the tests
pub fn conv_encode(bits: &[u8], pattern: &[u8]) -> Vec<u8> {
    let mut sr = 0u8;
    let mut out = Vec::new();
    let mut p = 0;
    for i in 0..bits.len() + 4 {
        let b = bits.get(i).copied().unwrap_or(0);
        let reg = (sr << 1) | b;
        let g = [((reg & 0b11001).count_ones() & 1) as u8, ((reg & 0b10111).count_ones() & 1) as u8];
        sr = reg & 0x0F;
        for v in g {
            if pattern[p] == 1 {
                out.push(v);
            }
            p = (p + 1) % pattern.len();
        }
    }
    out
}

// ---------------------------------------------------------------- transmitter

pub fn unpack(b: &[u8]) -> Vec<u8> {
    b.iter().flat_map(|&x| (0..8).map(move |i| (x >> (7 - i)) & 1)).collect()
}

pub fn encode_callsign(s: &str) -> [u8; 6] {
    const CHARS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-/.";
    let v = s.chars().rev().fold(0u64, |a, c| a * 40 + CHARS.find(c).unwrap() as u64);
    v.to_be_bytes()[2..].try_into().unwrap()
}

/// Symbols of a frame (sync then payload), as libm17's gen_frame
fn frame_symbols(sync: u16, type3: &[u8]) -> Vec<f32> {
    let mut s = sync_pattern(sync).to_vec();
    for i in 0..184 {
        let mut b = [0u8; 2];
        for (j, v) in b.iter_mut().enumerate() {
            let n = 2 * i + j;
            *v = type3[interleave(n)] ^ rand_bit(n) as u8;
        }
        s.push([1.0, 3.0, -1.0, -3.0][(b[0] * 2 + b[1]) as usize]);
    }
    s
}

pub fn lsf_bytes(src: &str, dst: &str, kind: u16) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(encode_callsign(dst));
    b.extend(encode_callsign(src));
    b.extend(kind.to_be_bytes());
    b.extend([0u8; 14]);
    let c = crc(&b);
    b.extend(c.to_be_bytes());
    b
}

/// A voice transmission as a transmitter sends it (for tests and test files): preamble, LSF,
/// one stream frame per 16-byte payload (Codec2 3200), EOT; 48 kHz complex baseband, FM
/// ±800 Hz per symbol unit, RRC shaped, with uniform noise of this amplitude
pub fn modulate(src: &str, dst: &str, payloads: &[[u8; 16]], noise: f32) -> Vec<C32> {
    let n = payloads.len() as u16;
    let lsf = lsf_bytes(src, dst, 0b0000_0000_0000_0101); // stream, voice
    let mut syms: Vec<f32> = (0..192).map(|i| if i % 2 == 0 { 3.0 } else { -3.0 }).collect();
    syms.extend(frame_symbols(SYNC_LSF, &conv_encode(&unpack(&lsf), &P1)));
    for fnum in 0..n {
        let cnt = (fnum % 6) as usize;
        let mut lich = lsf[cnt * 5..cnt * 5 + 5].to_vec();
        lich.push((cnt as u8) << 5);
        let mut t3 = Vec::new();
        let lb = unpack(&lich);
        for w in 0..4 {
            let v = lb[w * 12..w * 12 + 12].iter().fold(0u16, |a, &b| (a << 1) | b as u16);
            let c = golay24_encode(v);
            t3.extend((0..24).map(|i| ((c >> (23 - i)) & 1) as u8));
        }
        let fnv = if fnum == n - 1 { fnum | 0x8000 } else { fnum };
        let mut pl = fnv.to_be_bytes().to_vec();
        pl.extend(payloads[fnum as usize]);
        t3.extend(conv_encode(&unpack(&pl), &P2));
        syms.extend(frame_symbols(SYNC_STR, &t3));
    }
    syms.extend(sync_pattern(EOT));
    syms.extend([3.0; 184]);
    // RRC shaping, FM
    let mut up = vec![0f32; syms.len() * SPS];
    for (i, &s) in syms.iter().enumerate() {
        up[i * SPS] = s * SPS as f32;
    }
    let mut shaped = Vec::new();
    DecimFir::new(rrc_taps(), 1).process(&up, &mut shaped);
    let mut ph = 0f64;
    let mut seed = 1u64;
    shaped
        .iter()
        .map(|&f| {
            ph += 2.0 * std::f64::consts::PI * 800.0 * f as f64 / RATE;
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let r = ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * noise;
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let q = ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * noise;
            C32::new(ph.cos() as f32 + r, ph.sin() as f32 + q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;



    /// Reference values of libm17's unit tests
    #[test]
    fn reference_vectors() {
        assert_eq!(crc(b""), 0xFFFF);
        assert_eq!(crc(b"A"), 0x206E);
        assert_eq!(crc(b"123456789"), 0x772B);
        assert_eq!(golay24_encode(0x0D78), 0x0D7880F);
        assert_eq!(encode_callsign("N0CALL"), [0x00, 0x00, 0x4B, 0x13, 0xD1, 0x06]);
        assert_eq!(callsign(0x4B13D106), "N0CALL");
        // libm17's interleaver table starts 0, 137, 90, 227, 180, 317, 270, 39, 360
        assert_eq!((0..9).map(interleave).collect::<Vec<_>>(), vec![0, 137, 90, 227, 180, 317, 270, 39, 360]);
        assert_eq!(P1.iter().filter(|&&p| p == 0).count() * 8, 120);
    }

    #[test]
    fn golay_corrects_three_errors() {
        let c = golay24_encode(0x0D78);
        let mut soft: Vec<f32> = (0..24).map(|i| if (c >> (23 - i)) & 1 == 1 { 1.0 } else { -1.0 }).collect();
        for i in [2, 9, 17] {
            soft[i] = -soft[i];
        }
        assert_eq!(golay24_decode(&soft), Some(0x0D78));
    }




    #[test]
    fn decodes_a_transmission() {
        let p: Vec<[u8; 16]> = (0..30u8).map(|f| std::array::from_fn(|i| f.wrapping_mul(7).wrapping_add(i as u8))).collect();
        let iq = modulate("N0CALL", "ALL", &p, 0.4);
        let mut d = M17Decoder::new();
        let mut now = 100.0;
        for c in iq.chunks(4800) {
            d.process(c, now);
            now += 0.1;
        }
        assert!(d.status.lsf_ok >= 1, "{}", d.describe());
        assert!(d.status.frames >= 30, "{}", d.describe());
        let h = d.status.heard.first().expect("heard");
        assert_eq!((h.src.as_str(), h.dst.as_str()), ("N0CALL", "ALL"));
        assert!(d.status.ber < 0.02, "{}", d.describe());
        assert_eq!(d.got, p, "payloads");
    }

    /// Joined mid-transmission: the callsigns come from the LICH
    #[test]
    fn callsigns_from_lich_alone() {
        let iq = modulate("F4ABC", "M17-FRA", &[[0u8; 16]; 40], 0.3);
        let mut d = M17Decoder::new();
        // Skip the preamble and the LSF
        let skip = (192 + 192) * SPS + 100;
        let mut now = 0.0;
        for c in iq[skip..].chunks(4800) {
            d.process(c, now);
            now += 0.1;
        }
        let h = d.status.heard.first().unwrap_or_else(|| panic!("{}", d.describe()));
        assert_eq!((h.src.as_str(), h.dst.as_str()), ("F4ABC", "M17-FRA"));
    }
}

#[cfg(test)]
mod codec_probe {
    /// The voice of a file of Codec2 frames through the whole receiver, against Codec2 alone
    #[test]
    #[ignore]
    fn probe() {
        let raw = std::fs::read(std::env::var("M17_C2").unwrap()).unwrap();
        let frames: Vec<[u8; 16]> = raw.as_chunks::<16>().0.to_vec();
        let mut c = super::Codec2::new(0).unwrap();
        let mut want = Vec::new();
        for f in raw.as_chunks::<8>().0 {
            c.decode(f, &mut want);
        }
        let iq = super::modulate("F4LSD", "ALL", &frames, 0.2);
        let mut d = super::M17Decoder::new();
        let mut got = Vec::new();
        for ch in iq.chunks(4800) {
            d.process(ch, 0.0);
            got.extend(d.audio.drain(..));
        }
        let okp = d.got.iter().zip(&frames).filter(|(a, b)| a == b).count();
        eprintln!("payloads {} / {} right; first got {:02x?} want {:02x?}", okp, frames.len(), d.got[0], frames[0]);
        let p8 = &d.pcm8;
        let same = p8.iter().zip(&want).filter(|(a, b)| (*a - *b).abs() < 1e-6).count();
        eprintln!("pcm8 {} identical {}", p8.len(), same);
        let g8: Vec<f32> = got.iter().step_by(6).copied().collect();
        let best = (0..200)
            .map(|lag| {
                let n = 40_000.min(g8.len() - lag);
                let (mut sxy, mut sxx, mut syy) = (0f64, 0f64, 0f64);
                for i in 0..n {
                    let (x, y) = (g8[i + lag] as f64, want[i] as f64);
                    sxy += x * y;
                    sxx += x * x;
                    syy += y * y;
                }
                (sxy / (sxx * syy).sqrt(), lag)
            })
            .fold((0f64, 0usize), |a, b| if b.0 > a.0 { b } else { a });
        eprintln!("got {} want {} best corr {:.3} at lag {}", got.len() / 6, want.len(), best.0, best.1);
    }
}
