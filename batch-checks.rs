fn main() {
    bench_more();
    let mut seed = 139u32;
    let mut rnd = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as usize
    };
    let mut free = FreeRuns::new();
    let mut live = Vec::<(u32, u32)>::new();
    for _ in 0..100000 {
        if !live.is_empty() && rnd() % 100 < 45 {
            let (a, n) = live.swap_remove(rnd() % live.len());
            give(&mut free, a, n);
        } else {
            let n = (rnd() % 8192 + 1) as u32;
            let expected = free.address.iter().find(|&(_, l)| *l >= n).map(|(&a, _)| a);
            let got = take_units(&mut free, n);
            assert_eq!(got, expected);
            if let Some(a) = got {
                live.push((a, n));
            }
        }
    }
    for (a, n) in live {
        give(&mut free, a, n);
    }
    assert_eq!(free.address, BTreeMap::from([(0, UNITS)]));
    for _ in 0..1000 {
        let mut map = HashMap::<usize, Vec<u64>>::new();
        let start = rnd() % (12 * REACH);
        let end = start + rnd() % (4 * REACH) + 1;
        let mut remove = vec![];
        let mut spans = vec![];
        for id in 0..200u64 {
            let a = rnd() % (16 * REACH);
            let b = a + (rnd() % (3 * REACH)).max(1);
            for part in a / REACH..=(b - 1) / REACH {
                map.entry(part).or_default().push(id);
            }
            if a < end && b > start {
                remove.push(id);
            }
            spans.push((a, b));
        }
        let mut expected = map.clone();
        for v in expected.values_mut() {
            v.retain(|id| !remove.contains(id));
        }
        expected.retain(|_, v| !v.is_empty());
        let cleaned = clean_buckets(&mut map, &remove, start, end);
        for id in remove {
            let (a, b) = spans[id as usize];
            for part in a / REACH..=(b - 1) / REACH {
                if !cleaned.contains(&part) {
                    map.get_mut(&part).unwrap().retain(|x| *x != id);
                }
            }
        }
        map.retain(|_, v| !v.is_empty());
        assert_eq!(map, expected);
    }
    let mut state = State {
        kept_bits: vec![0; 16],
        kept: 0,
    };
    let mut bits = [false; 1024];
    for _ in 0..50000 {
        let a = rnd() % 1024;
        let n = rnd() % (1025 - a);
        let b = a + n;
        let before = bits[a..b].iter().filter(|v| **v).count() as u32;
        assert_eq!(state.all_kept(a as u32, n as u32), before == n as u32);
        if rnd() % 7 < 4 {
            State::let_go_at(0, &mut state.kept_bits, &mut state.kept, a as u32, n as u32);
            bits[a..b].fill(true);
        } else {
            assert_eq!(state.unkeep(a as u32, n as u32), before);
            bits[a..b].fill(false);
        }
        assert_eq!(state.kept, bits.iter().filter(|v| **v).count() as u32);
    }
    for _ in 0..500 {
        let mut map = BTreeMap::new();
        let mut bits = [false; 4096];
        for _ in 0..200 {
            let a = rnd() % 4000;
            let b = a + 1 + rnd() % 96;
            let old = bits[a..b].iter().filter(|v| **v).count();
            assert_eq!(cover(&mut map, a, b), (b - a - old, old > 0));
            bits[a..b].fill(true);
        }
        let mut check = [false; 4096];
        for (a, b) in map {
            check[a..b].fill(true);
        }
        assert_eq!(check, bits);
    }
    println!("PASS first-fit 100000, release 1000 batches, pages 50000, mip arrivals 100000");
    for n in [8, 64, 256, 1024] {
        let addrs: Vec<u64> = (0..n).collect();
        for batch in [false, true] {
            let t = Instant::now();
            for _ in 0..1000 {
                let mut m = HashMap::from([(0, addrs.clone())]);
                if batch {
                    clean_buckets(&mut m, &addrs, 0, REACH);
                } else {
                    for a in &addrs {
                        m.get_mut(&0).unwrap().retain(|v| v != a);
                    }
                }
                black_box(m);
            }
            println!(
                "release n={n} batch={batch} ns/batch={}",
                t.elapsed().as_nanos() / 1000
            );
        }
    }
}

fn bench_more() {
    for new in [false, true] {
        let mut m = BTreeMap::new();
        let t = Instant::now();
        for i in 0..500000 {
            let f = if new { cover } else { old::cover };
            black_box(f(&mut m, i * 8, i * 8 + 8));
        }
        println!(
            "sequential mip new={new} ns/op={:.2}",
            t.elapsed().as_nanos() as f64 / 500000.
        );
        for n in [1u32, 16, 256] {
            let mut a = State {
                kept_bits: vec![0; 16],
                kept: 0,
            };
            let mut b = old::State {
                kept_bits: vec![0; 16],
                kept: 0,
            };
            let t = Instant::now();
            for i in 0..200000 {
                let start = black_box(i % 512);
                if new {
                    State::let_go_at(0, &mut a.kept_bits, &mut a.kept, start, n);
                    black_box(a.all_kept(start, n));
                    black_box(a.unkeep(start, n));
                } else {
                    old::State::let_go_at(0, &mut b.kept_bits, &mut b.kept, start, n);
                    black_box(b.all_kept(start, n));
                    black_box(b.unkeep(start, n));
                }
            }
            println!(
                "page cycle n={n} new={new} ns/op={:.2}",
                t.elapsed().as_nanos() as f64 / 200000.
            );
        }
        let mut f = FreeRuns::new();
        f.address.clear();
        for i in 0..1024 {
            f.insert(i * 16, 8);
        }
        let t = Instant::now();
        for _ in 0..20000 {
            let n = black_box(64);
            if new {
                black_box(take_units(&mut f, n));
            } else {
                black_box(f.address.iter().find(|&(_, l)| *l >= n));
            }
        }
        println!(
            "fragmented misses new={new} ns/op={:.2}",
            t.elapsed().as_nanos() as f64 / 20000.
        );
    }
}
