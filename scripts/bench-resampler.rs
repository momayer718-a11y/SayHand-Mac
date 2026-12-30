use std::hint::black_box;
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn clock_gettime_nsec_np(id: i32) -> u64;
}
fn cpu() -> u64 {
    unsafe { clock_gettime_nsec_np(16) }
}
macro_rules! version {
    ($name:ident, $path:literal) => {
        mod $name {
            include!($path);
            #[inline(never)]
            pub fn samples(rate: u32, pcm: &[f32], blocks: &[usize]) -> Vec<f32> {
                let mut r = Resampler::new(rate, 24000);
                let mut y = Vec::with_capacity(2 * 24000 + 64);
                let mut start = 0;
                for n in blocks.iter().cycle() {
                    let end = (start + n).min(pcm.len());
                    r.feed(&pcm[start..end], &mut y);
                    if end == pcm.len() {
                        break;
                    }
                    start = end;
                }
                y
            }
        }
    };
}
version!(old, "original.rs");
version!(new, "proposed.rs");
fn main() {
    let mut total = 0usize;
    let mut seed = 90_u32;
    for hz in [
        8000u32, 11025, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 192000,
    ] {
        let pcm: Vec<f32> = (0..hz * 2)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                match i % 31 {
                    0 => 0.,
                    1 => 1.,
                    2 => -1.,
                    _ => (seed as i32 as f32) / 2147483648.,
                }
            })
            .collect();
        let mut times = [vec![], vec![]];
        let mut wall = [vec![], vec![]];
        let mut count = 0;
        for r in 0..if hz == 48000 { 11 } else { 3 } {
            let sizes: &[usize] = match r {
                0 => &[1, 13, 17, 31, 511, 333, 2048, 3],
                1 => &[128, 240, 480, 960],
                _ => &[480],
            };
            let mut result = [vec![], vec![]];
            for n in [r % 2, (r + 1) % 2] {
                let start = std::time::Instant::now();
                let t = cpu();
                result[n] = black_box([old::samples, new::samples][n](
                    black_box(hz),
                    black_box(&pcm),
                    sizes,
                ));
                times[n].push(cpu() - t);
                wall[n].push(start.elapsed().as_micros());
            }
            assert_eq!(result[0].len(), result[1].len());
            for (a, b) in result[0].iter().zip(result[1].iter()) {
                assert_eq!(a.to_bits(), b.to_bits(), "rate {hz}");
            }
            count += result[0].len();
        }
        for v in &mut times {
            v.sort();
        }
        for v in &mut wall {
            v.sort();
        }
        let m = times[0].len() / 2;
        println!(
            "rate={hz} exact={count} reps={} cpu_us={}→{} wall_us={}→{} cpu_ratio={:.2}",
            times[0].len(),
            times[0][m] / 1000,
            times[1][m] / 1000,
            wall[0][m],
            wall[1][m],
            times[0][m] as f64 / times[1][m] as f64
        );
        total += count;
    }
    println!("PASS bit-exact samples {total}");
}
