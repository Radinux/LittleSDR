//! A hardware tuner over XDR (TEF6686 Wi-Fi, xdrd) through the service, as the app does it:
//! tuning, RDS, stereo, the band map and a band scan
//!   cargo run --release --example xdr_svc -- <config dir> host:port password <MHz>
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("TEF6686");
    svc.source_menu("xdr_host", false, 0, 0.0, &a[2]);
    svc.source_menu("xdr_password", false, 0, 0.0, &a[3]);
    svc.set_mode(1); // WFM
    svc.tune(a[4].parse::<f64>().unwrap() * 1e6);
    println!("start {}", svc.start());
    let show = |t: &str| {
        let s = svc.state();
        let st: Vec<String> = svc.fm_stations().iter().map(|(f, l)| format!("{:.1} ({l:.0})", f / 1e6)).collect();
        println!("{t}: vfo {:.2} MHz, frame {:.2} MHz ± {:.2}, level {:.0} dB, server {} | rds {} | stations {}", s[0] / 1e6, s[1] / 1e6, s[2] / 2e6, s[5], s[11] != 0.0, svc.rds_json(), st.join(", "));
    };
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("tuned");
    svc.tune(101.1e6);
    std::thread::sleep(std::time::Duration::from_secs(2));
    show("101.1");
    println!("scan started {}", svc.band_scan());
    while svc.band_scanning() {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    std::thread::sleep(std::time::Duration::from_millis(500));
    show("after scan");
    svc.stop();
}
