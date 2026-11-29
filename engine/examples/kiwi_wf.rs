//! Prints a KiwiSDR's own waterfall lines: kiwi_wf HOST:PORT [centre kHz] [span kHz]
use littlesdr::source::kiwisdr::KiwiWaterfall;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let w = KiwiWaterfall::start(&a[1]);
    let c: f64 = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(15_000.0) * 1e3;
    let s: f64 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(30_000.0) * 1e3;
    w.set_view(c, s);
    for _ in 0..8 {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let rows = w.take_rows();
        if let Some(r) = rows.last() {
            let max = r.dbm.iter().cloned().fold(f32::MIN, f32::max);
            let mut v = r.dbm.clone();
            v.sort_by(|a, b| a.total_cmp(b));
            println!("{} lines/s, {:.1} - {:.1} kHz ({} bins of {:.1} Hz), median {:.0} dBm, max {:.0} dBm",
                rows.len(), r.start / 1e3, (r.start + r.bin_hz * r.dbm.len() as f64) / 1e3, r.dbm.len(), r.bin_hz, v[v.len() / 2], max);
        } else {
            println!("no line ({})", w.status.lock().unwrap());
        }
    }
}
