//! FM stations found in the band shown, through the service with a SpyServer
//!   cargo run --release --example fm_stations -- <config dir> host:port <MHz>
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("SpyServer");
    svc.source_menu("spy_host", false, 0, 0.0, &a[2]);
    svc.set_mode(1); // WFM
    svc.tune(a[3].parse::<f64>().unwrap() * 1e6);
    svc.start();
    for t in [3, 6] {
        std::thread::sleep(std::time::Duration::from_secs(3));
        let s = svc.state();
        let st: Vec<String> = svc.fm_stations().iter().map(|(f, l)| format!("{:.1} ({l:.0})", f / 1e6)).collect();
        println!("t={t}s frame {:.3} MHz ± {:.0} kHz: {}", s[1] / 1e6, s[2] / 2e3, st.join(", "));
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    println!("rds {}", svc.rds_json());
    svc.stop();
}
