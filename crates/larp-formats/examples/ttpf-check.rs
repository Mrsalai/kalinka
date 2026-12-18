//! `ttpf-check <folder>`: every texture's layout against its archive.
use larp_formats::ttpf::{Archive, Record};
use std::collections::BTreeMap;
use std::os::windows::fs::FileExt;

fn archives(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { archives(&p, out) } else if p.extension().is_some_and(|x| x == "ttpf") { out.push(p) }
    }
}

/// How the texture's bytes compare with its layout.
fn verdict(r: &Record, sizes: &[u32], bytes: u64) -> String {
    let kind = format!("{:?}, {}", r.storage(), if r.depth() > 1 { format!("{:?} deep", r.dimension()) } else { "flat".into() });
    let Some(p) = r.parts() else { return format!("no places ({kind})") };
    let total = p.regions.iter().map(|r| r.0 + r.1).max().unwrap_or(0);
    if total != bytes { return format!("layout {} than archive ({kind})", if total > bytes { "larger" } else { "smaller" }) }
    // Every stretch read together starts and ends with a block.
    let mut ends = std::collections::BTreeSet::from([0u64]);
    let mut at = 0;
    for &s in sizes { at += u64::from(s); ends.insert(at); }
    if p.regions.iter().any(|r| !ends.contains(&r.0) || !ends.contains(&(r.0 + r.1))) { return format!("blocks cut elsewhere ({kind})") }
    let mut seen = std::collections::BTreeSet::new();
    for part in &p.parts {
        for level in part.levels.clone() {
            let (from, to) = p.level(part, level);
            if from < part.from as i64 && r.storage() != larp_formats::ttpf::Storage::Prefixes || from < 0 || to > part.to as i64 { return format!("level outside its part ({kind})") }
            seen.insert((level, part.slice));
        }
    }
    let slices = if r.dimension() == larp_formats::texture::Dimension::Tex3d { 1 } else { r.depth() };
    if seen.len() as u32 != r.mips() * slices { return format!("levels missing ({kind})") }
    format!("right ({kind})")
}

fn main() -> std::io::Result<()> {
    let mut files = Vec::new();
    archives(std::path::Path::new(&std::env::args().nth(1).expect("a folder")), &mut files);
    let mut all: BTreeMap<String, (u64, u64, Vec<String>)> = BTreeMap::new();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let parts: Vec<_> = std::thread::scope(|s| {
        let t: Vec<_> = (0..8).map(|_| s.spawn(|| {
            let mut mine: BTreeMap<String, (u64, u64, Vec<String>)> = BTreeMap::new();
            while let Some(p) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let f = std::fs::File::open(p).expect("open");
                let a = Archive::read(f.metadata().expect("size").len(), |at, b| { let mut n = 0; while n < b.len() { let k = f.seek_read(&mut b[n..], at + n as u64)?; if k == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()) } n += k } Ok(()) });
                let a = match a { Ok(a) => a, Err(e) => { mine.entry(format!("archive not read: {e}")).or_default().2.push(p.display().to_string()); continue } };
                let mut order: Vec<usize> = (0..a.records.len()).collect();
                order.sort_by_key(|&i| a.records[i].position());
                for (k, &i) in order.iter().enumerate() {
                    let r = &a.records[i];
                    let end = order.get(k + 1).map_or(a.size, |&j| a.records[j].position());
                    let sizes: Vec<u32> = a.blocks_in(r.position(), end).iter().map(|b| b.size).collect();
                    let e = mine.entry(verdict(r, &sizes, end - r.position())).or_default();
                    e.0 += 1; e.1 += end - r.position();
                    if e.2.len() < 3 { e.2.push(format!("{}x{}x{} mips {} (own {}, whole sets {}) format {} {:?}, {} bytes, blocks {:?}, words {:08x?}, layout {:?}", r.width(), r.height(), r.depth(), r.mips(), r.words[1] & 7, r.whole_sets(), r.format(), r.dimension(), end - r.position(), sizes, r.words, r.layout(0).map(|l| (l.size, l.slice_size, l.first_tail_mip, l.mips.iter().map(|m| m.offset).collect::<Vec<_>>())))) }
                }
            }
            mine
        })).collect();
        t.into_iter().map(|t| t.join().expect("a worker")).collect()
    });
    for m in parts { for (k, v) in m { let e = all.entry(k).or_default(); e.0 += v.0; e.1 += v.1; for x in v.2 { if e.2.len() < 3 { e.2.push(x) } } } }
    println!("{} archives, {} textures", files.len(), all.values().map(|v| v.0).sum::<u64>());
    for (k, (n, b, x)) in &all { println!("{n:8}  {:8.2} GB  {k}", *b as f64 / 1e9); if !k.starts_with("right") { for x in x { println!("            {x}") } } }
    Ok(())
}
