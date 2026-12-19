//! What the ray queries of the replacements find, by program: lanes that
//! traced, candidates, the texture reads that test them and commits. Counted
//! by `shaders/replace/ray_counts.hlsli`, which `scripts/count-rays.py` builds
//! into a folder of its own; with any other folder there is nothing here.
//!
//! A candidate is a triangle that is not opaque, so the candidates are all that
//! opacity micromaps, or geometry split into opaque and other, could spare.

use std::sync::{Mutex, OnceLock};

/// The counters' first dword in the counts buffer (byte 34064), behind those
/// of the positions, and the dwords a program has.
pub(super) const AT: u32 = super::POSITION_COUNTS_AT + super::POSITION_COUNTS;
const EACH: u32 = 16;
/// Programs there is room for (`RAY_COUNTS_PROGRAM` is below it).
const PROGRAMS: u32 = 80;
pub(super) const DWORDS: u32 = EACH * PROGRAMS;

const COUNTS: usize = 5;
type Counts = [u64; COUNTS];

/// The lines `<number> <hash>` of the folder's `rays.txt`.
fn numbered(text: &str) -> Vec<(usize, String)> {
    let line = |l: &str| {
        let (n, hash) = l.trim().split_once(' ')?;
        n.parse().ok().filter(|&n| n < PROGRAMS as usize).map(|n| (n, hash.to_owned()))
    };
    text.lines().filter_map(line).collect()
}

fn programs() -> &'static [(usize, String)] {
    static PROGRAMS: OnceLock<Vec<(usize, String)>> = OnceLock::new();
    PROGRAMS.get_or_init(|| {
        crate::shader_replace::beside("rays.txt").map(|text| numbered(&text)).unwrap_or_default()
    })
}

/// The counts of program `n`: 64 bits each, the low half first.
fn counts(words: &[u32], n: usize) -> Counts {
    let at = n * EACH as usize;
    std::array::from_fn(|i| u64::from(words[at + 2 * i]) | u64::from(words[at + 2 * i + 1]) << 32)
}

fn line(hash: &str, [lanes, met, candidates, reads, commits]: Counts, frames: f64) -> String {
    let of = |a: u64, b: u64| if b == 0 { 0.0 } else { a as f64 / b as f64 };
    format!(
        "{hash}: {:.0} lanes, {:.1}% of them met {:.2} candidates each; {:.0} candidates, {:.0} texture reads, {:.0} commits \
         ({:.1}% of the candidates)",
        lanes as f64 / frames,
        100.0 * of(met, lanes),
        of(candidates, met),
        candidates as f64 / frames,
        reads as f64 / frames,
        commits as f64 / frames,
        100.0 * of(commits, candidates),
    )
}

/// Called with the frame line, says it every thirty seconds.
pub(crate) fn report() {
    struct Last {
        at: std::time::Instant,
        frame: u64,
        counts: Vec<Counts>,
    }
    static LAST: Mutex<Option<Last>> = Mutex::new(None);
    if programs().is_empty() {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|l| l.at.elapsed().as_secs() < 30) {
        return;
    }
    let Some(ready) = super::made() else { return };
    // SAFETY: the counts buffer's mapping, which has these dwords; shaders add
    // to it while it is read (a count may be one behind).
    let words = unsafe { std::slice::from_raw_parts((ready.counts_data as *const u32).add(AT as usize), DWORDS as usize) }.to_vec();
    let now: Vec<Counts> = programs().iter().map(|(n, _)| counts(&words, *n)).collect();
    let frame = crate::frame::current();
    if let Some(last) = last.as_ref() {
        let frames = frame.saturating_sub(last.frame).max(1) as f64;
        let mut ran: Vec<(Counts, &str)> = programs()
            .iter()
            .zip(now.iter().zip(&last.counts))
            .map(|((_, hash), (now, last))| (std::array::from_fn(|i| now[i].saturating_sub(last[i])), hash.as_str()))
            .filter(|(c, _): &(Counts, _)| c[0] != 0)
            .collect();
        ran.sort_by_key(|(c, _)| std::cmp::Reverse((c[2], c[0])));
        let all = ran.iter().fold([0; COUNTS], |sum: Counts, (c, _)| std::array::from_fn(|i| sum[i] + c[i]));
        let lines: Vec<String> = ran.iter().map(|(c, hash)| line(hash, *c, frames)).collect();
        tracing::info!("ray queries, a frame over {frames:.0} frames: {}; {}", line("all", all, frames), lines.join("; "));
    }
    *last = Some(Last { at: std::time::Instant::now(), frame, counts: now });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shaders_count_where_they_are_read() {
        let header = include_str!("../../../../shaders/replace/ray_counts.hlsli");
        assert!(header.contains(&format!("#define RAY_COUNTS_AT {}u", AT * 4)));
        assert!(header.contains(&format!("RAY_COUNTS_AT + {}u * RAY_COUNTS_PROGRAM + 8u * i", EACH * 4)));
        assert!(COUNTS * 2 <= EACH as usize);
    }

    #[test]
    fn a_programs_counts_are_its_own() {
        assert_eq!(numbered("0 aa\n\nx bb\n3 cc\n80 dd\n"), [(0, "aa".to_owned()), (3, "cc".to_owned())]);
        let mut words = vec![0u32; 64];
        (words[16], words[17], words[24], words[32]) = (5, 1, 7, 9);
        assert_eq!(counts(&words, 1), [(1 << 32) + 5, 0, 0, 0, 7]);
        assert_eq!(
            line("aa", [1000, 250, 500, 400, 100], 10.0),
            "aa: 100 lanes, 25.0% of them met 2.00 candidates each; 50 candidates, 40 texture reads, 10 commits (20.0% of the candidates)"
        );
    }
}
