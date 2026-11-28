//! Writes an M17 test transmission as a 48 kHz IQ WAV, from Codec2 3200 frames.
//! Usage: m17_gen <codec2 frames (16 bytes per M17 frame)> <out.wav> [SRC] [DST] [noise]
use littlesdr::m17;
use std::io::Write;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let raw = std::fs::read(&a[1]).expect("frames");
    let frames: Vec<[u8; 16]> = raw.as_chunks::<16>().0.to_vec();
    let src = a.get(3).map_or("F4LSD", |s| s.as_str());
    let dst = a.get(4).map_or("ALL", |s| s.as_str());
    let noise: f32 = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(0.2);
    // Half a second of nothing before and after (noise only)
    let mut iq = m17::modulate(src, dst, &[], noise);
    iq.clear();
    let quiet = |n: usize, seed: &mut u64| -> Vec<(f32, f32)> {
        (0..n)
            .map(|_| {
                *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let r = ((*seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * noise;
                (r, -r * 0.7)
            })
            .collect()
    };
    let mut seed = 9u64;
    let mut s: Vec<(f32, f32)> = quiet(24_000, &mut seed);
    s.extend(m17::modulate(src, dst, &frames, noise).iter().map(|z| (z.re, z.im)));
    s.extend(quiet(24_000, &mut seed));
    let mut f = std::fs::File::create(&a[2]).unwrap();
    let n = (s.len() * 4) as u32;
    f.write_all(b"RIFF").unwrap();
    f.write_all(&(36 + n).to_le_bytes()).unwrap();
    f.write_all(b"WAVEfmt ").unwrap();
    for v in [16u32.to_le_bytes().to_vec(), 1u16.to_le_bytes().to_vec(), 2u16.to_le_bytes().to_vec(), 48_000u32.to_le_bytes().to_vec(), (48_000u32 * 4).to_le_bytes().to_vec(), 4u16.to_le_bytes().to_vec(), 16u16.to_le_bytes().to_vec()] {
        f.write_all(&v).unwrap();
    }
    f.write_all(b"data").unwrap();
    f.write_all(&n.to_le_bytes()).unwrap();
    let mut b = Vec::with_capacity(n as usize);
    for (i, q) in s {
        b.extend(((i * 0.5 * 32767.0) as i16).to_le_bytes());
        b.extend(((q * 0.5 * 32767.0) as i16).to_le_bytes());
    }
    f.write_all(&b).unwrap();
}
