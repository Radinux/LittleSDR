//! The service with a SpyServer source: the display frame (server spectrum) through a pinch
//! in then out, as the app does it, then a retune far away.
//!   cargo run --release --example spy_svc -- <config dir> host:port <kHz>
use littlesdr::service::Service;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let svc = Service::init(&a[1], 2048);
    svc.select_source("SpyServer");
    svc.source_menu("spy_host", false, 0, 0.0, &a[2]);
    svc.set_mode(2); // AM
    let f0 = a[3].parse::<f64>().unwrap() * 1e3;
    svc.tune(f0);
    svc.start();
    let show = |t: &str| {
        let s = svc.state();
        println!("{t}: centre {:.1} kHz, span {:.1} kHz, server spectrum {}, level {:.0} dB", s[1] / 1e3, s[2] / 1e3, s[11] != 0.0, s[5]);
    };
    std::thread::sleep(std::time::Duration::from_secs(4));
    show("start");
    // A pinch as the app does it: ~3 % per event, the view capped at the span, a wider
    // server step asked as soon as the view passes it (RadioViewModel.setView)
    let mut bw = svc.state()[2];
    let pinch = |bw: &mut f64, factor: f64, steps: usize| {
        for _ in 0..steps {
            let s = svc.state();
            let (sr, server) = (s[2], s[11] != 0.0);
            let want = *bw * factor;
            if server && want > sr * 1.01 {
                svc.set_view(want, 0.0);
            }
            *bw = want.clamp(2000.0, sr);
            svc.set_view(*bw, 0.0);
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    };
    pinch(&mut bw, 0.97, 60);
    show(&format!("pinch in (view {:.0} kHz)", bw / 1e3));
    pinch(&mut bw, 1.03, 30);
    show(&format!("pinch out a bit (view {:.0} kHz)", bw / 1e3));
    pinch(&mut bw, 1.03, 60);
    show(&format!("pinch out (view {:.0} kHz)", bw / 1e3));
    svc.tune(f0 + 400e3);
    std::thread::sleep(std::time::Duration::from_secs(3));
    show("+400 kHz");
    svc.stop();
}
