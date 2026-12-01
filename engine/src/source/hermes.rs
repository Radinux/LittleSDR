//! OpenHPSDR protocol 1 receivers over the network (UDP 1024): Hermes-Lite 2, Hermes, Angelia,
//! Orion, Red Pitaya (HPSDR firmware), ANAN boards still on protocol 1.
//!
//! Discovery: `EF FE 02` + 60 zeros, broadcast (or to the address given); the board answers
//! `EF FE 02|03` (03: busy), its MAC, firmware version and board id. Start / stop: `EF FE 04 01|00`.
//! Both ways the stream is made of 1032-byte packets: `EF FE 01`, endpoint (6 from the board,
//! 2 to it), a sequence number, then two 512-byte frames: `7F 7F 7F`, five control bytes
//! C0..C4, and 504 bytes of samples (one receiver: 63 x I 24 bits, Q 24 bits, mic 16 bits, big
//! endian). Each frame sent to the board sets one register (C0 = address << 1): 0x00 rate and
//! receiver count, 0x02 receiver 1 frequency, 0x0A gain (Hermes-Lite LNA, else attenuator).

use super::{IqBlock, Source, SourceConfig, SourceCtl};
use crate::dsp::C32;
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 1024;
/// The rates protocol 1 has
pub const RATES: [f64; 4] = [48e3, 96e3, 192e3, 384e3];
/// Hermes-Lite 2 LNA range (dB); other boards: 0 dB down to -31 dB of attenuation
pub const GAIN_MIN: f32 = -12.0;
pub const GAIN_MAX: f32 = 48.0;

#[derive(Clone, Debug, Default)]
pub struct HermesStatus {
    pub message: String,
}

pub struct Hermes {
    /// Address (host or host:port); empty: broadcast discovery
    pub host: String,
    pub status: Arc<Mutex<HermesStatus>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub addr: SocketAddr,
    pub mac: [u8; 6],
    pub firmware: u8,
    pub id: u8,
    pub busy: bool,
}

impl Board {
    pub fn name(&self) -> &'static str {
        match self.id {
            0 => "Metis",
            1 => "Hermes",
            2 => "Griffin",
            4 => "Angelia",
            5 => "Orion",
            6 => "Hermes-Lite",
            10 => "Orion MkII",
            _ => "HPSDR",
        }
    }
    pub fn is_lite(&self) -> bool {
        self.id == 6
    }
}

fn parse_reply(b: &[u8], from: SocketAddr) -> Option<Board> {
    if b.len() < 11 || b[0] != 0xEF || b[1] != 0xFE || !(b[2] == 2 || b[2] == 3) {
        return None;
    }
    let mut mac = [0u8; 6];
    mac.copy_from_slice(&b[3..9]);
    Some(Board { addr: from, mac, firmware: b[9], id: b[10], busy: b[2] == 3 })
}

/// Boards answering on the network (broadcast) or at `host`, within `wait`
pub fn discover(host: Option<&str>, wait: Duration) -> Result<Vec<Board>, String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP : {e}"))?;
    sock.set_broadcast(true).ok();
    let mut q = [0u8; 63];
    q[..3].copy_from_slice(&[0xEF, 0xFE, 0x02]);
    let target = match host {
        Some(h) => resolve(h)?,
        None => SocketAddr::from(([255, 255, 255, 255], PORT)),
    };
    sock.send_to(&q, target).map_err(|e| format!("découverte : {e}"))?;
    let t0 = Instant::now();
    let mut found = Vec::new();
    let mut buf = [0u8; 128];
    while t0.elapsed() < wait {
        sock.set_read_timeout(Some((wait - t0.elapsed()).max(Duration::from_millis(1)))).ok();
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if let Some(b) = parse_reply(&buf[..n], from) {
                    if !found.iter().any(|x: &Board| x.addr == b.addr) {
                        found.push(b);
                    }
                }
            }
            Err(_) => break,
        }
    }
    Ok(found)
}

fn resolve(h: &str) -> Result<SocketAddr, String> {
    use std::net::ToSocketAddrs;
    let hp = if h.contains(':') { h.to_string() } else { format!("{h}:{PORT}") };
    hp.to_socket_addrs().map_err(|e| format!("{h} : {e}"))?.next().ok_or_else(|| format!("{h} : adresse introuvable"))
}

fn rate_code(rate: u32) -> u8 {
    match rate {
        r if r >= 384_000 => 3,
        r if r >= 192_000 => 2,
        r if r >= 96_000 => 1,
        _ => 0,
    }
}

pub fn rate_of(rate: u32) -> u32 {
    48_000 << rate_code(rate)
}

/// Control frames for the registers we use: (C0, C1..C4)
fn registers(rate: u32, freq: u64, gain: Option<f32>, lite: bool) -> [[u8; 5]; 3] {
    let f = (freq.min(u32::MAX as u64) as u32).to_be_bytes();
    // 0x00: rate; C4: duplex (receiver frequency apart from the transmitter's), 1 receiver
    let general = [0x00, rate_code(rate), 0x00, 0x00, 0x04];
    let rx1 = [0x04, f[0], f[1], f[2], f[3]];
    let g = gain.unwrap_or(20.0).clamp(GAIN_MIN, GAIN_MAX);
    let gain_reg = if lite {
        // Hermes-Lite 2: LNA gain -12..+48 dB, bit 6 = use this value
        [0x14, 0, 0, 0, 0x40 | ((g - GAIN_MIN).round() as u8 & 0x3F)]
    } else {
        // Step attenuator 0..31 dB (bit 5 = enabled): a gain below 0 dB attenuates
        [0x14, 0, 0, 0, 0x20 | ((-g).clamp(0.0, 31.0).round() as u8)]
    };
    [general, rx1, gain_reg]
}

/// A packet to the board carrying two control frames (and silence for the transmitter)
fn host_packet(seq: u32, a: &[u8; 5], b: &[u8; 5]) -> [u8; 1032] {
    let mut p = [0u8; 1032];
    p[..4].copy_from_slice(&[0xEF, 0xFE, 0x01, 0x02]);
    p[4..8].copy_from_slice(&seq.to_be_bytes());
    for (k, c) in [a, b].into_iter().enumerate() {
        let o = 8 + 512 * k;
        p[o..o + 3].copy_from_slice(&[0x7F, 0x7F, 0x7F]);
        p[o + 3..o + 8].copy_from_slice(c);
    }
    p
}

/// Samples of a 1032-byte packet from the board (one receiver)
pub fn parse_samples(p: &[u8], out: &mut Vec<C32>) -> bool {
    if p.len() != 1032 || p[..4] != [0xEF, 0xFE, 0x01, 0x06] {
        return false;
    }
    for k in 0..2 {
        let f = &p[8 + 512 * k..8 + 512 * (k + 1)];
        if f[..3] != [0x7F, 0x7F, 0x7F] {
            continue;
        }
        for s in f[8..].chunks_exact(8) {
            let i = i32::from_be_bytes([s[0], s[1], s[2], 0]) >> 8;
            let q = i32::from_be_bytes([s[3], s[4], s[5], 0]) >> 8;
            out.push(C32::new(i as f32 / 8_388_608.0, q as f32 / 8_388_608.0));
        }
    }
    true
}

impl Source for Hermes {
    fn name(&self) -> String {
        if self.host.is_empty() {
            "HPSDR (Hermes)".into()
        } else {
            format!("HPSDR {}", self.host)
        }
    }

    fn run(self: Box<Self>, cfg: SourceConfig, out: SyncSender<IqBlock>, ctl: Receiver<SourceCtl>) -> Result<(), String> {
        let say = |m: String| self.status.lock().unwrap().message = m;
        let host = Some(self.host.trim()).filter(|h| !h.is_empty());
        say("recherche du récepteur…".into());
        let boards = discover(host, Duration::from_millis(1500))?;
        let Some(board) = boards.into_iter().next() else {
            let e = match host {
                Some(h) => format!("aucun récepteur HPSDR ne répond à {h}"),
                None => "aucun récepteur HPSDR sur le réseau local (indiquez son adresse)".into(),
            };
            say(e.clone());
            return Err(e);
        };
        if board.busy {
            let e = format!("{} {} : déjà utilisé par un autre logiciel", board.name(), board.addr.ip());
            say(e.clone());
            return Err(e);
        }
        let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP : {e}"))?;
        sock.set_read_timeout(Some(Duration::from_millis(500))).ok();
        let to = board.addr;
        let lite = board.is_lite();
        let (mut rate, mut center, mut gain) = (rate_of(cfg.rate), cfg.center, cfg.gain);
        let mut seq = 0u32;
        let io = |e: std::io::Error| format!("envoi : {e}");
        let send_regs = |seq: &mut u32, rate: u32, center: u64, gain: Option<f32>| -> std::io::Result<()> {
            let r = registers(rate, center, gain, lite);
            sock.send_to(&host_packet(*seq, &r[0], &r[1]), to)?;
            *seq = seq.wrapping_add(1);
            sock.send_to(&host_packet(*seq, &r[2], &r[0]), to)?;
            *seq = seq.wrapping_add(1);
            Ok(())
        };
        // Registers first, then start the stream
        send_regs(&mut seq, rate, center, gain).map_err(io)?;
        let mut start = [0u8; 64];
        start[..4].copy_from_slice(&[0xEF, 0xFE, 0x04, 0x01]);
        sock.send_to(&start, to).map_err(io)?;
        say(format!("{} {} (firmware {}) : réception à {} kS/s", board.name(), to.ip(), board.firmware, rate / 1000));
        let stop = |sock: &UdpSocket| {
            let mut p = [0u8; 64];
            p[..4].copy_from_slice(&[0xEF, 0xFE, 0x04, 0x00]);
            let _ = sock.send_to(&p, to);
        };

        let mut buf = [0u8; 1500];
        let mut samples = Vec::with_capacity(8192);
        let mut last_regs = Instant::now();
        let mut silent = 0;
        let mut settle_ms = 0.0;
        loop {
            let mut changed = false;
            loop {
                match ctl.try_recv() {
                    Ok(SourceCtl::Rate(r)) => {
                        let r = rate_of(r);
                        if r != rate {
                            rate = r;
                            changed = true;
                            settle_ms = 20.0;
                        }
                    }
                    Ok(SourceCtl::Center(f)) => {
                        center = f;
                        changed = true;
                    }
                    Ok(SourceCtl::Gain(g)) => {
                        gain = g;
                        changed = true;
                    }
                    Ok(SourceCtl::Stop) | Err(TryRecvError::Disconnected) => {
                        stop(&sock);
                        return Ok(());
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                }
            }
            // The registers again now and then: a board restarted keeps up
            if changed || last_regs.elapsed() > Duration::from_millis(200) {
                send_regs(&mut seq, rate, center, gain).map_err(io)?;
                last_regs = Instant::now();
            }
            match sock.recv_from(&mut buf) {
                Ok((n, from)) if from.ip() == to.ip() => {
                    silent = 0;
                    if parse_samples(&buf[..n], &mut samples) && samples.len() >= 4096 {
                        let block = IqBlock { samples: std::mem::take(&mut samples), rate: rate as f64, center: center as f64, settle_ms, time: None };
                        settle_ms = 0.0;
                        if out.send(block).is_err() {
                            stop(&sock);
                            return Ok(());
                        }
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    silent += 1;
                    if silent >= 6 {
                        stop(&sock);
                        let e = format!("{} {} ne répond plus", board.name(), to.ip());
                        say(e.clone());
                        return Err(e);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_24_bits() {
        let mut p = [0u8; 1032];
        p[..4].copy_from_slice(&[0xEF, 0xFE, 0x01, 0x06]);
        for k in 0..2 {
            let o = 8 + 512 * k;
            p[o..o + 3].copy_from_slice(&[0x7F; 3]);
            // First sample: I = -1 (FF FF FF), Q = +0.5 (40 00 00)
            p[o + 8..o + 14].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0x40, 0x00, 0x00]);
        }
        let mut v = Vec::new();
        assert!(parse_samples(&p, &mut v));
        assert_eq!(v.len(), 126);
        assert!((v[0].re + 1.0 / 8_388_608.0).abs() < 1e-9);
        assert!((v[0].im - 0.5).abs() < 1e-6);
        assert_eq!(v[63], v[0]);
    }

    #[test]
    fn registers_encode() {
        let r = registers(192_000, 7_074_000, Some(20.0), true);
        assert_eq!(r[0], [0x00, 2, 0, 0, 0x04]);
        assert_eq!(&r[1][1..], &7_074_000u32.to_be_bytes());
        assert_eq!(r[2][4], 0x40 | 32);
        assert_eq!(rate_of(250_000), 192_000);
    }
}
