#[path = "../../../crates/larp-gpu/src/draw/ridge_words.rs"]
mod words;
use std::{hint::black_box, time::Instant};
fn main() {
    let data: [u32; 4096] = std::array::from_fn(|i| (i as u32 * 635) & 0xfffff);
    let mut out = [0u32; 128];
    let profile = include_str!("../compute2/manifest.csv");
    let mut old = Vec::new();
    let mut new = Vec::new();
    for line in profile.lines().skip(1) {
        let v: Vec<(u8, u32, u8)> = line
            .split(',')
            .last()
            .unwrap()
            .split(';')
            .map(|s| {
                if s == "-" {
                    return (0, 0, b'-');
                }
                let mut t = s.split(':');
                (
                    t.next().unwrap().parse().unwrap(),
                    t.next().unwrap().parse().unwrap(),
                    t.next().unwrap().as_bytes()[0],
                )
            })
            .collect();
        if !v.iter().any(|w| matches!(w.2, b'u' | b'p')) {
            continue;
        }
        let packed = v.iter().any(|w| w.2 == b'p');
        old.push((
            v.iter()
                .map(|&(s, n, m)| (s, n, if m == b'-' { m } else { b'r' }))
                .collect::<Vec<_>>(),
            packed,
        ));
        new.push((v, packed));
    }
    let mut stats = Vec::new();
    for r in 0..28 {
        let mut t = [0.; 2];
        for i in [r % 2, 1 - r % 2] {
            let v = if i == 0 { &old } else { &new };
            let now = Instant::now();
            for _ in 0..1000 {
                for (plan, packed) in v {
                    let len = words::gather(
                        &mut out,
                        black_box(plan),
                        *packed,
                        |k, n| data.get(k as usize * 512 + n).copied(),
                        |w| {
                            for q in w.iter_mut() {
                                *q |= (*q & 3) << 28
                            }
                        },
                    )
                    .unwrap();
                    black_box(&out[..len]);
                }
            }
            t[i] = now.elapsed().as_nanos() as f64 / (1000 * v.len()) as f64;
        }
        if r > 3 {
            stats.push([t[0], t[1], t[1] - t[0]]);
        }
    }
    for i in 0..3 {
        stats.sort_by(|x, y| x[i].total_cmp(&y[i]));
        println!("{} {:.3} ns/dispatch, {} plans", i, stats[12][i], old.len());
    }
}
