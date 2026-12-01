//! RTTY through the service with a KiwiSDR, as the app does it: USB with the tones around
//! the decoder's centre, then the decoded text
//!   cargo run --release --example rtty_svc -- <config dir> host:port <carrier kHz> <baud> <shift> [seconds]
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("KiwiSDR");
    svc.kiwi_set_site(&a[2]);
    svc.set_mode(4); // USB
    // USB dial below the carrier: the tones fall around 2210 Hz of audio
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3 - 2_210.0);
    svc.rtty_set("baud", a[4].parse().unwrap());
    svc.rtty_set("shift", a[5].parse().unwrap());
    svc.rtty_set("enabled", 1.0);
    svc.start();
    let secs: u64 = a.get(6).and_then(|s| s.parse().ok()).unwrap_or(40);
    for t in (10..=secs).step_by(10) {
        std::thread::sleep(std::time::Duration::from_secs(10));
        let j: serde_json::Value = serde_json::from_str(&svc.rtty_json()).unwrap();
        let text = j["text"].as_str().unwrap_or("");
        println!("t={t}s open {} tones {:.2} reversed {} | {} chars: {}", j["open"], j["tones"].as_f64().unwrap_or(0.0), j["reversed"], text.len(), text.chars().rev().take(120).collect::<String>().chars().rev().collect::<String>().replace('\n', " / "));
    }
    svc.stop();
}
