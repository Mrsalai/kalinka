//! Lists the engine's thread records straight into the host's
//! (`LARP_NATIVE_LIST=1`, or `words`): each call makes its host commands where it is made,
//! on a list of ours, with nothing written down to be translated after.
//!
//! One thread records a list, so its order is the calls'. A call goes to the
//! list of ours by [`Front::direct`]. What has to wait, or to stay, is still
//! written as words and run in its place ([`Front::run`]):
//! - what is only state before the first work of a list: many lists end with
//!   no more, and those take no list of ours and are not submitted;
//! - every call while the thread rewrites a global table, as a draw would wait
//!   for the rewrite it is inside of;
//! - the records of targets, which the list's state names until it closes.
//!
//! A list whose words cannot be run where it closes (inside a rewrite) goes on
//! as one written down: [`Front::to_stream`].

use super::*;

/// What a front keeps of a list recorded straight.
#[derive(Default)]
pub(super) struct Straight {
    /// The list of ours (0: none yet).
    back: usize,
    /// Full buffers of words, and how many of them have run.
    kept: Vec<Vec<u64>>,
    ran: usize,
    /// Words run of the first buffer that has not, of [`Front::words`] last.
    from: usize,
}

#[cfg(test)]
thread_local! {
    /// Straight lists in a test, whatever the run asked for.
    pub(super) static HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether new lists are recorded straight.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if HERE.get() {
        return true;
    }
    matches!(way(), Way::Straight | Way::Words)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Off,
    Straight,
    /// As that, with each call written as words first and run from them at
    /// once: the translator's own work, done where the call is made. A fault
    /// there as well is of the time, not of the calls made directly.
    Words,
    /// Lists are written down and translated; what is worked out at a call of
    /// barriers is held against what comes of it there.
    Check,
}

fn way() -> Way {
    static WAY: OnceLock<Way> = OnceLock::new();
    *WAY.get_or_init(|| match std::env::var("LARP_NATIVE_LIST").as_deref().map(str::trim) {
        Ok("1") => {
            tracing::info!("native lists: the engine's threads record the host's lists straight");
            Way::Straight
        }
        Ok("words") => {
            tracing::info!("native lists: the engine's threads record the host's lists straight, each call from its words");
            Way::Words
        }
        Ok("check") => {
            tracing::info!("native lists: barriers are worked out at the call too, and compared");
            Way::Check
        }
        _ => Way::Off,
    })
}

/// With the check on, what the host is to be told for `groups` at this
/// moment, as a number that is not 0; else 0.
#[inline]
pub(super) fn barriers_now(kind: u32, count: u32, groups: *const u8) -> u64 {
    if way() == Way::Check { crate::barriers::told(compute_for(kind), count, groups) >> 2 | 1 } else { 0 }
}

/// The same where the list is translated, against what it was at the call.
pub(super) fn barriers_then(kind: u32, count: u32, groups: *const u8, at_call: u64) {
    static SEEN: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    if at_call == 0 {
        return;
    }
    let n = SEEN[0].fetch_add(1, Relaxed) + 1;
    if barriers_now(kind, count, groups) != at_call && SEEN[1].fetch_add(1, Relaxed) < 12 {
        tracing::warn!("native lists: a call of {count} groups of barriers means something else where it is translated");
    }
    if n.is_power_of_two() || n.is_multiple_of(200_000) {
        tracing::info!("native lists: barriers compared {n}, differ {}", SEEN[1].load(Relaxed));
    }
}

/// Lists recorded straight, those that went on written down, calls made at
/// once and those run from words.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// The title begins a frame: a line for the log every thirty seconds.
pub(crate) fn frame() {
    static LAST: Mutex<Option<(std::time::Instant, u64)>> = Mutex::new(None);
    if !matches!(way(), Way::Straight | Way::Words) {
        return;
    }
    let mut last = held(&LAST);
    let (at, frames) = last.get_or_insert_with(|| (std::time::Instant::now(), 0));
    *frames += 1;
    if at.elapsed().as_secs() < 30 {
        return;
    }
    let frames = std::mem::take(frames);
    *at = std::time::Instant::now();
    let [lists, left, direct, words] = COUNTS.each_ref().map(|n| n.swap(0, Relaxed) as f64 / frames as f64);
    tracing::info!("native lists, a frame: {lists:.1} recorded straight, {left:.2} of them went on written down; runs of words {words:.1}, calls at once {direct:.1}");
}

impl Straight {
    /// The words of `front` that have not run: those of full buffers, then of
    /// the one at hand.
    fn waiting<'a>(&'a self, words: &'a [u64]) -> impl Iterator<Item = &'a [u64]> {
        let buffers = self.kept[self.ran..].iter().map(Vec::as_slice).chain([words]);
        let mut from = self.from;
        buffers.map(move |b| &b[std::mem::take(&mut from).min(b.len())..])
    }

    /// The upload blocks named by words that have not run, which nobody took.
    pub(super) fn give_up(&self, words: &[u64]) {
        self.waiting(words).for_each(drop_uploads);
    }
}

/// Frees the upload blocks `words` name.
pub(super) fn drop_uploads(words: &[u64]) {
    for (op, args) in commands(words) {
        if op == UPLOAD {
            // SAFETY: allocate_upload records each owned box exactly once.
            unsafe { drop(Box::from_raw(args[0] as *mut Upload)) };
        }
    }
}

impl Front {
    /// Room for `n` more words without moving those there are, which a list of
    /// ours may name.
    #[inline]
    pub(super) fn room(&mut self, n: usize) {
        if let Some(s) = &mut self.straight
            && self.words.len() + n > self.words.capacity()
        {
            let mut next = take_word_buf();
            next.reserve(n);
            let full = std::mem::replace(&mut self.words, next);
            if s.ran == s.kept.len() && s.from == full.len() {
                // All of it has run.
                (s.ran, s.from) = (s.ran + 1, 0);
            }
            s.kept.push(full);
        }
    }

    /// After a call was written: runs it, once the list has work.
    #[inline]
    pub(super) fn written(&mut self) {
        if self.straight.is_none() {
            if self.words.len() >= chunk() {
                self.hand_over();
            }
        } else if self.has_work && !REWRITING.get() {
            self.run();
        }
    }

    /// Runs the words that have not. Not while this thread rewrites a table.
    pub(super) fn run(&mut self) {
        let (Some(s), Some(recording)) = (&mut self.straight, &self.recording) else { return };
        if s.back == 0 {
            s.back = recording.begin_straight() as usize;
            COUNTS[0].fetch_add(1, Relaxed);
        }
        if s.ran == s.kept.len() && s.from == self.words.len() {
            return;
        }
        COUNTS[3].fetch_add(1, Relaxed);
        for words in s.waiting(&self.words) {
            translate(s.back as This, words, recording);
        }
        (s.ran, s.from) = (s.kept.len(), self.words.len());
    }

    /// The list of ours to make a call on now, with all before it made; none
    /// where the call is to be written. `work`: it is more than state.
    #[inline]
    pub(super) fn direct(&mut self, work: bool) -> Option<This> {
        let s = self.straight.as_ref()?;
        if self.closed || REWRITING.get() || (!work && s.back == 0) || way() == Way::Words {
            return None;
        }
        self.has_work |= work;
        self.mark_phase();
        self.run();
        COUNTS[2].fetch_add(1, Relaxed);
        self.straight.as_ref().map(|s| s.back as This)
    }

    /// Closes a straight list that has work: whether it could be.
    pub(super) fn close_straight(&mut self) -> bool {
        if self.straight.is_none() || REWRITING.get() {
            return false;
        }
        self.run();
        let (Some(mut s), Some(recording)) = (self.straight.take(), &self.recording) else { return false };
        translate(s.back as This, &[CLOSE], recording);
        recording.end_straight();
        // (The list named places in them until now.)
        s.kept.push(std::mem::take(&mut self.words));
        give_back(s.kept);
        self.clear_refs();
        true
    }

    /// Goes on as a list written down: the words that ran are kept with the
    /// recording, the others are left to be handed over.
    pub(super) fn to_stream(&mut self) {
        let (Some(mut s), Some(recording)) = (self.straight.take(), &self.recording) else { return };
        COUNTS[1].fetch_add(1, Relaxed);
        let mut next = take_word_buf();
        for words in s.waiting(&self.words) {
            next.extend_from_slice(words);
        }
        s.kept.push(std::mem::replace(&mut self.words, next));
        let mut inner = held(&recording.inner);
        debug_assert!(inner.chunks.is_empty() && !inner.scheduled);
        inner.finished = s.kept.len();
        inner.chunks = s.kept;
    }
}

impl Recording {
    /// The list of ours of one recorded straight: nobody else runs it.
    fn begin_straight(&self) -> This {
        crate::timeline::event("begin", std::ptr::from_ref(self) as u64, 0);
        let back = back_list(self.kind);
        self.back_ptr.store(back as usize, Release);
        held(&self.inner).back = back as usize;
        back
    }

    fn end_straight(&self) {
        let mut inner = held(&self.inner);
        inner.closed = true;
        self.done.store(true, Release);
        let wake = inner.needs_wake(true, &self.waiters);
        drop(inner);
        crate::timeline::event("done", std::ptr::from_ref(self) as u64, 0);
        if wake {
            self.moved.notify_all();
        }
    }
}

#[cfg(test)]
mod tap;

#[cfg(test)]
mod tests {
    use super::*;

    /// The same calls on a list written down and on one recorded straight give
    /// D3D12 the same commands in the same order.
    #[test]
    #[ignore = "requires an isolated D3D12 device with enhanced barriers"]
    fn a_straight_list_has_the_commands_of_a_translated_one() {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct3D12::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        tap::say_faults();
        let host = crate::host::host().expect("a host device");
        {
            let list = host.new_list().unwrap();
            tap::tap(list.list7.as_raw() as usize);
            list.close();
        }
        // Textures at an address, as the title places them: drawn to, or of depth.
        let mut backing = vec![0u8; 5 << 16];
        let base = backing.as_mut_ptr().align_offset(1 << 16);
        let made: Vec<This> = (0..4)
            .map(|i| {
                let depth = i == 3;
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: 32,
                    Height: 32,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: if depth { DXGI_FORMAT_D32_FLOAT } else { DXGI_FORMAT_R8G8B8A8_UNORM },
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: if depth { D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL } else { D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS },
                    ..Default::default()
                };
                let mut title = std::ptr::null();
                // SAFETY: inside the memory above.
                let at = unsafe { backing.as_mut_ptr().add(base + (i << 16)) } as u64;
                let iid = &crate::resource::PAGEABLE_IIDS[0];
                assert_eq!(crate::resource::create_at_address(std::ptr::null(), at, (&raw const desc).cast(), if depth { 4 } else { 2 }, std::ptr::null(), iid, &mut title), S_OK);
                title
            })
            .collect();
        let mut places = vec![[0u64; 16]; 4];
        let handles: Vec<u64> = places.iter_mut().map(|p| p.as_mut_ptr() as u64).collect();
        for i in 0..4 {
            if i == 3 {
                crate::descriptor::create_dsv(std::ptr::null(), made[i], std::ptr::null(), handles[i]);
            } else {
                crate::descriptor::create_rtv(std::ptr::null(), made[i], std::ptr::null(), handles[i]);
            }
        }

        // The calls of a case, by a number each.
        let calls = |this: This, seed: u64| {
            let mut state = seed * 2 + 1;
            let mut roll = |n: u64| {
                state = state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
                (state >> 33) % n
            };
            let mut layout = [2u32, 2, 2, 4];
            for _ in 0..60 + roll(300) {
                let t = roll(3) as usize;
                match roll(9) {
                    0..=2 => {
                        // One or two groups: some buffers', and a texture's to another layout.
                        let next = [2u32, 3, 6, 7, 8][roll(5) as usize];
                        let access = |l: u32| [8u32, 0x10, 0x80, 0x800, 0x400][[2, 3, 6, 7, 8].iter().position(|&x| x == l).unwrap()];
                        let mut texture = [0u32; 16];
                        texture[..6].copy_from_slice(&[1, 1, access(layout[t]), access(next), layout[t], next]);
                        texture[6..8].copy_from_slice(&[made[t] as usize as u32, (made[t] as usize >> 32) as u32]);
                        texture[8] = u32::MAX;
                        layout[t] = next;
                        let buffers: Vec<[u32; 10]> = (0..1 + roll(3)).map(|_| [0x80, 0x80, 0x10, [0x10, 0x80][roll(2) as usize], 0, 0, 0, 0, u32::MAX, u32::MAX]).collect();
                        let groups = [
                            Group { kind: 2, count: buffers.len() as u32, records: buffers.as_ptr().cast() },
                            Group { kind: 1, count: 1, records: texture.as_ptr().cast() },
                        ];
                        let from = roll(2) as usize;
                        barrier_groups(this, 2 - from as u32, groups[from..].as_ptr().cast());
                    }
                    3 => {
                        let depth = if roll(2) == 0 { &handles[3] } else { std::ptr::null() };
                        let many = [handles[t], handles[(t + 1) % 3]];
                        targets(this, roll(3) as u32, many.as_ptr(), 0, depth);
                    }
                    4 => {
                        let rect = [0, 0, 8, 1 + roll(8) as i32];
                        let colour = [roll(2) as f32, 0.5, 0.0, 1.0];
                        clear_rtv(this, handles[t], &colour, roll(2) as u32, rect.as_ptr().cast());
                    }
                    5 => clear_dsv(this, handles[3], 1, 0.5, 0, 0, std::ptr::null()),
                    6 => {
                        let view = [0.0, 0.0, 1.0 + roll(32) as f32, 32.0, 0.0, 1.0f32];
                        viewports(this, 1, view.as_ptr().cast());
                        scissors(this, 1, [0, 0, 1 + roll(32) as i32, 32].as_ptr().cast());
                    }
                    7 => {
                        stencil_ref(this, roll(256) as u32);
                        blend_factor(this, &[0.25, roll(2) as f32, 1.0, 1.0]);
                        depth_bounds(this, 0.0, roll(2) as f32);
                    }
                    _ => copy_resource(this, made[(t + 1) % 3], made[t]),
                }
            }
        };
        let mut seen = std::collections::BTreeMap::new();
        for seed in 0..200 {
            let [theirs, ours] = [false, true].map(|straight| {
                let mut list = super::super::closed_for_tests();
                let this: This = (&raw mut *list).cast_const().cast();
                HERE.set(straight);
                assert_eq!(list_reset(this, this, std::ptr::null()), S_OK);
                HERE.set(false);
                calls(this, seed);
                assert_eq!(locked_front(this).straight.is_some(), straight);
                list_close(this);
                let back = submitted(&[this]);
                let hosts = super::super::super::host_lists_of(back[0]);
                assert_eq!(hosts.len(), 1);
                tap::commands_of(hosts[0].list7.as_raw() as usize)
            });
            assert!(theirs == ours, "{seed}: first difference at {:?}", theirs.iter().zip(&ours).position(|(a, b)| a != b));
            theirs.iter().for_each(|c| *seen.entry(c.0).or_insert(0) += 1);
        }
        println!("straight and translated: 200 lists, by D3D12's methods {seen:?}, all the same");
    }

    /// A front of a straight list; what it holds is looked at, not run, as
    /// long as it has no work.
    fn front() -> Front {
        HERE.set(true);
        let mut f = Front::default();
        f.begin(0, std::ptr::null());
        HERE.set(false);
        f
    }
    const STATE: u64 = Plain::DEPTH_BOUNDS as u64;

    #[test]
    fn a_list_of_state_alone_takes_no_list_of_ours() {
        let mut f = front();
        for i in 0..2000 {
            f.put([STATE, i, 0]);
        }
        let s = f.straight.as_ref().unwrap();
        assert!(s.back == 0 && !s.kept.is_empty());
        // Reset, then every call, none lost where a buffer was full.
        let got: Vec<_> = s.waiting(&f.words).flat_map(|w| commands(w).map(|(op, w)| (op, w[0])).collect::<Vec<_>>()).collect();
        assert_eq!(got[0].0, RESET);
        assert!(got[1..].iter().copied().eq((0..2000).map(|i| (STATE, i))));
        let recording = f.recording.clone().unwrap();
        f.close();
        if !(larp_tracy::ON || crate::cardzones::times()) {
            assert!(recording.done() && recording.back().is_null());
        }
    }

    #[test]
    fn words_stay_where_they_are_and_run_once_in_order() {
        let mut f = front();
        f.put([STATE, 1, 0]);
        let at = f.words.as_ptr();
        f.has_work = true;
        f.run();
        let s = f.straight.as_ref().unwrap();
        assert!(s.back != 0 && s.from == f.words.len() && s.waiting(&f.words).all(<[u64]>::is_empty));
        // Inside a rewrite nothing runs, and a full buffer is kept.
        REWRITING.set(true);
        for i in 0..2000 {
            f.put([STATE, i, 0]);
        }
        assert!(f.direct(true).is_none());
        REWRITING.set(false);
        let s = f.straight.as_ref().unwrap();
        assert_eq!(s.kept[0].as_ptr(), at, "not moved");
        let got: Vec<_> = s.waiting(&f.words).flat_map(|w| commands(w).map(|(_, w)| w[0]).collect::<Vec<_>>()).collect();
        assert!(got.into_iter().eq(0..2000), "what ran is not among them");
        assert!(f.direct(false).is_some());
        let s = f.straight.as_ref().unwrap();
        assert_eq!((s.ran, s.from), (s.kept.len(), f.words.len()));
        let recording = f.recording.clone().unwrap();
        f.close();
        assert!(recording.done() && !recording.back().is_null() && held(&recording.inner).closed);
    }

    #[test]
    fn a_list_closed_inside_a_rewrite_goes_on_written_down() {
        let mut f = front();
        f.put([STATE, 1, 0]);
        f.has_work = true;
        f.run();
        let back = f.straight.as_ref().unwrap().back;
        REWRITING.set(true);
        for i in 0..700 {
            f.put([STATE, i, 0]);
        }
        f.to_stream();
        {
            let recording = f.recording.clone().unwrap();
            let inner = held(&recording.inner);
            assert!(inner.finished == inner.chunks.len() && inner.back == back && !inner.has_pending());
            let left: Vec<_> = commands(&f.words).map(|(_, w)| w[0]).collect();
            assert!(left.into_iter().eq(0..700), "what is left to hand over");
        }
        f.close();
        REWRITING.set(false);
        let recording = f.recording.clone().unwrap();
        recording.wait(true);
        assert_eq!(recording.back() as usize, back, "the same list of ours");
    }

    #[test]
    fn an_upload_is_freed_once_whether_it_ran_or_not() {
        let alive = Arc::new(());
        let upload = |f: &mut Front| {
            let block = vec![0u8; 64];
            let place = block.as_ptr() as u64;
            let upload = Box::new(Upload { block, place, size: 64, _lifetime: Some(alive.clone()) });
            f.put([UPLOAD, Box::into_raw(upload) as u64]);
        };
        let mut f = front();
        upload(&mut f); // (Work: it runs, and the list of ours has the block.)
        REWRITING.set(true);
        upload(&mut f);
        REWRITING.set(false);
        assert_eq!(Arc::strong_count(&alive), 2, "one was taken, one waits");
        drop(f);
        assert_eq!(Arc::strong_count(&alive), 1);
    }
}
