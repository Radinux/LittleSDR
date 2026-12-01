//! LittleSDR engine: IQ sources, a demodulation chain that reconfigures live (sample rate,
//! mode, VFO) without stopping the stream or the sound, and audio outputs.
//! Separate from the Android app for now; the same engine is meant to drive LittleSDR on
//! Android (through JNI) and on Linux.
// The settings' json! literal (one entry per receiver setting) goes past the default depth
#![recursion_limit = "256"]

pub mod aac;
pub mod adsb;
pub mod audio;
pub mod audio_fx;
pub mod cw;
pub mod dab;
pub mod dsp;
pub mod drm;
pub mod engine;
pub mod ft8;
pub mod linear;
pub mod lrpt;
pub mod m17;
pub mod meter;
pub mod rds;
pub mod recorder;
pub mod rs;
pub mod rtty;
pub mod service;
#[cfg(target_os = "android")]
pub mod android;
pub mod source;
pub mod sstv;
pub mod stereo;
pub mod vor;
pub mod xaac;

/// The engine's own version, apart from the apps built on it: "majeure.ajouts.corrections",
/// its generation (2: stable), the features added and the fixes made ("+" when built with changes not yet committed; see
/// build.rs), else the crate's
pub const VERSION: &str = if env!("LITTLESDR_ADDITIONS").is_empty() { env!("CARGO_PKG_VERSION") } else { env!("LITTLESDR_ADDITIONS") };
/// The commit it was built from (empty outside a git checkout)
pub const COMMIT: &str = env!("LITTLESDR_COMMIT");

/// What the engine is and can do, for an app's "about": version, commit, receivers, modes,
/// and the audio decoders this build has
pub fn info_json() -> String {
    serde_json::json!({
        "version": VERSION,
        "commit": COMMIT,
        "receivers": service::sources::available().collect::<Vec<_>>(),
        "modes": engine::Mode::ALL.iter().map(|m| format!("{m:?}")).collect::<Vec<_>>(),
        "aac": cfg!(faad),
        "xheaac": cfg!(xaac),
    })
    .to_string()
}
