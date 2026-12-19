//! What the engine's own functions tell the device, said by ours instead
//! (the app's `seam`): the same call as a value, which goes to the layer with
//! no console interface in between, or is compared with the engine's.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Told {
    /// A view of memory at an address: the console's descriptions of the
    /// resource there and of the view, and the slot it is written at.
    Placed { unordered: bool, resource: [u32; 14], view: [u32; 16], slot: u64 },
    /// One slot copied over another; of samplers (1) or of views (0).
    Copied { to: u64, from: u64, kind: u32 },
}

impl Told {
    /// Does it.
    pub fn run(self) {
        let device = std::ptr::null_mut();
        match self {
            Told::Placed { unordered: false, resource, view, slot } => crate::descriptor::create_placed_srv(device, &resource, &view, slot),
            Told::Placed { unordered: true, resource, view, slot } => crate::descriptor::create_placed_uav(device, &resource, &view, slot),
            Told::Copied { to, from, kind } => crate::descriptor::copy_simple(device, 1, to, from, kind),
        }
    }

    /// Without what nobody reads: the padding, which the engine leaves as it
    /// finds it.
    fn plain(mut self) -> Self {
        if let Told::Placed { unordered, resource, view, .. } = &mut self {
            (resource[1], resource[13], view[9]) = (0, 0, 0);
            view[if *unordered { 15 } else { 3 }] = 0;
        }
        self
    }

    pub fn same(a: &[Self], b: &[Self]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b || a.clone().plain() == b.clone().plain())
    }
}

/// Views put over the slots of one table, `[to, from]` each, in order.
pub fn copy_table(pairs: &[[u64; 2]]) {
    crate::descriptor::copy_table(pairs);
}

/// Whether a thread ever listens, so that the device asks no more than this.
static LISTENED: AtomicBool = AtomicBool::new(false);
thread_local! {
    static HEARD: RefCell<Option<Vec<Told>>> = const { RefCell::new(None) };
}

/// What this thread tells the device while `run` runs.
pub fn listen(run: impl FnOnce()) -> Vec<Told> {
    LISTENED.store(true, Relaxed);
    HEARD.set(Some(Vec::new()));
    run();
    HEARD.take().unwrap_or_default()
}

/// The device's methods say here what they are told.
#[inline]
pub(crate) fn heard(told: impl FnOnce() -> Told) {
    if LISTENED.load(Relaxed) {
        HEARD.with_borrow_mut(|h| if let Some(h) = h { h.push(told()) });
    }
}

#[test]
fn only_padding_may_differ() {
    let placed = |unordered, at: usize| {
        let (mut resource, mut view) = ([1; 14], [2; 16]);
        if at < 14 { resource[at] = 9 } else { view[at - 14] = 9 }
        [Told::Placed { unordered, resource, view, slot: 3 }]
    };
    for unordered in [false, true] {
        let free: Vec<_> = (0..30).filter(|&at| Told::same(&placed(unordered, at), &[Told::Placed { unordered, resource: [1; 14], view: [2; 16], slot: 3 }])).collect();
        assert_eq!(free, if unordered { [1, 13, 14 + 9, 14 + 15] } else { [1, 13, 14 + 3, 14 + 9] });
    }
    let copied = |kind| Told::Copied { to: 1, from: 2, kind };
    assert!(Told::same(&[copied(0)], &[copied(0)]) && !Told::same(&[copied(0)], &[copied(1)]) && !Told::same(&[], &[copied(0)]));
}

#[test]
fn a_thread_hears_its_own_calls_only_while_it_listens() {
    let one = || Told::Copied { to: 1, from: 2, kind: 0 };
    let heard_here = listen(|| {
        heard(one);
        std::thread::spawn(move || heard(one)).join().unwrap();
    });
    heard(one);
    assert_eq!(heard_here, [one()]);
    assert_eq!(listen(|| {}), []);
}
