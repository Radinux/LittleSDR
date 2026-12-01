//! ADALM-Pluto (AD9363/AD9364) through iiod, the libiio network server it runs: TCP 30431,
//! at 192.168.2.1 when plugged by USB (network over USB), or its LAN address (Pluto+, USB
//! Ethernet adapter). Plain-text protocol, one command per line, answered by an integer line:
//!
//! - `WRITE <dev> INPUT|OUTPUT <chan> <attr> <len>` then the value: settings of `ad9361-phy`
//!   (RX LO = output `altvoltage0` frequency; rate, RF bandwidth, gain = input `voltage0`);
//! - `OPEN cf-ad9361-lpc <samples> <mask>` (mask 3: I and Q of receiver 1), then
//!   `READBUF cf-ad9361-lpc <bytes>`: chunks of `<n>\n`, the channel mask once
//!   (`00000003\n`), and n bytes of 16-bit little-endian I, Q (12 significant bits).

use super::{IqBlock, Source, SourceConfig, SourceCtl};
use crate::dsp::C32;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PORT: u16 = 30431;
pub const DEFAULT_HOST: &str = "192.168.2.1";
/// Rates without the AD9361's FIR filter (2.083 MS/s is its floor); above ~4 MS/s the USB
/// network link and the phone struggle
pub const RATES: [f64; 6] = [2.1e6, 2.4e6, 3e6, 4e6, 6e6, 8e6];
pub const GAIN_MAX: f32 = 71.0;
const PHY: &str = "ad9361-phy";
const RX: &str = "cf-ad9361-lpc";

#[derive(Clone, Debug, Default)]
pub struct PlutoStatus {
    pub message: String,
}

pub struct Pluto {
    pub host: String,
    pub status: Arc<Mutex<PlutoStatus>>,
}

struct Iiod {
    w: TcpStream,
    r: BufReader<TcpStream>,
}

impl Iiod {
    fn connect(host: &str) -> Result<Iiod, String> {
        let hp = if host.contains(':') { host.to_string() } else { format!("{host}:{PORT}") };
        let addr = hp.to_socket_addrs().map_err(|e| format!("{host} : {e}"))?.next().ok_or_else(|| format!("{host} : adresse introuvable"))?;
        let w = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).map_err(|e| format!("{hp} : {e}"))?;
        w.set_nodelay(true).ok();
        w.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let r = BufReader::with_capacity(256 * 1024, w.try_clone().map_err(|e| e.to_string())?);
        Ok(Iiod { w, r })
    }

    fn line(&mut self) -> Result<String, String> {
        let mut l = String::new();
        if self.r.read_line(&mut l).map_err(|e| format!("lecture : {e}"))? == 0 {
            return Err("le Pluto a fermé la connexion".into());
        }
        Ok(l.trim().to_string())
    }

    fn int(&mut self) -> Result<i64, String> {
        let l = self.line()?;
        l.parse().map_err(|_| format!("réponse inattendue du Pluto : {l:?}"))
    }

    fn cmd(&mut self, c: &str) -> Result<i64, String> {
        self.w.write_all(format!("{c}\r\n").as_bytes()).map_err(|e| format!("envoi : {e}"))?;
        self.int()
    }

    fn write_attr(&mut self, dev: &str, out: bool, chan: &str, attr: &str, v: &str) -> Result<(), String> {
        let c = format!("WRITE {dev} {} {chan} {attr} {}\r\n", if out { "OUTPUT" } else { "INPUT" }, v.len());
        self.w.write_all(c.as_bytes()).and_then(|_| self.w.write_all(v.as_bytes())).map_err(|e| format!("envoi : {e}"))?;
        let r = self.int()?;
        if r < 0 {
            return Err(format!("{chan} {attr} = {v} refusé ({r})"));
        }
        Ok(())
    }

    fn tune(&mut self, hz: u64) -> Result<(), String> {
        self.write_attr(PHY, true, "altvoltage0", "frequency", &hz.to_string())
    }

    fn rate(&mut self, sr: u32) -> Result<(), String> {
        self.write_attr(PHY, false, "voltage0", "sampling_frequency", &sr.to_string())?;
        // Analogue filter a bit narrower than the rate
        self.write_attr(PHY, false, "voltage0", "rf_bandwidth", &((sr as f64 * 0.8) as u32).max(200_000).to_string())
    }

    fn gain(&mut self, g: Option<f32>) -> Result<(), String> {
        match g {
            None => self.write_attr(PHY, false, "voltage0", "gain_control_mode", "slow_attack"),
            Some(db) => {
                self.write_attr(PHY, false, "voltage0", "gain_control_mode", "manual")?;
                self.write_attr(PHY, false, "voltage0", "hardwaregain", &format!("{:.0}", db.clamp(0.0, GAIN_MAX)))
            }
        }
    }
}

/// 16-bit little-endian I, Q (12 significant bits) to complex samples
pub fn s16_to_iq(b: &[u8], out: &mut Vec<C32>) {
    out.extend(b.chunks_exact(4).map(|s| C32::new(i16::from_le_bytes([s[0], s[1]]) as f32 / 2048.0, i16::from_le_bytes([s[2], s[3]]) as f32 / 2048.0)));
}

impl Source for Pluto {
    fn name(&self) -> String {
        format!("PlutoSDR {}", self.host())
    }

    fn run(self: Box<Self>, cfg: SourceConfig, out: SyncSender<IqBlock>, ctl: Receiver<SourceCtl>) -> Result<(), String> {
        let say = |m: String| self.status.lock().unwrap().message = m;
        let host = self.host();
        say(format!("connexion à {host}…"));
        let mut io = match Iiod::connect(&host) {
            Ok(io) => io,
            Err(e) => {
                let e = format!("{e} (Pluto branché en USB : 192.168.2.1)");
                say(e.clone());
                return Err(e);
            }
        };
        let (mut rate, mut center, mut gain) = (cfg.rate.max(2_083_334), cfg.center, cfg.gain);
        let setup = |io: &mut Iiod, rate: u32, center: u64, gain: Option<f32>| -> Result<(), String> {
            io.rate(rate)?;
            io.tune(center)?;
            io.gain(gain)
        };
        if let Err(e) = setup(&mut io, rate, center, gain) {
            say(e.clone());
            return Err(e);
        }
        // ~20 ms per buffer at the rate asked
        let samples = (rate / 50).clamp(16_384, 262_144) as usize;
        let r = io.cmd(&format!("OPEN {RX} {samples} 00000003"))?;
        if r < 0 {
            let e = format!("ouverture du flux refusée ({r}) : le Pluto est-il utilisé ailleurs ?");
            say(e.clone());
            return Err(e);
        }
        say(format!("PlutoSDR {host} : réception à {:.3} MS/s", rate as f64 / 1e6));
        let mut data = vec![0u8; samples * 4];
        let mut settle_ms = 0.0;
        let result = loop {
            let mut changed = false;
            let mut fail = None;
            loop {
                match ctl.try_recv() {
                    Ok(SourceCtl::Rate(r)) if r.max(2_083_334) != rate => {
                        rate = r.max(2_083_334);
                        changed = true;
                        settle_ms = 20.0;
                    }
                    Ok(SourceCtl::Center(f)) if f != center => {
                        center = f;
                        if let Err(e) = io.tune(center) {
                            fail = Some(e);
                            break;
                        }
                    }
                    Ok(SourceCtl::Gain(g)) => {
                        gain = g;
                        let _ = io.gain(gain);
                    }
                    Ok(SourceCtl::Stop) | Err(TryRecvError::Disconnected) => {
                        let _ = io.cmd(&format!("CLOSE {RX}"));
                        return Ok(());
                    }
                    Ok(_) => {}
                    Err(TryRecvError::Empty) => break,
                }
            }
            if let Some(e) = fail {
                break Err(e);
            }
            if changed {
                if let Err(e) = io.rate(rate) {
                    break Err(e);
                }
            }
            // One buffer: chunks of "<n>\n", the mask after the first, then n bytes
            if let Err(e) = io.w.write_all(format!("READBUF {RX} {}\r\n", data.len()).as_bytes()) {
                break Err(format!("envoi : {e}"));
            }
            let mut got = 0;
            let mut mask_read = false;
            let res: Result<(), String> = (|| {
                while got < data.len() {
                    let n = io.int()?;
                    if n < 0 {
                        return Err(format!("lecture du flux refusée ({n})"));
                    }
                    if n == 0 {
                        break;
                    }
                    if !mask_read {
                        io.line()?;
                        mask_read = true;
                    }
                    let n = (n as usize).min(data.len() - got);
                    io.r.read_exact(&mut data[got..got + n]).map_err(|e| format!("lecture : {e}"))?;
                    got += n;
                }
                Ok(())
            })();
            if let Err(e) = res {
                break Err(e);
            }
            let mut iq = Vec::with_capacity(got / 4);
            s16_to_iq(&data[..got - got % 4], &mut iq);
            let block = IqBlock { samples: iq, rate: rate as f64, center: center as f64, settle_ms, time: None };
            settle_ms = 0.0;
            if out.send(block).is_err() {
                let _ = io.cmd(&format!("CLOSE {RX}"));
                return Ok(());
            }
        };
        if let Err(e) = &result {
            say(e.clone());
        }
        result
    }
}

impl Pluto {
    fn host(&self) -> String {
        let h = self.host.trim().trim_start_matches("ip:");
        if h.is_empty() { DEFAULT_HOST.into() } else { h.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_16_bits() {
        let mut v = Vec::new();
        s16_to_iq(&[0x00, 0x08, 0x00, 0xFC], &mut v);
        assert_eq!(v, vec![C32::new(1.0, -0.5)]);
    }
}
