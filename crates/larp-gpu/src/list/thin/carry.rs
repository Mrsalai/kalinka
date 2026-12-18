//! The state a title list has set so far, as the calls that set it: what a
//! list of ours needs to go on in the middle of the title's
//! (`LARP_LIST_SPLIT`, [`super::Front::cut`]).
//!
//! The title records some passes as one long list (its lighting: 355
//! indirect dispatches). One thread translates a list from its first call to
//! its last, and the submission waits for the last of them. Setting state
//! costs a hundredth of what a draw does, so the list is cut in parts that
//! each begin with the state of their place, and the parts are translated at
//! the same time.
//!
//! The calls are kept as written and thinned out when there are many: of
//! those that set the same thing the last one stays, in the title's order.

use super::*;

/// Words kept before they are thinned out, at least.
const MANY: usize = 4096;

#[derive(Default)]
pub(super) struct Carry {
    words: Vec<u64>,
    /// Words there were after the last thinning.
    thinned: usize,
}

/// Whether `op` sets state that stays for the calls after it.
pub(super) const fn stays(op: u64) -> bool {
    matches!(
        op,
        TABLE | ROOT_VIEW | COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS | HEAPS | VIEWPORTS | SCISSORS | BLEND_FACTOR
            | INDEX_BUFFER | VERTEX_BUFFERS | TARGETS
    ) || op == Plain::SET_PIPELINE as u64
        || op == Plain::TOPOLOGY as u64
        || op == Plain::STENCIL_REF as u64
        || op == Plain::DEPTH_BOUNDS as u64
        || op == Plain::QUAD_MASK as u64
        || op == Plain::COMPUTE_CONSTANT as u64
        || op == Plain::GRAPHICS_CONSTANT as u64
        || op == Plain::COMPUTE_VIEW as u64
        || op == Plain::GRAPHICS_VIEW as u64
}

/// The bits `[from, from + count)` of a word; none where they do not fit.
fn bits(from: u64, count: u64) -> Option<u64> {
    let end = from.checked_add(count).filter(|&e| e <= 64)?;
    let below = |n: u64| if n == 64 { u64::MAX } else { (1 << n) - 1 };
    Some(below(end) & !below(from))
}

/// What of a root slot's tables was met, from the last call back.
#[derive(Clone, Copy, Default)]
enum Table {
    #[default]
    None,
    /// Bound with no fill of its own at this call: the one before, if it
    /// is of the same table, may say what describes it.
    Open { handle: u64, call: usize },
    Found,
}

/// Which of `calls` (offset and words of each) are needed for the state
/// after the last of them.
fn needed(calls: &[(u64, &[u64])]) -> Vec<bool> {
    let mut keep = vec![false; calls.len()];
    let mut single = 0u64;
    let mut views = [0u64; 2];
    let mut constants = [[0u64; 64]; 2];
    let mut vertex = 0u64;
    let mut tables = [[Table::None; 64]; 2];
    let arg = |w: &[u64], i: usize| w.get(i).copied().unwrap_or(0);
    // Whether some of `new` is not covered yet; covers it. Out of range: kept.
    let cover = |have: &mut u64, new: Option<u64>| {
        new.is_none_or(|new| {
            let open = new & !*have != 0;
            *have |= new;
            open
        })
    };
    for (i, &(op, w)) in calls.iter().enumerate().rev() {
        let (low, high) = (arg(w, 0) as u32 as u64, arg(w, 0) >> 32);
        keep[i] = match op {
            TABLE => {
                let (compute, noted, handle) = ((low & 1) as usize, low & 2 != 0, arg(w, 1));
                let Some(slot) = tables[compute].get_mut(high as usize) else {
                    keep[i] = true;
                    continue;
                };
                match *slot {
                    Table::Found => false,
                    Table::None if noted => {
                        *slot = Table::Found;
                        true
                    }
                    Table::None => {
                        *slot = Table::Open { handle, call: i };
                        true
                    }
                    Table::Open { handle: later, call } if later == handle => {
                        if noted {
                            keep[call] = false;
                            *slot = Table::Found;
                        }
                        noted
                    }
                    Table::Open { .. } => {
                        *slot = Table::Found;
                        false
                    }
                }
            }
            ROOT_VIEW => cover(&mut views[(low & 1) as usize], bits(high, 1)),
            op if op == Plain::COMPUTE_VIEW as u64 => cover(&mut views[1], bits(low, 1)),
            op if op == Plain::GRAPHICS_VIEW as u64 => cover(&mut views[0], bits(low, 1)),
            COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS => constants[usize::from(op == COMPUTE_CONSTANTS)]
                .get_mut(low as usize)
                .is_none_or(|have| cover(have, bits(high, arg(w, 1)))),
            op if op == Plain::COMPUTE_CONSTANT as u64 || op == Plain::GRAPHICS_CONSTANT as u64 => constants
                [usize::from(op == Plain::COMPUTE_CONSTANT as u64)]
                .get_mut(low as usize)
                .is_none_or(|have| cover(have, bits(arg(w, 2), 1))),
            VERTEX_BUFFERS => cover(&mut vertex, bits(low, high)),
            // All of it is set at once.
            op => cover(&mut single, bits(op, 1)),
        };
    }
    keep
}

impl Carry {
    pub(super) fn clear(&mut self) {
        self.words.clear();
        self.thinned = 0;
    }

    /// A call was made: `command`, its header and words.
    #[inline]
    pub(super) fn note(&mut self, command: &[u64]) {
        self.words.extend_from_slice(command);
        if self.words.len() >= MANY.max(self.thinned * 2) {
            self.thin();
        }
    }

    fn thin(&mut self) {
        let calls: Vec<_> = commands(&self.words).collect();
        let keep = needed(&calls);
        let mut words = Vec::with_capacity(self.words.len() / 2);
        for (&(op, w), _) in calls.iter().zip(&keep).filter(|(_, k)| **k) {
            words.push(op | (w.len() as u64) << 16);
            words.extend_from_slice(w);
        }
        self.thinned = words.len();
        self.words = words;
    }

    /// The calls that set the state there is now.
    pub(super) fn state(&mut self) -> &[u64] {
        self.thin();
        &self.words
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The state the calls leave, as `crate::draw::State` keeps it: a table
    /// bound with no fill keeps what described it while its slot has it.
    #[derive(Default, Debug, PartialEq)]
    struct Model {
        root: BTreeMap<(bool, u64), String>,
        table: BTreeMap<(bool, u64), (u64, Option<u64>)>,
        constants: BTreeMap<(bool, u64, u64), u32>,
        vertex: BTreeMap<u64, u64>,
        single: BTreeMap<u64, Vec<u64>>,
    }

    impl Model {
        fn after(words: &[u64]) -> Self {
            let mut m = Model::default();
            for (op, w) in commands(words) {
                match op {
                    TABLE => {
                        let key = (w[0] & 1 != 0, w[0] >> 32);
                        let e = m.table.entry(key).or_default();
                        if w[0] & 2 != 0 {
                            *e = (w[1], Some(w[2]));
                        } else if e.0 != w[1] {
                            *e = (w[1], None);
                        }
                        m.root.insert(key, format!("table {:x}", w[1]));
                    }
                    ROOT_VIEW => _ = m.root.insert((w[0] & 1 != 0, w[0] >> 32), format!("view {:x} {}", w[1], w[2])),
                    COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS => {
                        let values = at_slice::<u32>(w, 2, w[1] as usize);
                        for (i, v) in values.iter().enumerate() {
                            m.constants.insert((op == COMPUTE_CONSTANTS, w[0] & 0xFFFF_FFFF, (w[0] >> 32) + i as u64), *v);
                        }
                    }
                    VERTEX_BUFFERS => {
                        for i in 0..w[0] >> 32 {
                            m.vertex.insert((w[0] & 0xFFFF_FFFF) + i, w[2 + i as usize]);
                        }
                    }
                    op if op == Plain::SET_PIPELINE as u64 => {
                        m.single.insert(op, w.to_vec());
                        m.single.remove(&(Plain::QUAD_MASK as u64));
                    }
                    op => _ = m.single.insert(op, w.to_vec()),
                }
            }
            m
        }
    }

    fn command(op: u64, args: &[u64]) -> Vec<u64> {
        let mut c = vec![op | (args.len() as u64) << 16];
        c.extend_from_slice(args);
        c
    }

    #[test]
    fn the_state_after_thinning_is_the_state_before() {
        let mut seed = 0x1234_5678_9ABC_DEF1u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for round in 0..200 {
            let mut carry = Carry::default();
            let mut all = Vec::new();
            for _ in 0..next(if round % 10 == 0 { 3000 } else { 80 }) + 1 {
                let slot = next(6);
                let compute = next(2);
                let c = match next(9) {
                    0 | 1 => {
                        let noted = next(3) != 0;
                        command(TABLE, &[compute | u64::from(noted) << 1 | slot << 32, 0x100 + next(3), if noted { 1 + next(90) } else { 0 }])
                    }
                    2 => command(ROOT_VIEW, &[compute | (8 + slot) << 32, next(99), next(9)]),
                    3 => {
                        let (from, count) = (next(5), 1 + next(4));
                        let op = if compute == 1 { COMPUTE_CONSTANTS } else { GRAPHICS_CONSTANTS };
                        let values: Vec<u64> = (0..count.div_ceil(2)).map(|_| next(u64::MAX)).collect();
                        let mut args = vec![16 + slot | from << 32, count];
                        args.extend(values);
                        command(op, &args)
                    }
                    4 => command(Plain::SET_PIPELINE as u64, &[next(50)]),
                    5 => command(Plain::QUAD_MASK as u64, &[next(50)]),
                    6 => command(Plain::TOPOLOGY as u64, &[next(5)]),
                    7 => {
                        let (from, count) = (next(4), 1 + next(3));
                        let mut args = vec![from | count << 32, 1];
                        args.extend((0..count).map(|_| next(99)));
                        command(VERTEX_BUFFERS, &args)
                    }
                    _ => command(VIEWPORTS, &[1, next(99)]),
                };
                assert!(stays(c[0] & 0xFFFF));
                carry.note(&c);
                all.extend(c);
            }
            let thin = carry.state().to_vec();
            assert_eq!(Model::after(&all), Model::after(&thin), "round {round}");
            assert!(commands(&thin).count() < 120, "{} calls left", commands(&thin).count());
        }
    }
}
