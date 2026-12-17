//! Run in a fresh process. The title feed and its shadow live until exit.
use super::{
    CopyBatch, FINISHED, HEAP_SCATTER, HeapScatter, PreludeSends, STARTED, bury, heap_scatter_on,
    host, keep_small, prepend_batch, scatter_alias_barrier, small_scatter,
};
use crate::heapfeed::{self, Event};
use crate::hostmem::Pool;
use crate::queues::GRAPHICS;
use crate::shadow::Shadow;
use std::sync::{Arc, atomic::Ordering};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

const SIZE: usize = 1 << 20;
const LINE: usize = 64 << 10;
const ROWS: usize = 768;

fn write(title: &mut [u8], at: usize, len: usize, salt: u8) {
    let bytes = &mut title[at..at + len];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = ((i ^ (i >> 7) ^ (i >> 13)) as u8).wrapping_add(salt);
    }
    heapfeed::written(bytes.as_ptr() as usize, len, Event::WriteBack);
}

fn check(back: &ID3D12Resource, expected: &[u8], pass: usize, kind: &str) {
    // SAFETY: the graphics fence covers the copy of the complete expected range.
    let mismatch = unsafe {
        let mut p = std::ptr::null_mut();
        back.Map(0, None, Some(&mut p)).unwrap();
        let actual = std::slice::from_raw_parts(p.cast::<u8>(), expected.len());
        let bad = actual.iter().zip(expected).position(|(a, b)| a != b);
        back.Unmap(0, None);
        bad
    };
    assert_eq!(mismatch, None, "pass={pass} {kind} first incorrect byte");
}

#[test]
#[ignore = "isolated D3D12, LARP_SMALL_SCATTER=1, LARP_HEAP_SCATTER=0, LARP_HEAP_DIRECT=0"]
fn mixed_heap_scatter_d3d12() {
    let host = host().expect("D3D12 host");
    let scatter = HEAP_SCATTER
        .get_or_init(|| HeapScatter::init(host))
        .as_ref()
        .expect("heap scatter shader");
    assert!(
        !heap_scatter_on() && small_scatter::ready(),
        "enable only LARP_SMALL_SCATTER"
    );
    assert!(!heapfeed::made(), "run in an isolated test process");
    heapfeed::hooked();
    assert!(heapfeed::on());

    // The global feed retains the title address after this test returns.
    let title = Box::leak(vec![0xadu8; SIZE].into_boxed_slice());
    let base = title.as_mut_ptr() as usize;
    let mut shadow = Arc::new(Shadow::fed_test(base as u64, SIZE as u64).unwrap());
    assert!(shadow.fed_mapping().is_none(), "set LARP_HEAP_DIRECT=0");
    assert!(heapfeed::fill(&mut shadow));
    heapfeed::cards_own(&[(base + SIZE - LINE, base + SIZE)]);
    let (alias, offset, length) = shadow.on_element((base + LINE) as u64, 12).unwrap();
    assert_eq!((offset, length), (0, (SIZE - LINE) as u64));
    assert_ne!(alias.as_raw(), shadow.buffer.as_raw());
    let back = host.read_back_buffer(Pool::ReadBack, SIZE as u64).unwrap();
    let alias_back = host.read_back_buffer(Pool::ReadBack, length).unwrap();

    // Isolate the initial whole-heap fill, then test copy-only drains and
    // graphics preludes both with and without a later overlapping copy.
    for pass in 0..=4usize {
        let mut prelude = (pass >= 3).then(PreludeSends::default);
        let mut batch = CopyBatch::new();
        let mut submitted = host.submitted.lock().unwrap_or_else(|e| e.into_inner());
        let number = STARTED.fetch_add(1, Ordering::AcqRel) + 1;
        let before = scatter.sent_graphics_fence.load(Ordering::Acquire);
        let graphics_before = submitted[GRAPHICS];
        let mut alias_expected = Vec::new();
        if pass == 0 {
            host.heap_send(&mut submitted, number, None, &mut batch);
        } else {
            let salt = (pass * 43) as u8;
            write(title, LINE, 48 << 10, salt);
            host.heap_send(&mut submitted, number, prelude.as_mut(), &mut batch);
            batch.flush(host, number);
            assert_eq!(scatter.sent_graphics_fence.load(Ordering::Acquire), before);
            assert_eq!(scatter.waited.load(Ordering::Relaxed), before);

            // These clusters require chronological resolution around each
            // large copy. Only the disjoint permuted rows can scatter.
            for start in [10 * LINE, 12 * LINE, 14 * LINE] {
                write(title, start - 64, 256, salt);
                write(title, start, 8192, salt + 1);
                write(title, start + 80, 48, salt + 2);
                write(title, start + 8128, 128, salt + 3);
            }
            for i in 0..ROWS {
                let row = i * 193 % ROWS;
                write(
                    title,
                    LINE + row * 512,
                    96,
                    (salt + 19).wrapping_add(row as u8),
                );
            }
            host.heap_send(&mut submitted, number, prelude.as_mut(), &mut batch);
            assert_eq!(scatter.sent_graphics_fence.load(Ordering::Acquire), before);
            assert_eq!(submitted[GRAPHICS], graphics_before);
            if let Some(p) = prelude.as_mut() {
                assert!(p.heap_scatter.is_some() && !p.is_empty());
                // Read the alias in the same ExecuteCommandLists as the
                // scatter, after its aliasing barrier and before later copies.
                alias_expected.extend_from_slice(&title[LINE..]);
                let (lease, list) = host.small_list().unwrap();
                // SAFETY: distinct buffers of length bytes, held through the fence.
                unsafe {
                    list.CopyBufferRegion(&alias_back, 0, &alias, 0, length);
                    list.ResourceBarrier(&[scatter_alias_barrier(&alias)]);
                    list.Close().unwrap();
                }
                p.push(list.cast().unwrap());
                keep_small(number, (lease, list), Vec::new());
            }
            if pass % 2 == 0 {
                write(title, LINE + 32, 24 << 10, salt.wrapping_add(101));
                host.heap_send(&mut submitted, number, prelude.as_mut(), &mut batch);
                assert!(
                    prelude
                        .as_ref()
                        .is_none_or(|p| p.is_empty() && p.heap_scatter.is_none())
                );
                let expected = if prelude.is_some() {
                    submitted[GRAPHICS]
                } else {
                    before
                };
                assert_eq!(
                    scatter.sent_graphics_fence.load(Ordering::Acquire),
                    expected
                );
                assert_eq!(scatter.waited.load(Ordering::Relaxed), expected);
            }
            if pass == 4 {
                batch.flush(host, number);
                // One slot belongs to the scatter above. Fill all remaining
                // slots before another eligible drain forces the copy fallback.
                for _ in 1..small_scatter::MAX_SLOTS {
                    scatter
                        .acquire(host, number, 16, true)
                        .expect("reserve scatter slot");
                }
                assert!(scatter.acquire(host, number, 16, true).is_none());
                for row in 0..ROWS {
                    write(
                        title,
                        LINE + row * 512 + 16,
                        48,
                        (row as u8).wrapping_add(53),
                    );
                }
                host.heap_send(&mut submitted, number, prelude.as_mut(), &mut batch);
            }
        }
        batch.flush(host, number);
        if let Some(p) = prelude.as_mut() {
            // Pass 3 reaches the normal submission path. Pass 4 already
            // flushed its prelude before the overlapping copy above.
            if pass == 3 {
                let mut lists = Vec::new();
                let mut ends = Vec::new();
                prepend_batch(&mut p.lists, &mut lists, &mut ends, false);
                assert!(!lists.is_empty());
                host.behind_copies(GRAPHICS);
                let (_, mark) = host
                    .send_groups(&mut submitted, GRAPHICS, &lists, &ends)
                    .unwrap();
                host.card_sent_at(GRAPHICS, mark);
                p.finish(mark);
            } else {
                assert!(p.is_empty() && p.heap_scatter.is_none());
            }
        }
        // Graphics fence values also count the readbacks. Compare against
        // this submission's real mark, not a count of scatter dispatches.
        let expected = if pass >= 3 {
            assert!(submitted[GRAPHICS] > graphics_before);
            submitted[GRAPHICS]
        } else {
            assert_eq!(submitted[GRAPHICS], graphics_before);
            before
        };
        host.behind_copies(GRAPHICS);
        let (lease, list) = host.small_list().unwrap();
        // SAFETY: both resources cover SIZE bytes. A separate execute follows
        // all previous graphics work and the final wait for the copy queue.
        unsafe {
            list.CopyBufferRegion(&back, 0, &shadow.buffer, 0, SIZE as u64);
            list.Close().unwrap();
        }
        let value = host
            .send_lists(&mut submitted, GRAPHICS, &[Some(list.cast().unwrap())])
            .unwrap();
        keep_small(number, (lease, list), Vec::new());
        let fence = &host.fences[GRAPHICS];
        // SAFETY: a null event blocks until this queue's signal completes.
        unsafe {
            fence
                .SetEventOnCompletion(value, HANDLE::default())
                .unwrap();
            assert_eq!(fence.GetCompletedValue(), value, "graphics device removed");
        }
        assert_eq!(
            scatter.sent_graphics_fence.load(Ordering::Acquire),
            expected
        );
        assert!(!heapfeed::queued());
        FINISHED.store(number, Ordering::Release);
        drop(submitted);
        bury(number);
        if !alias_expected.is_empty() {
            check(
                &alias_back,
                &alias_expected,
                pass,
                "alias before final copy",
            );
        }
        check(&back, title, pass, "full heap");
    }

    // Exhaustion above is temporary. Simulate a genuine allocation error
    // without exhausting device memory. This test runs in its own process.
    assert!(small_scatter::ready());
    small_scatter::allocation_failed();
    assert!(!small_scatter::ready());
    assert!(small_scatter::enabled());
}
