use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::time::{Duration, Instant};

const NONE: u64 = 0x0ddf_0001_fffe;
const FREE: u64 = 0x0de0_0000_0001;

#[repr(C)]
struct Pool {
    prefix: [u8; 24],
    pages: u64,
    head: AtomicU64,
}

// A test caller containing the original empty comparison. Check the returned
// ZF as well as the full tagged head. No game code or assets are loaded.
std::arch::global_asm!(
    "
    .globl admission_fixture
    .globl admission_fixture_cmp
    .seh_proc admission_fixture
admission_fixture:
    sub rsp, 40
    .seh_stackalloc 40
    .seh_endprologue
    mov rax, rdx
admission_fixture_cmp:
    cmp eax, 0x1fffe
    setne r10b
    mov [r9], rax
    mov [r9 + 8], rcx
    mov [r9 + 16], rdx
    mov [r9 + 24], r8
    movzx eax, r10b
    add rsp, 40
    ret
    .seh_endproc

    .globl returned_fixture
    .globl returned_fixture_cmp
    .seh_proc returned_fixture
returned_fixture:
    sub rsp, 40
    .seh_stackalloc 40
    .seh_endprologue
    mov rax, rdx
returned_fixture_cmp:
    cmp qword ptr [rcx + 24], 0
    setne r10b
    mov [r9], rax
    mov [r9 + 8], rcx
    movzx eax, r10b
    add rsp, 40
    ret
    .seh_endproc
    "
);
unsafe extern "system" {
    fn admission_fixture(pool: *const Pool, seen: u64, job: u64, out: *mut u64) -> u32;
    fn admission_fixture_cmp();
    fn returned_fixture(pool: *const Pool, tag: u64, reserved: u64, out: *mut u64) -> u32;
    fn returned_fixture_cmp();
}
fn gate(pool: &Pool, seen: u64) -> (bool, u64) {
    install_fixture();
    let mut out = [0u64; 4];
    // SAFETY: the fixture is installed once before any call. Both pointers
    // are valid for the duration of this call and the result fits in out.
    let ready = unsafe {
        windows_sys::Win32::Foundation::SetLastError(0x5a5a);
        let result = admission_fixture(pool, seen, 0x30018, out.as_mut_ptr());
        let last = windows_sys::Win32::Foundation::GetLastError();
        assert_eq!(last, 0x5a5a);
        result
    };
    assert_eq!(out[1..], [pool as *const _ as u64, seen, 0x30018]);
    (ready != 0, out[0])
}
fn install_fixture() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: the private fixtures above are idle until this Once completes.
        unsafe {
            super::install_cmp(
                returned_fixture_cmp as *const () as usize,
                &super::PAGE_CMP,
                super::batch_give as *const (),
            )
            .unwrap();
            super::install_cmp(
                admission_fixture_cmp as *const () as usize,
                &super::EMPTY_CMP,
                super::batch_take as *const (),
            )
            .unwrap();
        }
    });
}
fn notify(pool: &Pool) {
    install_fixture();
    let mut out = [0u64; 2];
    // SAFETY: the fixture sees a live header and just writes the two output words.
    let pages = unsafe {
        windows_sys::Win32::Foundation::SetLastError(0xface);
        let result = returned_fixture(pool, 0x1122334455667788, 0, out.as_mut_ptr());
        let last = windows_sys::Win32::Foundation::GetLastError();
        assert_eq!(last, 0xface);
        result
    };
    assert_eq!(out, [0x1122334455667788, pool as *const _ as u64]);
    assert_eq!(pages != 0, pool.pages != 0);
}
fn publish(pool: &Pool, head: u64) {
    pool.head.store(head, SeqCst);
    notify(pool);
}
fn pool(head: u64) -> Pool {
    Pool {
        prefix: [0; 24],
        pages: 0,
        head: AtomicU64::new(head),
    }
}

#[test]
fn ready_path_keeps_the_exact_tagged_head() {
    let slots = pool(FREE);
    assert_eq!(gate(&slots, FREE), (true, FREE));
    assert_eq!(slots.head.load(SeqCst), FREE);
}

#[test]
fn a_racing_return_replaces_stale_empty_head_before_the_branch() {
    // The slot became free after the previous load or failed compare-exchange.
    let slots = pool(FREE);
    assert_eq!(gate(&slots, NONE), (true, FREE));
    assert_eq!(slots.head.load(SeqCst), FREE);
}

#[test]
fn a_return_wakes_the_waiter_with_the_full_tag() {
    let slots = pool(NONE);
    let start = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            notify(&slots); // A wake without progress must not grant a slot.
            std::thread::sleep(Duration::from_millis(12));
            publish(&slots, FREE);
        });
        assert_eq!(gate(&slots, NONE), (true, FREE));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "missed notification"
        );
    });
}

#[test]
fn a_lost_claim_reenters_the_gate_and_never_grants_one_slot_twice() {
    let slots = pool(FREE);
    let barrier = std::sync::Barrier::new(2);
    let in_use = AtomicU64::new(0);
    let successes = AtomicU64::new(0);
    let losses = AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                let mut head = slots.head.load(SeqCst);
                barrier.wait();
                loop {
                    let (ok, expected) = gate(&slots, head);
                    assert!(ok, "worker would take the fatal empty branch");
                    assert_eq!(expected as u32, 1);
                    match slots.head.compare_exchange(expected, NONE, SeqCst, SeqCst) {
                        Ok(_) => {
                            assert_eq!(in_use.fetch_add(1, SeqCst), 0);
                            successes.fetch_add(1, SeqCst);
                            std::thread::sleep(Duration::from_millis(10));
                            assert_eq!(in_use.fetch_sub(1, SeqCst), 1);
                            publish(&slots, expected + (1 << 32));
                            break;
                        }
                        Err(actual) => {
                            losses.fetch_add(1, SeqCst);
                            head = actual;
                        }
                    }
                }
            });
        }
    });
    assert_eq!(successes.load(SeqCst), 2);
    assert_eq!(losses.load(SeqCst), 1);
}

#[test]
fn a_stuck_pool_keeps_the_original_failure_branch() {
    let slots = pool(NONE);
    let start = Instant::now();
    assert_eq!(gate(&slots, NONE), (false, NONE));
    assert!(start.elapsed() >= Duration::from_secs(5));
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn return_preserves_the_page_cleanup_branch() {
    let mut slots = pool(FREE);
    notify(&slots);
    slots.pages = 0x100000000;
    notify(&slots);
}

#[test]
fn multiple_waiters_share_one_slot_across_successive_returns() {
    let slots = pool(NONE);
    let start = Instant::now();
    let ready = std::sync::Barrier::new(9);
    let owned = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                ready.wait();
                let mut head = NONE;
                loop {
                    let (ok, seen) = gate(&slots, head);
                    assert!(ok);
                    assert_eq!(seen as u32, 1);
                    match slots.head.compare_exchange(
                        seen,
                        (seen & !0xffff_ffff) | 0x1_fffe,
                        SeqCst,
                        SeqCst,
                    ) {
                        Ok(_) => {
                            assert_eq!(owned.swap(1, SeqCst), 0);
                            std::thread::yield_now();
                            assert_eq!(owned.swap(0, SeqCst), 1);
                            publish(&slots, seen + (1 << 32));
                            break;
                        }
                        Err(actual) => head = actual,
                    }
                }
            });
        }
        ready.wait();
        std::thread::sleep(Duration::from_millis(20));
        publish(&slots, FREE);
    });
    assert_eq!(slots.head.load(SeqCst), FREE + (8 << 32));
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "a waiter slept through a release"
    );
}

#[test]
fn competing_workers_never_duplicate_or_lose_any_of_three_slots() {
    // Same index + generation format as the title. Here a separate bitmap
    // tracks actual ownership so double claims cannot pass by cancelling out.
    let slots = pool(0);
    let links = [
        AtomicU64::new(1),
        AtomicU64::new(2),
        AtomicU64::new(0x1_fffe),
    ];
    let owned = AtomicU64::new(0);
    let ready = std::sync::Barrier::new(16);
    let start = Instant::now();
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                ready.wait();
                for _ in 0..256 {
                    let mut head = slots.head.load(SeqCst);
                    let index = loop {
                        let (ok, seen) = gate(&slots, head);
                        assert!(ok);
                        let index = seen as u32 as usize;
                        let next = (seen & !0xffff_ffff) | links[index].load(SeqCst);
                        match slots.head.compare_exchange(seen, next, SeqCst, SeqCst) {
                            Ok(_) => break index,
                            Err(actual) => head = actual,
                        }
                    };
                    let bit = 1u64 << index;
                    assert_eq!(owned.fetch_or(bit, SeqCst) & bit, 0);
                    std::thread::yield_now();
                    assert_eq!(owned.fetch_and(!bit, SeqCst) & bit, bit);
                    let mut old = slots.head.load(SeqCst);
                    loop {
                        links[index].store(old & 0x1_ffff, SeqCst);
                        let new = ((old & !0xffff_ffff) + (1 << 32)) | index as u64;
                        match slots.head.compare_exchange(old, new, SeqCst, SeqCst) {
                            Ok(_) => break,
                            Err(actual) => old = actual,
                        }
                    }
                    notify(&slots);
                }
            });
        }
    });
    let head = slots.head.load(SeqCst);
    assert_eq!(head >> 32, 4096);
    let mut index = head & 0x1_ffff;
    let mut free = 0;
    for _ in 0..3 {
        free |= 1 << index;
        index = links[index as usize].load(SeqCst);
    }
    assert_eq!(index, 0x1_fffe);
    assert_eq!(free, 7);
    assert_eq!(owned.load(SeqCst), 0);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "stalled until watchdog"
    );
}

#[test]
fn reject_a_mismatched_release_before_installing_any_site() {
    let mut image = vec![0u8; 0x4ec_ae20];
    let base = image.as_ptr() as usize;
    let mut write = |at: usize, code: &[u8]| image[at..at + code.len()].copy_from_slice(code);
    write(
        0x8f6607,
        &[
            0x48, 0x8b, 0x0d, 0x2a, 0x47, 0x0b, 0x09, 0x48, 0x8b, 0x41, 0x20, 0x3d, 0xfe, 0xff, 1,
            0, 0x0f, 0x84, 0xca, 1, 0, 0,
        ],
    );
    write(0x8f6639, &[0xf0, 0x4c, 0x0f, 0xb1, 0x59, 0x20, 0x75, 0xd1]);
    write(0x8f67e7, &[0xcc]);
    for (at, r, b) in [
        (0x8f67bc, 0x51, 0xd7),
        (0xc2057f, 0x59, 0xda),
        (0x4ecae02, 0x59, 0xda),
    ] {
        write(
            at,
            &[
                0xf0, 0x4c, 0x0f, 0xb1, r, 0x20, 0x75, b, 0x48, 0x83, 0x79, 0x18, 0, 0xf, 0x84,
            ],
        );
    }
    assert!(super::matches(base));
    // SAFETY: this test-owned image is private, mapped and idle. The wrong
    // hash or a single changed instruction must prevent *every* write.
    unsafe {
        assert!(!super::install_frame_admission("different", base).unwrap());
        for at in [0x8f6612, 0x8f663f, 0x8f67c4, 0xc20587, 0x4ecae0a, 0x8f67e7] {
            image[at] ^= 1;
            assert!(super::install_frame_admission(super::HASH, base).is_err());
            image[at] ^= 1;
            assert!(super::matches(base));
        }
    }
}

#[test]
fn busy_snapshot_reports_work_and_ignores_unused_or_unreadable_storage() {
    let mut storage = vec![0u8; 3 * 0x9660];
    let cells = [0x5fffeu32, 0x3fffe, 0x7fffe];
    let mut header = [
        storage.as_ptr() as usize,
        (3 << 32) | 0x9660,
        3,
        0,
        NONE as usize,
        cells.as_ptr() as usize,
    ];
    for (i, (kind, remaining, refs)) in
        [(0x2002cu32, 16u32, 3u32), (0x10002, 0, 1), (0x30018, 0, 0)]
            .into_iter()
            .enumerate()
    {
        for (off, value) in [
            (12, 64),
            (0x961a, kind),
            (0x9644, 64),
            (0x9648, remaining),
            (0x964c, refs),
        ] {
            let at = i * 0x9660 + off;
            storage[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    assert_eq!(
        super::owners(header.as_ptr() as usize),
        [Some((0x2002c, 16, 3)), Some((0x10002, 0, 1)), None]
    );
    header[0] = 1;
    assert_eq!(super::owners(header.as_ptr() as usize), [None; 3]);
    std::hint::black_box((&storage, &cells));
}
