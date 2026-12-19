//! A dispatch or a draw of the engine's as one thing: what changed since the
//! one before (pipeline, tables, root views, constants, and a draw's buffers and
//! fixed state) and what it runs, its groups or vertices or the place of the
//! record that holds them.
//!
//! The front end's version of the engine's functions makes it from the engine's
//! context (`apps/larp` `compute.rs`, `LARP_NATIVE_COMPUTE=packet`, and
//! `draws.rs`, `LARP_NATIVE_GRAPHICS=packet`) and gives it to the list whole. None of the console's list methods, its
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
const INDEXED: u64 = 2;
const VERTICES: u64 = 3;
const MESH: u64 = 4;
/// D3D12's number for a dispatch's record, and one no record has.
pub(in crate::list) const DISPATCH: u32 = 2;
const NO_KIND: u32 = u32::MAX;

/// What a packet runs.
#[derive(Clone, Copy, Debug)]
pub enum Run {
    Groups([u32; 3]),
    /// The three counts at `offset` of a buffer resource of the title's.
    Record { resource: usize, offset: u64 },
}

/// What a draw's packet runs.
#[derive(Clone, Copy, Debug)]
pub enum Draw {
    Indexed { indices: u32, instances: u32, first: u32, base: i32 },
    Vertices { count: u32, instances: u32, first: u32 },
    Mesh(u32),
    /// One command of a signature of the title's, its record at `offset` of a
    /// buffer resource.
    Record { signature: usize, resource: usize, offset: u64 },
}

/// What a draw's packet sets by the bytes D3D12 has for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fixed {
    Viewports,
    Scissors,
    Blend,
    Indices,
    /// From the first slot on.
    Vertices,
}

/// The state a dispatch or a draw sets. Made on the engine's thread, right
/// where the engine would call the list.
#[derive(Default)]
pub struct Packet {
    words: smallvec::SmallVec<[u64; 64]>,
    pipeline: usize,
    /// It is a draw's.
    draws: bool,
}

impl Packet {
    /// For a draw.
    pub fn draw() -> Self {
        Packet { draws: true, ..Default::default() }
    }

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
        self.call(TABLE, &table_words(!self.draws, slot, handle));
    }

    /// The root view at `address`, with the size the engine's setter left on
    /// this thread.
    pub fn view(&mut self, unordered: bool, slot: u32, address: u64) {
        self.call(ROOT_VIEW, &view_words(!self.draws, unordered, slot, address));
    }

    /// The root constants of `slot`, from the first on.
    pub fn constants(&mut self, slot: u32, values: &[u32]) {
        let words = values.len().div_ceil(2);
        self.words.push(if self.draws { GRAPHICS_CONSTANTS } else { COMPUTE_CONSTANTS } | (2 + words as u64) << 16);
        self.words.extend([u64::from(slot), values.len() as u64]);
        self.words.extend(values.chunks(2).map(|v| u64::from(v[0]) | u64::from(v.get(1).copied().unwrap_or(0)) << 32));
    }

    pub fn topology(&mut self, topology: u32) {
        self.call(Plain::TOPOLOGY as u64, &[u64::from(topology)]);
    }

    pub fn stencil(&mut self, reference: u32) {
        self.call(Plain::STENCIL_REF as u64, &[u64::from(reference)]);
    }

    pub fn quad_mask(&mut self, mask: u64) {
        self.call(Plain::QUAD_MASK as u64, &[mask]);
    }

    pub fn depth_bounds(&mut self, [from, to]: [f32; 2]) {
        self.call(Plain::DEPTH_BOUNDS as u64, &[from.word(), to.word()]);
    }

    /// `items` as D3D12 has them; none where the title gives null.
    pub fn fixed<T: Copy>(&mut self, what: Fixed, items: &[T]) {
        let n = items.len() as u64;
        let (op, head): (u64, &[u64]) = match what {
            Fixed::Viewports => (VIEWPORTS, &[n]),
            Fixed::Scissors => (SCISSORS, &[n]),
            Fixed::Blend => (BLEND_FACTOR, &[n]),
            Fixed::Indices => (INDEX_BUFFER, &[n]),
            Fixed::Vertices => (VERTEX_BUFFERS, &[n << 32, 1]),
        };
        let bytes = bytes_of(items.as_ptr(), items.len());
        let words = bytes.len().div_ceil(8);
        self.words.push(op | ((head.len() + words) as u64) << 16);
        self.words.extend_from_slice(head);
        let from = self.words.len();
        self.words.resize(from + words, 0);
        // SAFETY: the words just made hold the bytes; plain data of D3D12's.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.words.as_mut_ptr().add(from).cast(), bytes.len()) };
    }

    /// What it sets, as the calls of the list that would: to compare with the
    /// engine's.
    pub fn calls(&self) -> Vec<crate::listcalls::Call> {
        use crate::listcalls::Call;
        commands(&self.words)
            .map(|(op, w)| match op {
                TABLE => Call::Table((w[0] >> 32) as u32, w[1]),
                ROOT_VIEW => Call::View((w[0] >> 32) as u32, w[1]),
                COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS => Call::Constants(w[0] as u32, at_slice::<u32>(w, 2, w[1] as usize).to_vec()),
                VIEWPORTS | SCISSORS | BLEND_FACTOR | INDEX_BUFFER => Call::Other(name_of(op), w[1..].to_vec()),
                VERTEX_BUFFERS => Call::Other(name_of(op), w[2..].to_vec()),
                _ => Call::Other(name_of(op), w.to_vec()),
            })
            .collect()
    }

    /// Puts a draw's on `list`, one that [`Packet::taken_by`] says yes to.
    pub fn record_draw(self, list: usize, run: Draw) {
        let f = front(list as This);
        if let Some(back) = f.direct(true) {
            ChunkCounts::default().draws += 1;
            // SAFETY: the list of ours of this thread's straight one.
            return play_draw(unsafe { super::super::recording(back) }, &head_of(run), &self.words);
        }
        f.retain(self.pipeline as This);
        if let Draw::Record { resource, .. } = run {
            f.retain(resource as This);
        }
        self.put(f, GRAPHICS, &head_of(run));
    }

    /// What is set and nothing to run: as the single calls.
    pub fn record_state(self, list: usize) {
        let f = front(list as This);
        f.retain(self.pipeline as This);
        self.put_calls(f);
    }

    fn put_calls(&self, f: &mut Front) {
        for (op, args) in commands(&self.words) {
            f.put_with(op, args, &[]);
        }
    }

    fn put(&self, f: &mut Front, op: u64, head: &[u64; HEAD]) {
        f.put_with(op, head, &[bytes_of(self.words.as_ptr(), self.words.len())]);
    }

    /// Puts it on `list`, one that [`Packet::taken_by`] says yes to.
    pub fn record(self, list: usize, run: Run) {
        let f = front(list as This);
        let head = match run {
            Run::Groups([x, y, z]) => [GROUPS, u64::from(x), u64::from(y), u64::from(z)],
            Run::Record { resource, offset } => {
                // (No buffer: of no bytes, so the run is refused and counted.)
                let (base, width) = crate::resource::buffer_bytes(resource as This).map_or((0, 0), |(p, w)| (p as u64, w));
                [RECORD, base, width, offset]
            }
        };
        if let Some(back) = f.direct(true) {
            // SAFETY: the list of ours of this thread's straight one.
            return play(unsafe { super::super::recording(back) }, &head, &self.words, &mut ChunkCounts::default());
        }
        f.retain(self.pipeline as This);
        if let Run::Record { resource, .. } = run {
            f.retain(resource as This);
        }
        self.put(f, COMPUTE, &head);
    }
}

/// The first words of a draw's packet: what it runs.
fn head_of(run: Draw) -> [u64; HEAD] {
    let pair = |low: u32, high: u32| u64::from(low) | u64::from(high) << 32;
    match run {
        Draw::Indexed { indices, instances, first, base } => {
            [INDEXED, pair(indices, instances), u64::from(first), base.word()]
        }
        Draw::Vertices { count, instances, first } => [VERTICES, pair(count, instances), u64::from(first), 0],
        Draw::Mesh(groups) => [MESH, u64::from(groups), 0, 0],
        Draw::Record { signature, resource, offset } => {
            // (A signature of more than one argument, or a resource that is no buffer: refused
            // and counted when it is played, as a call by it is.)
            let (kind, stride) = match crate::signature::layout(signature as This) {
                Some((stride, [[kind, ..]])) => (*kind, stride),
                _ => (NO_KIND, 0),
            };
            let (base, width) = crate::resource::buffer_bytes(resource as This).map_or((0, 0), |(p, w)| (p as u64, w));
            [record_kind(kind, stride), base, width, offset]
        }
    }
}

/// The first word of a run by a record of `kind`, `stride` bytes long.
fn record_kind(kind: u32, stride: u32) -> u64 {
    RECORD | u64::from(kind as u16) << 16 | u64::from(stride) << 32
}

fn kind_of(word: u64) -> (u32, u32) {
    ((word >> 16) as u32 & 0xFFFF, (word >> 32) as u32)
}

/// One of the calls a packet holds, on `state`.
fn set(state: &mut crate::draw::State, op: u64, w: &[u64]) {
    match op {
        plain_op::SET_PIPELINE => {
            let pipeline = word(w, 0) as This;
            crate::pipeline::bound(pipeline);
            state.set_pipeline(pipeline);
        }
        TABLE => state.set_table_noted(w[0] & 1 != 0, (w[0] >> 32) as u32, w[1], (w[0] & 2 != 0).then_some(w[2])),
        ROOT_VIEW => state.set_view(w[0] & 1 != 0, (w[0] >> 32) as u32, w[1], w[2]),
        COMPUTE_CONSTANTS | GRAPHICS_CONSTANTS => {
            let values = at_slice::<u32>(w, 2, w[1] as usize);
            state.set_constants(op == COMPUTE_CONSTANTS, w[0] as u32, values, (w[0] >> 32) as u32);
        }
        _ => debug_assert!(false, "no call of a packet: {op}"),
    }
}

/// [`set`], with what only draws have: some of it goes to the list at once.
/// The single calls are made by it too.
#[inline]
pub(super) fn set_drawn(host: &crate::host::HostList, state: &mut crate::draw::State, op: u64, w: &[u64]) {
    let n = word(w, 0) as usize;
    match op {
        VERTEX_BUFFERS => {
            let (start, count) = (w[0] as u32, (w[0] >> 32) as u32);
            if w[1] == 0 {
                state.clear_vertex_buffers(start, count);
            } else {
                state.set_vertex_buffers(start, at_slice::<VertexView>(w, 2, count as usize));
            }
        }
        INDEX_BUFFER => state.set_index_buffer(at_slice::<IndexView>(w, 1, n).first()),
        plain_op::TOPOLOGY => state.set_topology(host, word(w, 0) as u32),
        VIEWPORTS => state.set_viewports(host, at_slice::<D3D12_VIEWPORT>(w, 1, n)),
        SCISSORS => state.set_scissors(host, at_slice::<RECT>(w, 1, n)),
        plain_op::STENCIL_REF => state.set_stencil_ref(host, word(w, 0) as u32),
        BLEND_FACTOR => state.set_blend_factor(host, at_slice::<[f32; 4]>(w, 1, n).first()),
        plain_op::DEPTH_BOUNDS => state.set_depth_bounds(host, f32::unword(word(w, 0)), f32::unword(word(w, 1))),
        plain_op::QUAD_MASK => state.set_quad_mask(word(w, 0)),
        _ => set(state, op, w),
    }
}

/// Records a draw's packet on the list of ours: what it runs, and its calls.
pub(super) fn play_draw(back: &mut Recorded, head: &[u64], calls: &[u64]) {
    let kind = word(head, 0);
    let [a, b, c] = [1, 2, 3].map(|i| word(head, i));
    let (low, high) = (a as u32, (a >> 32) as u32);
    super::super::with_back_state(back, |host, state| {
        for (op, args) in commands(calls) {
            set_drawn(host, state, op, args);
        }
        match kind & 0xFFFF {
            INDEXED => state.draw_indexed(host, low, high, b as u32, i32::unword(c), 0),
            VERTICES => state.draw(host, low, high, b as u32, 0),
            MESH => state.dispatch_mesh(host, low),
            _ => {}
        }
    });
    if kind & 0xFFFF == RECORD {
        super::super::record_back(back, kind_of(kind), a, b, c);
    }
}

/// Records a dispatch's packet on the list of ours, as [`play_draw`].
pub(super) fn play(back: &mut Recorded, head: &[u64], calls: &[u64], counts: &mut ChunkCounts) {
    super::super::with_back_state(back, |_, state| {
        for (op, args) in commands(calls) {
            set(state, op, args);
        }
        if crate::native::needs::looks() {
            state.compute_needs().into_iter().for_each(crate::native::needs::played);
        }
    });
    if word(head, 0) == GROUPS {
        counts.dispatches += 1;
        let [x, y, z] = [1, 2, 3].map(|i| word(head, i) as u32);
        super::super::with_back_state(back, |host, state| state.as_packet(|s| s.dispatch(host, x, y, z, false)));
    } else {
        // (Counted as the indirect executions are.)
        counts.draws += 1;
        let spec = (DISPATCH, crate::indirect::PART_BYTES as u32);
        super::super::record_back(back, spec, word(head, 1), word(head, 2), word(head, 3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The calls of `words`, a packet's taken out of it, without the runs.
    fn flat(words: &[u64]) -> Vec<(u64, Vec<u64>)> {
        let mut out = Vec::new();
        for (op, w) in commands(words) {
            if matches!(op, COMPUTE | GRAPHICS) {
                out.extend(commands(&w[HEAD..]).map(|(op, w)| (op, w.to_vec())));
                out.push(if op == COMPUTE { (RUN, w[1..HEAD].to_vec()) } else { run_of(&w[..HEAD]) });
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

    /// The call a draw's packet makes, as the list's method writes it down.
    fn run_of(head: &[u64]) -> (u64, Vec<u64>) {
        let (low, high) = (head[1] & 0xFFFF_FFFF, head[1] >> 32);
        match head[0] & 0xFFFF {
            INDEXED => (plain_op::DRAW_INDEXED, vec![low, high, head[2], head[3], 0]),
            VERTICES => (plain_op::DRAW, vec![low, high, head[2], 0]),
            MESH => (plain_op::DISPATCH_MESH, vec![head[1], 1, 1]),
            _ => (head[0], head[1..].to_vec()),
        }
    }

    const VIEWPORT: [f32; 6] = [0.0, 0.0, 1280.0, 720.0, 0.0, 1.0];

    /// What draw `i` of a list sets: now and then each thing there is.
    fn draw(i: u32) -> Packet {
        let mut p = Packet::draw();
        if i % 4 == 0 {
            p.topology(4 + i % 2);
        }
        if i % 3 == 0 {
            p.words.extend([Plain::SET_PIPELINE as u64 | 1 << 16, 0]);
            p.quad_mask(u64::from(i) << 8);
        }
        p.fixed(Fixed::Indices, &[[0x8000 + u64::from(i), 96 | 0x39 << 32]]);
        p.fixed(Fixed::Vertices, &vec![[0x7000u64, 64 | 16 << 32]; (i % 3 + 1) as usize]);
        if i % 5 == 0 {
            p.stencil(i);
            p.fixed(Fixed::Blend, &[[0.5f32, 1.0, i as f32, 0.0]]);
            p.depth_bounds([0.0, 1.0 / (i + 1) as f32]);
            p.fixed(Fixed::Scissors, &[[0i32, 0, 1280, 720 - i as i32]]);
            p.fixed(Fixed::Viewports, &[VIEWPORT]);
        }
        p.call(TABLE, &[2 | 1 << 32, 0x2000 + u64::from(i) * 64, 7]);
        p.call(ROOT_VIEW, &[u64::from(i % 4 + 4) << 32, 0x9000 + u64::from(i), 16]);
        p.constants(2, &[i, i + 1, i + 2][..(i % 3 + 1) as usize]);
        p
    }

    /// The same written down as the list's own methods do.
    fn calls(f: &mut Front, i: u32) {
        if i % 4 == 0 {
            f.put([plain_op::TOPOLOGY, u64::from(4 + i % 2)]);
        }
        if i % 3 == 0 {
            f.put([plain_op::SET_PIPELINE, 0]);
            f.put([plain_op::QUAD_MASK, u64::from(i) << 8]);
        }
        let view = [0x8000 + u64::from(i), 96 | 0x39 << 32];
        f.put_with(INDEX_BUFFER, &[1], &[bytes_of(&view, 1)]);
        let views = vec![[0x7000u64, 64 | 16 << 32]; (i % 3 + 1) as usize];
        f.put_with(VERTEX_BUFFERS, &[(views.len() as u64) << 32, 1], &[bytes_of(views.as_ptr(), views.len())]);
        if i % 5 == 0 {
            f.put([plain_op::STENCIL_REF, u64::from(i)]);
            f.put_with(BLEND_FACTOR, &[1], &[bytes_of(&[0.5f32, 1.0, i as f32, 0.0], 1)]);
            f.put([plain_op::DEPTH_BOUNDS, 0.0f32.word(), (1.0 / (i + 1) as f32).word()]);
            f.put_with(SCISSORS, &[1], &[bytes_of(&[0i32, 0, 1280, 720 - i as i32], 1)]);
            f.put_with(VIEWPORTS, &[1], &[bytes_of(&VIEWPORT, 1)]);
        }
        f.put([TABLE, 2 | 1 << 32, 0x2000 + u64::from(i) * 64, 7]);
        f.put([ROOT_VIEW, u64::from(i % 4 + 4) << 32, 0x9000 + u64::from(i), 16]);
        let values = [i, i + 1, i + 2];
        let count = (i % 3 + 1) as usize;
        f.put_with(GRAPHICS_CONSTANTS, &[2, count as u64], &[bytes_of(values.as_ptr(), count)]);
    }

    /// The same draws as packets and as single calls, in lists cut after
    /// `most`.
    fn drawn(most: u32) -> [Vec<Vec<(u64, Vec<u64>)>>; 2] {
        [true, false].map(|packets| {
            let mut f = open(most);
            hold(&f);
            for i in 0..31u32 {
                let (n, first, base) = (i * 3, i, -5i32);
                let (run, op, words) = match i % 3 {
                    0 => (
                        Draw::Indexed { indices: n, instances: 2, first, base },
                        plain_op::DRAW_INDEXED,
                        vec![n.word(), 2, first.word(), base.word(), 0],
                    ),
                    1 => (Draw::Vertices { count: n, instances: 1, first }, plain_op::DRAW, vec![n.word(), 1, first.word(), 0]),
                    _ => (Draw::Mesh(n), plain_op::DISPATCH_MESH, vec![n.word(), 1, 1]),
                };
                if packets {
                    draw(i).put(&mut f, GRAPHICS, &head_of(run));
                } else {
                    calls(&mut f, i);
                    f.put_with(op, &words, &[]);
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
    fn a_draws_packet_is_the_calls_it_replaces() {
        let [packets, calls] = drawn(0);
        assert_eq!((packets.len(), calls.len()), (1, 1));
        assert_eq!(packets, calls);
    }

    #[test]
    fn a_list_of_draws_is_cut_with_the_same_state() {
        let [packets, calls] = drawn(4);
        assert!(packets.len() > 2, "it was cut");
        assert_eq!(packets, calls);
    }

    /// Without a pipeline nothing is drawn, but what the engine counts as
    /// stated has to be on the list.
    #[test]
    fn a_draw_that_does_not_run_leaves_its_state() {
        let [packet, single] = [true, false].map(|packet| {
            let mut f = open(0);
            hold(&f);
            if packet { draw(15).put_calls(&mut f) } else { calls(&mut f, 15) }
            parts(&mut f)
        });
        assert_eq!(packet, single);
    }

    #[test]
    fn a_draws_packet_leaves_the_dispatches_arguments_alone() {
        let mut p = Packet::draw();
        p.call(ROOT_VIEW, &[5 << 32, 0x9000, 48]);
        p.constants(3, &[1, 2, 3]);
        let mut state = crate::draw::State::default();
        for (op, w) in commands(&p.words) {
            set(&mut state, op, w);
        }
        assert_eq!(state.compute_roots_text(), crate::draw::State::default().compute_roots_text());
    }

    #[test]
    fn a_records_kind_and_size_are_kept() {
        for spec in [(0, 16), (1, 20), (10, 12), (1, u32::MAX)] {
            let word = record_kind(spec.0, spec.1);
            assert_eq!((word & 0xFFFF, kind_of(word)), (RECORD, spec));
        }
        let none = head_of(Draw::Record { signature: 0, resource: 0, offset: 8 });
        assert_eq!((kind_of(none[0]).0, none[1..].to_vec()), (0xFFFF, vec![0, 0, 8]), "refused when it is played");
    }
}
