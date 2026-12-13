#[path = "../../../crates/larp-gpu/src/draw/ridge_words.rs"]
mod words;
use std::{hint::black_box as bb, time::Instant};
type Word = (u8, u32, u8);
struct Case {
    raw: Vec<Word>,
    dense: Vec<Word>,
    slots: Vec<u8>,
    own: Vec<u32>,
    starts: Vec<(u8, usize, usize, Option<usize>, usize, usize)>,
    tables: Vec<(u8, Vec<u32>)>,
    packed: bool,
}
#[inline(never)]
fn call(c: &Case, new: bool, buf: &mut [u32]) -> usize {
    if new {
        let mut rows: [&[u32]; 8] = [&[]; 8];
        for (dst, slot) in rows.iter_mut().zip(&c.slots) {
            *dst = &{
                let p = c.starts.iter().find(|p| p.0 == *slot).unwrap();
                match p.3 {
                    Some(s) => c.own.get(s..s.checked_add(p.1).unwrap()).unwrap(),
                    None => c.tables[p.2].1.get(..p.1).unwrap(),
                }
            };
        }
        words::gather(
            buf,
            &c.dense,
            c.packed,
            |i, k| rows.get(i as usize)?.get(k).copied(),
            |_| {},
        )
        .unwrap()
    } else {
        words::gather(
            buf,
            &c.raw,
            c.packed,
            |slot, k| {
                let p = c.starts.iter().find(|p| p.0 == slot)?;
                if k >= p.1 {
                    return None;
                }
                match p.3 {
                    Some(s) => c.own.get(s.checked_add(k)?).copied(),
                    None => c.tables[p.2].1.get(k).copied(),
                }
            },
            |_| {},
        )
        .unwrap()
    }
}
fn main() {
    let mut cases = Vec::new();
    for l in include_str!("../dispatch/manifest.csv").lines().skip(1) {
        let mut raw = vec![];
        let mut dense = vec![];
        let mut slots = vec![];
        let mut tables = vec![];
        for t in l.split(',').nth(4).unwrap().split(';') {
            if t == "-" {
                raw.push((0, 0, b'-'));
                dense.push((0, 0, b'-'));
                continue;
            }
            let mut z = t.split(':');
            let s: u8 = z.next().unwrap().parse().unwrap();
            let k: u32 = z.next().unwrap().parse().unwrap();
            let m = z.next().unwrap().as_bytes()[0];
            if !slots.contains(&s) {
                slots.push(s);
                tables.push((s, Vec::<u32>::new()))
            }
            let i = slots.iter().position(|&x| x == s).unwrap();
            let a = &mut tables[i].1;
            if a.len() <= k as usize {
                a.resize(k as usize + 1, 0)
            }
            a[k as usize] = ((s as u32) * 777 + k).wrapping_mul(123456791);
            raw.push((s, k, m));
            dense.push((i as u8, k, m));
        }
        let packed = raw.iter().any(|w| matches!(w.2, b'b' | b'z' | b'p'));
        let mut own = vec![];
        let starts = tables
            .iter()
            .enumerate()
            .map(|(i, (slot, w))| {
                let n = own.len();
                own.extend(w);
                (
                    *slot,
                    w.len(),
                    i,
                    if slot % 2 == 0 { Some(n) } else { None },
                    0,
                    0,
                )
            })
            .collect();
        let c = Case {
            own,
            starts,
            raw,
            dense,
            slots,
            tables,
            packed,
        };
        let mut a = [0; 128];
        let mut b = [0; 128];
        assert_eq!(call(&c, false, &mut a), call(&c, true, &mut b));
        assert_eq!(a, b);
        cases.push(c)
    }
    let mut out = [0; 128];
    let mut ts = [vec![], vec![]];
    for r in 0..31 {
        for j in 0..2 {
            let k = (j + r) % 2;
            let start = Instant::now();
            for _ in 0..100 {
                for c in &cases {
                    let n = call(bb(c), k == 1, &mut out);
                    bb(&out[..n]);
                }
            }
            if r >= 6 {
                ts[k].push(start.elapsed().as_nanos() as f64 / (100 * cases.len()) as f64)
            }
        }
    }
    for x in &mut ts {
        x.sort_by(f64::total_cmp);
    }
    println!(
        "Checked {} layouts. Median ns/stage linear={:.2} dense={:.2} delta={:.2}%",
        cases.len(),
        ts[0][12],
        ts[1][12],
        100. * (ts[1][12] / ts[0][12] - 1.)
    );
}
