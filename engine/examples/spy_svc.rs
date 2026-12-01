//! The service with a SpyServer source: the display frame (server spectrum or local)
//!   cargo run --release --example spy_svc -- <config dir> host:port <kHz>
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("SpyServer");
    svc.source_menu("spy_host", false, 0, 0.0, &a[2]);
    svc.set_mode(2); // AM
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3);
    svc.start();
    let show = |t: &str| {
        let s = svc.state();
        println!("{t}: centre {:.1} kHz, span {:.1} kHz, vfo offset {:+.1} kHz, level {:.0} dB, rate {:.0}", s[1] / 1e3, s[2] / 1e3, s[3] / 1e3, s[5], svc.sample_rate());
    };
    for k in 0..2 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        show(&format!("t={}s", 2 * k + 2));
    }
    let (span, off) = (svc.state()[2], svc.state()[3]);
    svc.set_view(span / 10.0, off);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("zoom in");
    svc.set_view(span * 2.0, off);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("zoom out");
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3 + 400e3);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("+400 kHz");
    svc.stop();
}
