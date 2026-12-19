//! A dispatch of the engine's as one thing: what changed since the one before
//! (pipeline, tables, root views, constants) and what it runs, its groups or
//! the place of the record that holds them.
//!
//! The front end's version of the engine's dispatch functions makes it from
//! the engine's context (`apps/larp` `compute.rs`, `LARP_NATIVE_COMPUTE=packet`)
//! and gives it to the list whole. None of the console's list methods, its
//! command signatures or its argument resources are in between: a dozen calls
//! through a function table become one.
//!
//! What it sets is written in the words the single calls have, so a list cut
//! in parts ([`super::carry`]) goes on from a packet as from those calls, and
//! a packet means what they mean.

use super::*;

/// Words before the calls: the kind of run, and three of its own.
pub(super) const HEAD: usize = 4;
const GROUPS: u64 = 0;
const RECORD: u64 = 1;

/// What a packet runs.
#[derive(Clone, Copy, Debug)]
pub enum Run {
    Groups([u32; 3]),
    /// The three counts at `offset` of a buffer resource of the title's.
    Record { resource: usize, offset: u64 },
}

/// The state a dispatch sets. Made on the engine's thread, right where the
/// engine would call the list.
#[derive(Default)]
pub struct Packet {
    words: smallvec::SmallVec<[u64; 64]>,
    pipeline: usize,
}

impl Packet {
    /// Whether `list` takes packets: one whose calls are written down.
    pub fn taken_by(list: usize) -> bool {
        is_front(list as This)
    }

    fn call(&mut self, op: u64, args: &[u64]) {
        self.words.push(op | (args.len() as u64) << 16);
        self.words.extend_from_slice(args);
    }

    pub fn pipeline(&mut self, pipeline: usize) {
        self.pipeline = pipeline;
        self.call(Plain::SET_PIPELINE as u64, &[pipeline as u64]);
    }

    /// The table at `handle`. Right after its fill, if it was filled for this
    /// dispatch: the thread's note of it is taken here.
    pub fn table(&mut self, slot: u32, handle: u64) {
        self.call(TABLE, &table_words(true, slot, handle));
    }

    /// The root view at `address`, with the size the engine's setter left on
    /// this thread.
    pub fn view(&mut self, unordered: bool, slot: u32, address: u64) {
        self.call(ROOT_VIEW, &view_words(true, unordered, slot, address));
    }

    /// The root constants of `slot`, from the first on.
    pub fn constants(&mut self, slot: u32, values: &[u32]) {
        let words = values.len().div_ceil(2);
        self.words.push(COMPUTE_CONSTANTS | (2 + words as u64) << 16);
        self.words.extend([u64::from(slot), values.len() as u64]);
        self.words.extend(values.chunks(2).map(|v| u64::from(v[0]) | u64::from(v.get(1).copied().unwrap_or(0)) << 32));
    }

    /// Puts it on `list`, one that [`Packet::taken_by`] says yes to.
    pub fn record(self, list: usize, run: Run) {
        let f = front(list as This);
        f.retain(self.pipeline as This);
        let head = match run {
            Run::Groups([x, y, z]) => [GROUPS, u64::from(x), u64::from(y), u64::from(z)],
            Run::Record { resource, offset } => {
                f.retain(resource as This);
                // (No buffer: of no bytes, so the run is refused and counted.)
                let (base, width) = crate::resource::buffer_bytes(resource as This).map_or((0, 0), |(p, w)| (p as u64, w));
                [RECORD, base, width, offset]
            }
        };
        f.put_with(COMPUTE, &head, &[bytes_of(self.words.as_ptr(), self.words.len())]);
    }
}

/// One of the calls a packet holds, on `state`.
fn set(state: &mut crate::draw::State, op: u64, w: &[u64]) {
    match op {
        plain_op::SET_PIPELINE => {
            let pipeline = word(w, 0) as This;
            crate::pipeline::bound(pipeline);
            state.set_pipeline(pipeline);
        }
        TABLE => state.set_table_noted(true, (w[0] >> 32) as u32, w[1], (w[0] & 2 != 0).then_some(w[2])),
        ROOT_VIEW => state.set_view(true, (w[0] >> 32) as u32, w[1], w[2]),
        COMPUTE_CONSTANTS => state.set_constants(true, w[0] as u32, at_slice::<u32>(w, 2, w[1] as usize), (w[0] >> 32) as u32),
        _ => debug_assert!(false, "no call of a packet: {op}"),
    }
}

/// Records packet `w` on the list of ours.
pub(super) fn play(back: &mut Recorded, w: &[u64], counts: &mut ChunkCounts) {
    let (head, calls) = w.split_at(HEAD.min(w.len()));
    super::super::with_back_state(back, |_, state| {
        for (op, args) in commands(calls) {
            set(state, op, args);
        }
        state.compute_needs().into_iter().for_each(crate::native::needs::played);
    });
    if word(head, 0) == GROUPS {
        counts.dispatches += 1;
        let [x, y, z] = [1, 2, 3].map(|i| word(head, i) as u32);
        super::super::with_back_state(back, |host, state| state.as_packet(|s| s.dispatch(host, x, y, z, false)));
    } else {
        // (Counted as the indirect executions are.)
        counts.draws += 1;
        super::super::dispatch_record_back(back, word(head, 1), word(head, 2), word(head, 3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calls of `words`, a packet's taken out of it, without the runs.
    fn flat(words: &[u64]) -> Vec<(u64, Vec<u64>)> {
        let mut out = Vec::new();
        for (op, w) in commands(words) {
            if op == COMPUTE {
                out.extend(commands(&w[HEAD..]).map(|(op, w)| (op, w.to_vec())));
                out.push((RUN, w[1..HEAD].to_vec()));
            } else {
                out.push((op, w.to_vec()));
            }
        }
        out
    }
    const RUN: u64 = Plain::DISPATCH as u64;

    fn packet(i: u32) -> Packet {
        let mut p = Packet::default();
        if i % 3 == 0 {
            p.words.extend([Plain::SET_PIPELINE as u64 | 1 << 16, 0]);
        }
        p.call(TABLE, &[1 | 2 | 1 << 32, 0x2000 + u64::from(i) * 64, 7]);
        p.call(ROOT_VIEW, &[1 | u64::from(i % 4 + 4) << 32, 0x9000 + u64::from(i), 16]);
        p.constants(2, &[i, i + 1, i + 2][..(i % 3 + 1) as usize]);
        p
    }

    fn open(most: u32) -> Front {
        let mut f = Front::default();
        f.begin(0, std::ptr::null());
        f.most = most;
        f
    }

    fn hold(f: &Front) {
        held(&f.recording.as_ref().unwrap().inner).scheduled = true;
    }

    /// The words of each part, once the list is closed.
    fn parts(f: &mut Front) -> Vec<Vec<u64>> {
        f.close();
        f.parts().map(|r| held(&r.inner).chunks.iter().flat_map(|c| c.to_vec()).collect()).collect()
    }

    /// The same dispatches as packets and as single calls, in lists cut after
    /// `most`: what each part is told must be the same.
    fn both(most: u32) -> [Vec<Vec<(u64, Vec<u64>)>>; 2] {
        [true, false].map(|packets| {
            let mut f = open(most);
            hold(&f);
            for i in 0..23 {
                let p = packet(i);
                let groups = [u64::from(i) + 1, 2, 3];
                if packets {
                    f.put_with(COMPUTE, &[GROUPS, groups[0], groups[1], groups[2]], &[bytes_of(p.words.as_ptr(), p.words.len())]);
                } else {
                    for (op, w) in commands(&p.words) {
                        f.put_with(op, w, &[]);
                    }
                    f.put([RUN, groups[0], groups[1], groups[2]]);
                }
                hold(&f);
                if i % 5 == 4 {
                    f.put([BARRIER_GROUPS, 0, 0]);
                    hold(&f);
                }
            }
            parts(&mut f).iter().map(|p| flat(p)).collect()
        })
    }

    #[test]
    fn a_packet_is_the_calls_it_replaces() {
        let [packets, calls] = both(0);
        assert_eq!((packets.len(), calls.len()), (1, 1));
        assert_eq!(packets, calls);
    }

    #[test]
    fn a_list_of_packets_is_cut_with_the_same_state() {
        let [packets, calls] = both(4);
        assert!(packets.len() > 2, "it was cut");
        assert_eq!(packets, calls);
    }

    #[test]
    fn a_packet_sets_what_the_calls_set() {
        let mut p = Packet::default();
        p.call(ROOT_VIEW, &[1 | 5 << 32, 0x9000, 48]);
        p.constants(3, &[1, 2, 3, 4, 5]);
        let mut state = crate::draw::State::default();
        for (op, w) in commands(&p.words) {
            set(&mut state, op, w);
        }
        let mut other = crate::draw::State::default();
        other.set_view(true, 5, 0x9000, 48);
        other.set_constants(true, 3, &[1, 2, 3, 4, 5], 0);
        assert_eq!(state.compute_roots_text(), other.compute_roots_text());
        assert!(state.compute_roots_text().contains('5'));
    }
}
