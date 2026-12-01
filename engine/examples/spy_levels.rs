//! SpyServer through the service: the display's levels (noise floor, strongest) and the
//! channel level, with the server spectrum calibrated to the local one
//!   cargo run --release --example spy_levels -- <config dir> host:port <kHz> [wfm|am]
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("SpyServer");
    svc.source_menu("spy_host", false, 0, 0.0, &a[2]);
    svc.set_mode(if a.get(4).is_some_and(|m| m == "am") { 2 } else { 0 });
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3);
    svc.start();
    for t in 1..=8 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let s = svc.state();
        let h = svc.history().lock().unwrap();
        let mut v = h.latest.clone();
        drop(h);
        v.sort_by(|a, b| a.total_cmp(b));
        let (floor, top) = if v.is_empty() { (0.0, 0.0) } else { (v[v.len() / 2], v[v.len() - 1]) };
        println!("t={t}s span {:.1} kHz server {} | floor {floor:.0} dB, strongest {top:.0} dB, channel {:.0} dB", s[2] / 1e3, s[11] != 0.0, s[5]);
    }
    svc.stop();
}
