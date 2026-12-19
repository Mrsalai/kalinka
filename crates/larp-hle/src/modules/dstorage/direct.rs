//! The storage the engine's own functions ask of the console's library, for
//! replacements of those functions (`apps/larp` `storage`): the same files,
//! queues and status arrays, asked for by plain calls. What is handed out are
//! the objects the library's interface would have given, as other functions
//! of the engine let them go.

use std::cell::RefCell;
use std::ffi::c_char;

use super::*;

/// A read as the engine fills it in: `DSTORAGE_REQUEST` of the console's
/// library, 0x48 bytes.
pub type Words = [u64; 9];
const _: () = assert!(size_of::<Request>() == size_of::<Words>());

pub fn factory() -> usize {
    (&raw const FACTORY_OBJECT) as usize
}

/// A file opened for reading; 0: it is not there.
///
/// # Safety
/// `path` is a path of 16-bit characters that ends with a 0.
pub unsafe fn open(path: *const u16) -> usize {
    let mut file = std::ptr::null_mut();
    if open_file(std::ptr::null(), path, std::ptr::null(), &mut file) < 0 { 0 } else { file as usize }
}

/// A status array of `entries`, each of them done.
pub fn array(entries: u32) -> usize {
    let mut array = std::ptr::null_mut();
    create_status_array(std::ptr::null(), entries, std::ptr::null(), std::ptr::null(), &mut array);
    array as usize
}

/// A queue for reads of files, or of memory.
pub fn queue_for(of_memory: bool, capacity: u16, priority: i8, name: *const c_char) -> usize {
    let desc = QueueDesc { source_type: of_memory.into(), capacity, priority, name, unknown: 1 };
    let mut queue = std::ptr::null_mut();
    create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut queue);
    queue as usize
}

/// # Safety
/// `queue` is one of [`queue_for`] or of the library's interface.
pub unsafe fn enqueue(queue: usize, request: &Words) {
    if INSTEAD.load(Ordering::Relaxed) && HEARD.with_borrow_mut(|heard| heard.as_mut().map(|h| h.push(*request))).is_some() {
        return;
    }
    enqueue_request(queue as QueueRef, (&raw const *request).cast());
}

/// Entry 0 of `array` is written once all enqueued so far is done; and all of
/// it begins.
///
/// # Safety
/// Both are of this module or of the library's interface.
pub unsafe fn submit_with(queue: usize, array: usize) {
    enqueue_status(queue as QueueRef, array as Array, 0);
    submit(queue as QueueRef);
}

/// Whether entry 0 of `array` is written.
///
/// # Safety
/// `array` is as in [`submit_with`].
pub unsafe fn done(array: usize) -> bool {
    is_complete(array as Array, 0)
}

/// # Safety
/// As [`submit_with`]; nobody uses either again.
pub unsafe fn end(queue: usize, array: usize) {
    release(array as Array);
    close(queue as QueueRef);
}

thread_local! {
    static HEARD: RefCell<Option<Vec<Words>>> = const { RefCell::new(None) };
}
static LISTENS: AtomicBool = AtomicBool::new(false);
static INSTEAD: AtomicBool = AtomicBool::new(false);

/// The reads `run` asks of [`enqueue`] on this thread, none of which is made:
/// for tests.
pub fn instead(run: impl FnOnce()) -> Vec<Words> {
    INSTEAD.store(true, Ordering::Relaxed);
    HEARD.set(Some(Vec::new()));
    run();
    HEARD.take().unwrap_or_default()
}

/// The reads `run` enqueues on this thread, which are made all the same.
pub fn listen(run: impl FnOnce()) -> Vec<Words> {
    LISTENS.store(true, Ordering::Relaxed);
    HEARD.set(Some(Vec::new()));
    run();
    HEARD.take().unwrap_or_default()
}

/// The engine's request at `request`, not null, as the library got it.
pub(super) fn heard(request: *const Request) {
    if LISTENS.load(Ordering::Relaxed) {
        HEARD.with_borrow_mut(|heard| {
            if let Some(heard) = heard {
                // SAFETY: the engine's 0x48 bytes, gaps and all, which it
                // zeroes first.
                heard.push(unsafe { request.cast::<Words>().read_unaligned() });
            }
        });
    }
}

/// `LARP_STORAGE=count`: what is read, every half minute, at a submit.
pub(super) mod tally {
    use std::collections::BTreeMap;

    use super::*;

    #[derive(Default, Clone, Copy, Debug, PartialEq)]
    struct Sum {
        reads: u64,
        small: u64,
        packed: u64,
        bytes: u64,
    }

    #[derive(Default)]
    struct Tally {
        since: Option<Instant>,
        submits: u64,
        kinds: BTreeMap<(&'static str, &'static str), Sum>,
        files: BTreeMap<String, Sum>,
    }

    static TALLY: Mutex<Option<Tally>> = Mutex::new(None);

    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("LARP_STORAGE").is_ok_and(|v| v.trim() == "count"))
    }

    /// Microsoft's least advised for a read.
    const SMALL: u32 = 32 << 10;

    impl Sum {
        fn add(&mut self, packed: u32, bytes: u32) {
            self.reads += 1;
            self.small += u64::from(packed < SMALL);
            self.packed += u64::from(packed);
            self.bytes += u64::from(bytes);
        }
    }

    fn kind(options: u64) -> &'static str {
        match (options & ZLIB != 0, options & BCPACK != 0) {
            (false, false) => "plain",
            (true, false) => "zlib",
            (false, true) => "block packed",
            (true, true) => "block packed and zlib",
        }
    }

    pub(crate) fn read(request: &Request, into: Option<&Destination>) {
        if !on() {
            return;
        }
        let to = match into {
            None => "pages",
            Some(Destination::Title) => "memory",
            Some(Destination::Buffer(_)) => "a texture's buffer",
            Some(Destination::Refused) => "nowhere",
        };
        let file = request.file_source().and_then(|_| file_id(request)).and_then(store::FileId::basename).unwrap_or("memory");
        let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
        let tally = tally.get_or_insert_with(Tally::default);
        tally.since.get_or_insert_with(Instant::now);
        let (packed, bytes) = (request.source_size, request.destination_size);
        tally.kinds.entry((kind(request.options), to)).or_default().add(packed, bytes);
        match tally.files.get_mut(file) {
            Some(sum) => sum.add(packed, bytes),
            None => tally.files.entry(file.to_owned()).or_default().add(packed, bytes),
        }
    }

    pub(crate) fn submitted() {
        if !on() {
            return;
        }
        let mut tally = TALLY.lock().unwrap_or_else(|e| e.into_inner());
        let Some(now) = tally.as_mut() else { return };
        now.submits += 1;
        let seconds = now.since.map_or(0.0, |s| s.elapsed().as_secs_f64());
        if seconds < 30.0 {
            return;
        }
        let line = said(now, seconds);
        *tally = None;
        tracing::info!("storage, a second over {seconds:.0} s:{line}");
    }

    fn said(tally: &Tally, seconds: f64) -> String {
        let one = |s: &Sum| {
            format!(
                "{:.1} reads ({:.0}% under 32 KiB), {:.2} MB as {:.2} MB",
                s.reads as f64 / seconds,
                100.0 * s.small as f64 / s.reads.max(1) as f64,
                s.packed as f64 / 1e6 / seconds,
                s.bytes as f64 / 1e6 / seconds
            )
        };
        let mut line = format!(" {:.1} submits;", tally.submits as f64 / seconds);
        for ((kind, to), sum) in &tally.kinds {
            line += &format!(" [{kind} to {to}: {}]", one(sum));
        }
        let mut files: Vec<_> = tally.files.iter().collect();
        files.sort_by_key(|(_, s)| std::cmp::Reverse(s.bytes));
        for (name, sum) in files.iter().take(8) {
            line += &format!(" [{name}: {}]", one(sum));
        }
        line
    }

    #[test]
    fn the_line_has_rates_and_the_largest_files_first() {
        let mut tally = Tally { submits: 20, ..Default::default() };
        tally.kinds.entry((kind(ZLIB), "memory")).or_default().add(1000, 1_000_000);
        tally.kinds.entry((kind(ZLIB), "memory")).or_default().add(1_000_000, 3_000_000);
        tally.files.entry("a".into()).or_default().add(1, 10);
        tally.files.entry("b".into()).or_default().add(1, 1_000_000);
        let line = said(&tally, 10.0);
        assert!(line.starts_with(" 2.0 submits; [zlib to memory: 0.2 reads (50% under 32 KiB), 0.10 MB as 0.40 MB]"), "{line}");
        assert!(line.find("[b:").unwrap() < line.find("[a:").unwrap());
        assert_eq!([kind(0), kind(2), kind(3)], ["plain", "block packed", "block packed and zlib"]);
    }
}
