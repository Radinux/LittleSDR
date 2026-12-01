# LittleSDR Engine

The software-defined radio engine behind [LittleSDR](https://github.com/Radinux/LittleSDR),
in Rust: receivers, signal processing, demodulators and decoders, the display spectrum and its
Vulkan rendering. The same engine drives the Android app (through JNI) and the Linux desktop
app, and runs on its own as a command-line receiver.

**Goal:** change any receiver setting (sample rate, mode, frequency, receiver) while listening,
without stopping the device or cutting the sound.

It is developed inside the LittleSDR repository (`engine/`); this repository is its copy on
its own, updated from there.

## Version

The engine has its own version, apart from the apps built on it: **`2.<features>.<fixes>`**.
2 is the stable generation (1 was the beta); the two other numbers count the features added
to the engine and the fixes made. In LittleSDR, `build.rs` counts them from the engine's
commits at each build: each says what it is in a `Moteur: ajout|correction|entretien` trailer
(feature, fix, maintenance — the latter counted in neither), and `history.tsv` classifies the
commits made before that rule. Here, each update from LittleSDR writes the version in
`VERSION`. A build with uncommitted changes ends in `+`. `littlesdr --version` prints it with
the commit.

## Receivers

| Receiver | How |
|---|---|
| RTL-SDR (Blog V4 included) | USB, `librtlsdr`; Android: USB file descriptor |
| Airspy R2 / Mini, Airspy HF+ | USB, `libairspy` / `libairspyhf` loaded at run time |
| HackRF One | USB, `libhackrf` |
| SDRplay RSP | SDRplay API 3 (Linux) |
| PlutoSDR | network (iiod, TCP 30431): USB at 192.168.2.1, or on the LAN |
| SoapySDR | any device with a SoapySDR module (Linux) |
| HPSDR protocol 1 (Hermes-Lite 2, Hermes, Angelia, Orion, Red Pitaya) | UDP 1024, discovery |
| TEF6686 / TEF6687 radios (Wi-Fi XDR mode), xdrd | XDR protocol (TCP 7373): the tuner demodulates, its sound comes in through the audio input; RDS, stereo, band scan |
| rtl_tcp | network |
| SpyServer | network, with the server's own spectrum of its whole band |
| SDR++ server | network |
| KiwiSDR | WebSocket, 12 kHz IQ, with the server's 0–30 MHz waterfall |
| IQ WAV files | played back in real time, looped |

## Modes and decoders

- **Analogue:** WFM (stereo, RDS: station name, radiotext, programme type), NFM, AM, DSB,
  USB, LSB, CW, raw IQ; adjustable bandwidth, noise blanker, noise reduction, automatic notch,
  switchable audio filter chain.
- **DAB+:** OFDM mode I, FIC, MSC, HE-AAC (FAAD2), programme text, slideshow, single
  frequency networks, loss concealment.
- **DRM:** OFDM (robustness modes A–D), FAC, SDC, MSC, AAC (FAAD2 DRM build) and xHE-AAC
  (libxaac), text messages, loss concealment.
- **Meteor-M LRPT:** QPSK / OQPSK, Viterbi, Reed-Solomon, MSU-MR pictures.
- **ADS-B** (1090 MHz), **VOR** (radial and Morse ident), **M17** (digital voice, Codec2),
  **FT8 / FT4**, **RTTY**, **CW** skimmer, **SSTV** (Martin, Scottie, Robot, PD).
- Recorder (audio, or IQ of the whole band or of the tuned channel), signal meter.

## Use

```
cargo build --release
./target/release/littlesdr --freq 96.5M                       # RTL-SDR on USB, WFM
./target/release/littlesdr --spy host:5555 --freq 7.1M --mode lsb
./target/release/littlesdr --kiwi host:8073 --freq 13790k --mode drm
./target/release/littlesdr --file pass.wav --mode lrpt
./target/release/littlesdr --version
```

Receivers: `--usb [N]`, `--rtltcp`, `--spy`, `--kiwi`, `--hackrf [--amp]`, `--soapy ARGS`,
`--sdrpp`, `--file IQ.wav [--loop] [--center HZ]`. Commands typed while it runs: `freq 101.1M`
(`freq +500` to step), `rate 1.024M`, `mode …`, `bw 2.4k`, `gain 30|auto`, `stereo on|off`,
`nb on|off`, `fx nr on`, `dab list`, `dab play <name>`, `ft8 on`, `rec iq`, `status`, `quit`;
`littlesdr --help` lists them all. `--script "5s rate 1.024M; 10s quit"` runs commands at
given times.

The `examples/` decode recordings (`dab_file`, `drm_file`, `lrpt_file`, `ft8_file`,
`sstv_file`, `adsb_file`…) and probe network receivers (`spy_svc`, `kiwi_svc`,
`fm_stations`…).

## As a library

`littlesdr::service::Service` is what the apps use: it owns the receiver, the DSP thread, the
display spectrum and waterfall history, the sound, the decoders' state and persisted
settings, and is driven by plain calls (`select_source`, `tune`, `set_mode`, `start`,
`state`…) and JSON for the richer state. `src/android/` adds the JNI entry points and the
Vulkan renderer of the Android app.

## Build notes

- Linux: `librtlsdr`, `libfaad` (AAC) from the system; `third_party/libxaac/build` (or
  `LIBXAAC_DIR`) for xHE-AAC. Without a decoder the engine still builds, that audio stays
  silent.
- Android: `scripts/build-android-aac.sh` and `scripts/build-android-codec2.sh` build the
  decoders for the app's ABIs.

## Licence

GPL-3.0-or-later (see `LICENSE`).
