//! The service with a KiwiSDR source: the display frame (server waterfall or local)
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("KiwiSDR");
    svc.kiwi_set_site(&a[2]);
    svc.set_mode(2); // AM
    svc.tune(a[3].parse::<f64>().unwrap() * 1e3);
    svc.start();
    let show = |t: &str| {
        let s = svc.state();
        println!("{t}: centre {:.1} kHz, span {:.1} kHz, vfo offset {:+.1} kHz, level {:.0} dB, rate {:.0}", s[1] / 1e3, s[2] / 1e3, s[3] / 1e3, s[5], svc.sample_rate());
    };
    for k in 0..3 {
        std::thread::sleep(std::time::Duration::from_secs(2));
        show(&format!("t={}s", 2 * k + 2));
    }
    // Zoom in on the tuned frequency (a tenth of the span)
    let span = svc.state()[2];
    let off = svc.state()[3];
    svc.set_view(span / 10.0, off);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("zoom in");
    // Tune far away: the waterfall follows
    svc.tune(6_070_000.0);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("6070 kHz");
    let menu = svc.source_menu("", false, 0, 0.0, "");
    println!("menu status: {}", menu.split("\"value\":").last().unwrap_or("").chars().take(160).collect::<String>());
    svc.stop();
}
