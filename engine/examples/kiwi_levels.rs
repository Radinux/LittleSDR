//! KiwiSDR through the service: the display's levels with the server waterfall calibrated
//!   cargo run --release --example kiwi_levels -- <config dir> host:port <kHz>
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("KiwiSDR");
    svc.kiwi_set_site(&a[2]);
    svc.set_mode(4);
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3);
    svc.start();
    for t in 1..=10 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let s = svc.state();
        let mut v = svc.history().lock().unwrap().latest.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        let (floor, top) = if v.is_empty() { (0.0, 0.0) } else { (v[v.len() / 2], v[v.len() - 1]) };
        println!("t={t}s span {:.0} kHz server {} | floor {floor:.0} dB, strongest {top:.0} dB, channel {:.0} dB", s[2] / 1e3, s[11] != 0.0, s[5]);
    }
    svc.stop();
}
