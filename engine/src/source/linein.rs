//! Sound from an audio input — a line in, a USB sound card — carrying a hardware tuner's
//! demodulated audio: 48 kHz stereo frames, left as I and right as Q, so it travels through
//! the same path as IQ (Engine::process_line takes it from there).

use crate::dsp::C32;

pub const RATE: f64 = 48_000.0;

pub struct LineIn {
    imp: imp::Input,
    /// Linear resampling to 48 kHz when the device runs at another rate
    step: f64,
    pos: f64,
    last: C32,
}

impl LineIn {
    pub fn open() -> Result<LineIn, String> {
        let imp = imp::Input::open(RATE as u32)?;
        let step = imp.rate() / RATE;
        Ok(LineIn { imp, step, pos: 0.0, last: C32::new(0.0, 0.0) })
    }

    /// About `frames` frames at 48 kHz (blocks until they came in, ~100 ms at most)
    pub fn read(&mut self, frames: usize, out: &mut Vec<C32>) -> Result<(), String> {
        let mut raw = Vec::new();
        let want = ((frames as f64) * self.step).ceil() as usize;
        let ch = self.imp.read(want.max(1), &mut raw)?;
        let input: Vec<C32> = raw.chunks_exact(ch).map(|f| C32::new(f[0], if ch > 1 { f[1] } else { f[0] })).collect();
        if (self.step - 1.0).abs() < 1e-6 {
            out.extend_from_slice(&input);
            return Ok(());
        }
        // Between the previous block's last frame (index -1) and this one's
        while self.pos < input.len() as f64 - 1.0 {
            let i = self.pos.floor();
            let f = (self.pos - i) as f32;
            let a = if i < 0.0 { self.last } else { input[i as usize] };
            let b = input[(i + 1.0) as usize];
            out.push(a + (b - a) * f);
            self.pos += self.step;
        }
        if let Some(&l) = input.last() {
            self.last = l;
            self.pos -= input.len() as f64;
        }
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod imp {
    pub struct Input(crate::android::audio::Capture);
    impl Input {
        pub fn open(rate: u32) -> Result<Input, String> {
            crate::android::audio::Capture::open(rate).map(Input)
        }
        pub fn rate(&self) -> f64 {
            self.0.rate
        }
        /// Appends interleaved frames, returns the channel count
        pub fn read(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, String> {
            self.0.read(frames, out)?;
            Ok(self.0.channels)
        }
    }
}

#[cfg(all(not(target_os = "android"), feature = "audio"))]
mod imp {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc;
    use std::time::Duration;

    /// The default input device; cpal streams are not Send, so it lives on its own thread
    pub struct Input {
        rx: mpsc::Receiver<Vec<f32>>,
        _stop: mpsc::Sender<()>,
        rate: f64,
        channels: usize,
        pending: Vec<f32>,
    }

    impl Input {
        pub fn open(rate: u32) -> Result<Input, String> {
            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(64);
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let (ready_tx, ready_rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("line in".into())
                .spawn(move || {
                    let r = (|| -> Result<(cpal::Stream, f64, usize), String> {
                        let dev = cpal::default_host().default_input_device().ok_or("aucune entrée son")?;
                        // 48 kHz when the device has it, else its own rate
                        let cfg: cpal::StreamConfig = dev
                            .supported_input_configs()
                            .map_err(|e| e.to_string())?
                            .filter(|c| c.sample_format() == cpal::SampleFormat::F32 && c.min_sample_rate().0 <= rate && c.max_sample_rate().0 >= rate)
                            .max_by_key(|c| c.channels().min(2))
                            .map(|c| c.with_sample_rate(cpal::SampleRate(rate)).into())
                            .or_else(|| dev.default_input_config().ok().map(|c| c.into()))
                            .ok_or("entrée son sans format utilisable")?;
                        let (r, ch) = (cfg.sample_rate.0 as f64, cfg.channels as usize);
                        let stream = dev
                            .build_input_stream(&cfg, move |d: &[f32], _: &cpal::InputCallbackInfo| { let _ = tx.try_send(d.to_vec()); }, |e| eprintln!("[line in] {e}"), None)
                            .map_err(|e| e.to_string())?;
                        stream.play().map_err(|e| e.to_string())?;
                        Ok((stream, r, ch))
                    })();
                    match r {
                        Ok((stream, r, ch)) => {
                            let _ = ready_tx.send(Ok((r, ch)));
                            let _ = stop_rx.recv();
                            drop(stream);
                        }
                        Err(e) => {
                            let _ = ready_tx.send(Err(e));
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
            let (rate, channels) = ready_rx.recv().map_err(|e| e.to_string())??;
            Ok(Input { rx, _stop: stop_tx, rate, channels, pending: Vec::new() })
        }
        pub fn rate(&self) -> f64 {
            self.rate
        }
        pub fn read(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<usize, String> {
            let want = frames * self.channels;
            while self.pending.len() < want {
                match self.rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(d) => self.pending.extend(d),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(_) => return Err("entrée son interrompue".into()),
                }
            }
            let n = (self.pending.len() / self.channels).min(frames) * self.channels;
            out.extend(self.pending.drain(..n));
            Ok(self.channels)
        }
    }
}

#[cfg(all(not(target_os = "android"), not(feature = "audio")))]
mod imp {
    pub struct Input;
    impl Input {
        pub fn open(_: u32) -> Result<Input, String> {
            Err("pas d'entrée son dans cette version (fonction audio)".into())
        }
        pub fn rate(&self) -> f64 {
            48_000.0
        }
        pub fn read(&mut self, _: usize, _: &mut Vec<f32>) -> Result<usize, String> {
            Err("pas d'entrée son".into())
        }
    }
}
