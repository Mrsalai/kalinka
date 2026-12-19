//! Streamed textures loaded by DirectStorage from the texture packs
//! (`larp_formats::texpack`) straight into their D3D12 textures.
//!
//! The title's commit of new levels (`043C4850`) says which levels of which
//! texture it wants. With a pack of its archive, its read is not made: each
//! unit of those levels is one request whose destination is the texture's
//! own subresources. The card unpacks it; nothing is detiled or copied by
//! the layer. Everything asked for since the last submission goes in one; a
//! change is complete when the fence has passed the value after its requests.
//!
//! `LARP_TEXTURE_PACKS_CHECK=1`: every second load is read as before, and
//! what it brings is compared with the packs.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::{AcqRel, Relaxed, Release}};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use larp_formats::texpack::{HEADER, Pack, Texture, Unit};
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use crate::texevents::Hosted;

/// Whether the packs are used, whatever of them there is yet.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_TEXTURE_PACKS").is_some_and(|v| !v.is_empty() && v != "0"))
}

/// Whether this load is one to compare ([`compared`]): every second one
/// with `LARP_TEXTURE_PACKS_CHECK=1`, so a run does both.
pub(crate) fn compares() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    static LOADS: AtomicU64 = AtomicU64::new(0);
    *ON.get_or_init(|| std::env::var("LARP_TEXTURE_PACKS_CHECK").is_ok_and(|v| v.trim() == "1"))
        && LOADS.fetch_add(1, Relaxed) & 1 == 0
}

/// A pack, open.
pub struct Open {
    pub(crate) pack: Pack,
    path: PathBuf,
    file: File,
    /// DirectStorage's own opening of it.
    storage: OnceLock<Option<crate::dstor::Object>>,
}

static PACKS: OnceLock<HashMap<String, Arc<Open>>> = OnceLock::new();

/// The name of an archive's pack, from a path in the title's folder.
pub fn name_of(path: &str) -> String {
    let path = path.to_lowercase().replace('/', "\\");
    let path = path.split_once(":\\").map_or(path.as_str(), |p| p.1);
    let parts: Vec<_> = path.split('\\').filter(|p| !p.is_empty() && *p != ".").collect();
    parts.join("_").replace(".ttpf", ".txp")
}

fn crc(bytes: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(0, bytes)
}

fn read_at(file: &File, at: u64, len: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; len];
    let mut done = 0;
    while done < len {
        match file.seek_read(&mut bytes[done..], at + done as u64) {
            Ok(0) => return Err("a short file".into()),
            Ok(n) => done += n,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(bytes)
}

fn open_one(path: &Path) -> Result<Open, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let head = read_at(&file, 0, HEADER)?;
    Pack::source_of(&head, len, crc).ok_or("not a whole pack")?;
    let (at, bytes) = Pack::index_of(&head).ok_or("no index")?;
    let pack = Pack::decode(&head, &read_at(&file, at, bytes)?, crc).ok_or("a damaged index")?;
    Ok(Open { pack, path: path.to_owned(), file, storage: OnceLock::new() })
}

/// Opens every pack in `dir`, once all are made.
pub fn open(dir: &Path) {
    let began = Instant::now();
    let mut packs = HashMap::new();
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|x| x != "txp") {
            continue;
        }
        match open_one(&path) {
            Ok(open) => {
                packs.insert(path.file_name().unwrap_or_default().to_string_lossy().into_owned(), Arc::new(open));
            }
            Err(why) => tracing::warn!(path = %path.display(), "texture packs: one is not used: {why}"),
        }
    }
    let textures: usize = packs.values().map(|p| p.pack.textures.len()).sum();
    tracing::info!(packs = packs.len(), textures, ms = began.elapsed().as_millis() as u64, "texture packs: open");
    let used = !packs.is_empty();
    let _ = PACKS.set(packs);
    // (Its start takes most of a second: not within the first load.)
    if used {
        ready();
    }
}

/// The pack of the archive the title opened as `path`, `len` bytes long
/// and written at `time`. `None` before the packs are open: ask again.
pub fn find(path: &str, len: u64, time: u64) -> Option<Option<Arc<Open>>> {
    let open = PACKS.get()?.get(&name_of(path));
    Some(open.filter(|o| (o.pack.source.len, o.pack.source.time) == (len, time)).cloned())
}

/// Units of a texture on their way into it.
pub(crate) struct Job {
    pub handle: u64,
    /// The change of the handle they are for, and the levels they bring.
    pub id: u64,
    pub new: (u32, u32),
    pub hosted: Arc<Hosted>,
    pub pack: Arc<Open>,
    /// Each with its first subresource and their number.
    pub units: Vec<(Unit, u32, u32)>,
    pub pieces: Vec<(u32, u32)>,
    pub asked: Instant,
    /// Dropped when the levels are in, or lost.
    pub ticket: Option<Ticket>,
}

/// A streaming job of the title's whose levels come from the packs.
///
/// The title takes a job as read when its storage queue has passed the
/// sequence number in the job (`00121F20`), which is all ones while the job
/// is being issued (`00122CE0`). It stays so here until the job's last
/// levels have landed: the title then waits for them as for its own reads.
struct Waiting {
    /// Loads under way, and one for the issuing itself.
    left: AtomicU32,
    /// Where the number goes, and the number.
    at: AtomicUsize,
    sequence: AtomicU64,
}

thread_local! {
    static ISSUING: std::cell::RefCell<Option<Arc<Waiting>>> = const { std::cell::RefCell::new(None) };
}

/// One load of a job ([`Waiting`]).
pub(crate) struct Ticket(Arc<Waiting>);

impl Drop for Ticket {
    fn drop(&mut self) {
        if self.0.left.fetch_sub(1, AcqRel) == 1 {
            let at = self.0.at.load(Relaxed);
            if at != 0 {
                // SAFETY: the title's job, which stays in its list of jobs
                // being read until it finds the number there.
                unsafe { (*(at as *const AtomicU64)).store(self.0.sequence.load(Relaxed), Release) };
            }
        }
    }
}

/// The title's thread issues a job from here to [`job_issued`].
pub fn job_begins() {
    if on() {
        let job = Waiting { left: AtomicU32::new(1), at: AtomicUsize::new(0), sequence: AtomicU64::new(0) };
        ISSUING.set(Some(Arc::new(job)));
    }
}

/// The ticket of a load of the job being issued on this thread.
pub(crate) fn ticket() -> Option<Ticket> {
    ISSUING.with_borrow(|job| {
        job.as_ref().map(|job| {
            job.left.fetch_add(1, Relaxed);
            Ticket(job.clone())
        })
    })
}

/// The job is issued: `sequence` belongs at `at`, once its loads are in.
///
/// # Safety
/// `at` is the title's, 8 bytes, and stays so until the number is there.
pub unsafe fn job_issued(at: usize, sequence: u64) {
    match ISSUING.take() {
        Some(job) => {
            job.at.store(at, Relaxed);
            job.sequence.store(sequence, Relaxed);
            drop(Ticket(job));
        }
        // SAFETY: by the caller.
        None => unsafe { (*(at as *const AtomicU64)).store(sequence, Release) },
    }
}

struct Counts {
    loads: AtomicU64,
    units: AtomicU64,
    packed: AtomicU64,
    unpacked: AtomicU64,
    batches: AtomicU64,
    micros: AtomicU64,
    longest: AtomicU64,
    by_cpu: AtomicU64,
    failed: AtomicU64,
    same: AtomicU64,
    different: AtomicU64,
}
static N: Counts = Counts {
    loads: AtomicU64::new(0),
    units: AtomicU64::new(0),
    packed: AtomicU64::new(0),
    unpacked: AtomicU64::new(0),
    batches: AtomicU64::new(0),
    micros: AtomicU64::new(0),
    longest: AtomicU64::new(0),
    by_cpu: AtomicU64::new(0),
    failed: AtomicU64::new(0),
    same: AtomicU64::new(0),
    different: AtomicU64::new(0),
};

/// Loads the packs were asked for and did not take, by the reason.
static OLD_WAY: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

pub(crate) fn old_way(why: &'static str) {
    *OLD_WAY.lock().unwrap_or_else(|e| e.into_inner()).entry(why).or_default() += 1;
}

fn sender() -> Option<&'static Sender<Job>> {
    static SENDER: OnceLock<Option<Sender<Job>>> = OnceLock::new();
    SENDER
        .get_or_init(|| match start() {
            Ok(s) => Some(s),
            Err(why) => {
                tracing::warn!("texture packs: no DirectStorage, the archives are read as before: {why}");
                None
            }
        })
        .as_ref()
}

/// Whether loads can be given ([`give`]): DirectStorage runs.
pub(crate) fn ready() -> bool {
    sender().is_some()
}

pub(crate) fn give(job: Job) {
    if let Some(s) = sender()
        && let Err(back) = s.send(job)
    {
        by_cpu(back.0);
    }
}

struct Batch {
    value: u64,
    jobs: Vec<Job>,
}

fn start() -> Result<Sender<Job>, String> {
    let host = crate::host::host().ok_or("no device")?;
    let queue = Arc::new(crate::dstor::Queue::new(host.device.as_raw())?);
    // SAFETY: a live device.
    let fence: ID3D12Fence =
        unsafe { host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(|e| e.to_string())?;
    tracing::info!(
        unpacked_by = %queue.support,
        own_queue = queue.declared,
        staging_mb = crate::dstor::STAGING >> 20,
        "texture packs: DirectStorage loads the streamed textures"
    );
    let (give, jobs) = channel::<Job>();
    let (sent, batches) = channel::<Batch>();
    let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
        std::thread::Builder::new().name(name.into()).spawn(f).map(drop).map_err(|e| e.to_string())
    };
    let (q, f) = (queue.clone(), fence.clone());
    spawn("larp-texload", Box::new(move || issue(&q, &f, &jobs, &sent)))?;
    spawn("larp-texload-done", Box::new(move || finish(&queue, &fence, &batches)))?;
    Ok(give)
}

/// Requests of one submission after which no more loads are added.
const MOST: usize = 512;
/// Requests after which the fence is signalled within a submission: the
/// first loads of a large one do not wait for its last.
const STEP: usize = 64;

fn issue(queue: &crate::dstor::Queue, fence: &ID3D12Fence, jobs: &Receiver<Job>, sent: &Sender<Batch>) {
    let mut value = 0;
    while let Ok(first) = jobs.recv() {
        let (mut next, mut batch, mut requests) = (Some(first), Vec::new(), 0);
        let mut signalled = 0;
        let mut step = |batch: &mut Vec<Job>| {
            value += 1;
            queue.signal(fence.as_raw(), value);
            sent.send(Batch { value, jobs: std::mem::take(batch) }).is_ok()
        };
        while let Some(job) = next.take() {
            let pack = job.pack.clone();
            let file = pack.storage.get_or_init(|| match queue.open(&pack.path) {
                Ok(f) => Some(f),
                Err(why) => {
                    tracing::warn!("texture packs: DirectStorage does not open one: {why}");
                    None
                }
            });
            let texture = job.hosted.texture(crate::texevents::Maker::Thread).map(Interface::as_raw);
            match (file, texture) {
                // (No memory for the texture: the change ends without it.)
                (_, None) => crate::mips::packed_landed(job, Vec::new(), false),
                (None, _) => by_cpu(job),
                (Some(file), Some(texture)) => {
                    for &(unit, sub, count) in &job.units {
                        queue.read(file, unit.at, unit.packed, unit.size, texture, sub, count);
                        N.packed.fetch_add(u64::from(unit.packed), Relaxed);
                        N.unpacked.fetch_add(u64::from(unit.size), Relaxed);
                    }
                    requests += job.units.len();
                    batch.push(job);
                    if requests - signalled >= STEP {
                        signalled = requests;
                        if !step(&mut batch) {
                            return;
                        }
                    }
                }
            }
            if requests < MOST {
                next = jobs.try_recv().ok();
            }
        }
        if requests == 0 {
            continue;
        }
        if !batch.is_empty() && !step(&mut batch) {
            return;
        }
        queue.submit();
        N.units.fetch_add(requests as u64, Relaxed);
        N.batches.fetch_add(1, Relaxed);
    }
}

fn finish(queue: &crate::dstor::Queue, fence: &ID3D12Fence, batches: &Receiver<Batch>) {
    while let Ok(batch) = batches.recv() {
        // SAFETY: a live fence; with no event the call returns once the
        // fence has passed the value.
        let waited = unsafe { fence.SetEventOnCompletion(batch.value, windows::Win32::Foundation::HANDLE::default()) };
        let failed = queue.failures();
        if let Err(error) = &waited {
            tracing::error!(%error, "texture packs: a batch was not waited for");
        }
        if let Some((count, hr)) = failed {
            N.failed.fetch_add(u64::from(count), Relaxed);
            let hr = format_args!("{hr:#010x}").to_string();
            tracing::warn!(count, hr, "texture packs: requests failed, the batch is read by the CPU instead");
        }
        for job in batch.jobs {
            let micros = job.asked.elapsed().as_micros() as u64;
            N.loads.fetch_add(1, Relaxed);
            N.micros.fetch_add(micros, Relaxed);
            N.longest.fetch_max(micros, Relaxed);
            // (Which of the batch failed is said for the first one only.)
            if failed.is_some() || waited.is_err() {
                by_cpu(job);
            } else {
                crate::mips::packed_landed(job, Vec::new(), true);
            }
        }
    }
}

/// A unit's bytes, unpacked by the CPU and checked.
pub(crate) fn unpack(open: &Open, unit: &Unit) -> Result<Vec<u8>, String> {
    thread_local! {
        static CODEC: OnceLock<Result<crate::dstor::Codec, String>> = const { OnceLock::new() };
    }
    let packed = read_at(&open.file, unit.at, unit.packed as usize)?;
    let mut out = vec![0u8; unit.size as usize];
    let n = CODEC.with(|c| {
        let codec = c.get_or_init(crate::dstor::Codec::new).as_ref().map_err(Clone::clone)?;
        codec.decompress(&packed, &mut out).map_err(|hr| format!("{hr:#010x}"))
    })?;
    if n != out.len() || crc(&out) != unit.crc {
        return Err("other bytes than were packed".into());
    }
    Ok(out)
}

/// A job DirectStorage did not do: unpacked here and uploaded like a read's
/// levels.
fn by_cpu(job: Job) {
    N.by_cpu.fetch_add(1, Relaxed);
    let mut ops = Vec::new();
    for (unit, sub, count) in &job.units {
        let op = unpack(&job.pack, unit)
            .and_then(|b| crate::mips::upload_packed(&job.hosted, &b, *sub, *count).ok_or("no upload memory".into()));
        match op {
            Ok(op) => ops.push(op),
            Err(why) => {
                tracing::error!(path = %job.pack.path.display(), at = unit.at, "texture packs: a unit is lost: {why}");
                crate::mips::packed_landed(job, Vec::new(), false);
                return;
            }
        }
    }
    crate::mips::packed_landed(job, ops, true);
}

/// The texture of `open` whose unpacked bytes start at `position`.
pub(crate) fn texture(open: &Open, position: u64) -> Option<&Texture> {
    open.pack.texture_at(position).filter(|t| t.record.position() == position && t.units != 0)
}

/// [`compares`]: how a level of a title's read compares with its unit.
pub(crate) fn compared(same: bool, said: impl FnOnce() -> String) {
    if same {
        N.same.fetch_add(1, Relaxed);
    } else if N.different.fetch_add(1, Relaxed) < 12 {
        tracing::error!("texture packs: a level differs from the title's read: {}", said());
    }
}

/// Texture loads whichever way: how many, their microseconds together and
/// the longest.
static LANDED: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

/// A change with new levels is complete, `after` it was opened.
pub(crate) fn landed_after(after: std::time::Duration) {
    let micros = after.as_micros() as u64;
    LANDED[0].fetch_add(1, Relaxed);
    LANDED[1].fetch_add(micros, Relaxed);
    LANDED[2].fetch_max(micros, Relaxed);
}

/// Seconds of CPU time the process has used.
fn cpu_seconds() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [a, b, kernel, user] = &mut t;
    // SAFETY: four outputs.
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, kernel, user) };
    [t[2], t[3]].iter().map(|t| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7).sum()
}

/// Since the last call, and what took the old way and why.
pub(crate) fn report(frames: u64) {
    let take = |c: &AtomicU64| c.swap(0, Relaxed);
    {
        static LAST: Mutex<Option<(Instant, f64)>> = Mutex::new(None);
        let now = (Instant::now(), cpu_seconds());
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).replace(now);
        let cores = last.map_or(0.0, |l| (now.1 - l.1) / (now.0 - l.0).as_secs_f64().max(1e-3));
        let [loads, micros, longest] = &LANDED;
        let (loads, micros, longest) = (take(loads), take(micros), take(longest));
        tracing::info!(
            "texture loads, either way: {loads}, {:.1} ms on average, {:.1} at most; the process used {cores:.2} cores",
            micros as f64 / 1e3 / loads.max(1) as f64,
            longest as f64 / 1e3
        );
    }
    if !on() {
        return;
    }
    let (loads, units, batches) = (take(&N.loads), take(&N.units), take(&N.batches));
    let why = std::mem::take(&mut *OLD_WAY.lock().unwrap_or_else(|e| e.into_inner()));
    tracing::info!(
        "texture packs, over {frames} frames: {loads} loads, {units} units in {batches} submissions, {:.1} MB read, \
         {:.1} MB unpacked; from asked to landed {:.1} ms on average, {:.1} at most; by the CPU {}, failed requests {}; \
         the old way {} {why:?}; compared: {} levels the same, {} different",
        take(&N.packed) as f64 / 1e6,
        take(&N.unpacked) as f64 / 1e6,
        take(&N.micros) as f64 / 1e3 / loads.max(1) as f64,
        take(&N.longest) as f64 / 1e3,
        take(&N.by_cpu),
        take(&N.failed),
        why.values().sum::<u64>(),
        N.same.load(Relaxed),
        N.different.load(Relaxed),
    );
}

#[test]
fn a_title_path_names_its_pack() {
    assert_eq!(name_of(r"G:\.\data\ttdb\maps\ttdb_maps_5_7.ttpf"), "data_ttdb_maps_ttdb_maps_5_7.txp");
    assert_eq!(name_of("data/ttdb/ui/Platform.ttpf"), "data_ttdb_ui_platform.txp");
}

#[test]
fn a_job_gets_its_number_with_its_last_load() {
    let number = AtomicU64::new(u64::MAX);
    let at = std::ptr::from_ref(&number) as usize;
    let begin = || ISSUING.set(Some(Arc::new(Waiting { left: AtomicU32::new(1), at: AtomicUsize::new(0), sequence: AtomicU64::new(0) })));
    begin();
    let (a, b) = (ticket(), ticket());
    drop(a);
    // SAFETY: the number above.
    unsafe { job_issued(at, 7) };
    assert_eq!(number.load(Relaxed), u64::MAX);
    assert!(ticket().is_none());
    drop(b);
    assert_eq!(number.load(Relaxed), 7);
    // Every load in before the job is issued, and no job at all.
    number.store(u64::MAX, Relaxed);
    begin();
    drop(ticket());
    assert_eq!(number.load(Relaxed), u64::MAX);
    // SAFETY: as above.
    unsafe { job_issued(at, 8) };
    assert_eq!(number.load(Relaxed), 8);
    // SAFETY: as above.
    unsafe { job_issued(at, 9) };
    assert_eq!(number.load(Relaxed), 9);
}

#[cfg(test)]
mod on_the_card {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
    use windows::core::Interface;

    /// Loads a pack's textures through DirectStorage into memory full of other
    /// bytes, again and again in the same heap, reads them back from the card
    /// and compares them with what the CPU unpacks:
    /// `LARP_DIRECTSTORAGE=<folder> LARP_TEST_PACK=<pack> cargo test ... -- --ignored --nocapture what_the_card_unpacks`
    #[test]
    #[ignore = "requires DirectStorage, a texture pack and a D3D12 device"]
    fn what_the_card_unpacks_is_what_the_cpu_does() {
        let path = PathBuf::from(std::env::var_os("LARP_TEST_PACK").unwrap());
        let most: usize = std::env::var("LARP_TEST_TEXTURES").ok().and_then(|v| v.parse().ok()).unwrap_or(2000);
        let pack = open_one(&path).unwrap();
        let mut textures: Vec<Texture> = pack.pack.textures.iter().copied().filter(|t| t.units != 0).collect();
        let step = (textures.len() / most).max(1);
        textures = textures.into_iter().step_by(step).take(most).collect();
        // SAFETY: every object lives until the fences have passed.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let direct: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            list.Close().unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let mut value = 0;
            const HEAP: u64 = 256 << 20;
            let mut heap: Option<ID3D12Heap> = None;
            let desc = D3D12_HEAP_DESC {
                SizeInBytes: HEAP,
                Properties: D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                Alignment: 64 << 10,
                Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES,
            };
            device.CreateHeap(&desc, &mut heap).unwrap();
            let heap = heap.unwrap();
            let mut back: Option<ID3D12Resource> = None;
            let buffer = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: 2 * HEAP,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let readback = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() };
            device
                .CreateCommittedResource(&readback, D3D12_HEAP_FLAG_NONE, &buffer, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)
                .unwrap();
            let back = back.unwrap();
            let mut seen = std::ptr::null_mut();
            back.Map(0, None, Some(&mut seen)).unwrap();
            let seen = seen as usize;

            for plain in [true, false] {
                crate::dstor::PLAIN.store(plain, Relaxed);
                let queue = crate::dstor::Queue::new(device.as_raw()).unwrap();
                assert_eq!(queue.declared, !plain);
                let file = queue.open(&path).unwrap();
                let (mut units, mut wrong, mut bytes, mut rounds) = (0u64, 0u64, 0u64, 0u32);
                let mut left = &textures[..];
                while !left.is_empty() {
                    // As many as the heap holds, loaded at once.
                    let (mut at, mut to) = (0u64, 0u64);
                    let mut made = Vec::new();
                    while let Some((t, rest)) = left.split_first() {
                        let r = &t.record;
                        let block = larp_formats::texture::format(r.format()).unwrap().block;
                        let volume = r.dimension() == larp_formats::texture::Dimension::Tex3d;
                        let desc = D3D12_RESOURCE_DESC {
                            Dimension: if volume { D3D12_RESOURCE_DIMENSION_TEXTURE3D } else { D3D12_RESOURCE_DIMENSION_TEXTURE2D },
                            Width: u64::from(r.width().next_multiple_of(block)),
                            Height: r.height().next_multiple_of(block),
                            DepthOrArraySize: r.depth() as u16,
                            MipLevels: r.mips() as u16,
                            Format: DXGI_FORMAT(r.format() as i32),
                            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                            ..Default::default()
                        };
                        let info = device.GetResourceAllocationInfo(0, &[desc]);
                        let begin = at.next_multiple_of(info.Alignment.max(1));
                        if info.SizeInBytes > HEAP {
                            left = rest;
                            continue;
                        }
                        if begin + info.SizeInBytes > HEAP {
                            break;
                        }
                        left = rest;
                        at = begin + info.SizeInBytes;
                        let mut texture: Option<ID3D12Resource> = None;
                        device.CreatePlacedResource(&heap, begin, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut texture).unwrap();
                        let texture = texture.unwrap();
                        for unit in pack.pack.units_of(t) {
                            let levels = r.levels_of(u32::from(unit.entry));
                            let first = levels.start + u32::from(unit.slice) * r.mips();
                            queue.read(&file, unit.at, unit.packed, unit.size, texture.as_raw(), first, levels.len() as u32);
                            let n = levels.len();
                            let mut places = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); n];
                            let (mut rows, mut row_bytes, mut total) = (vec![0u32; n], vec![0u64; n], 0u64);
                            device.GetCopyableFootprints(
                                &desc,
                                first,
                                n as u32,
                                0,
                                Some(places.as_mut_ptr()),
                                Some(rows.as_mut_ptr()),
                                Some(row_bytes.as_mut_ptr()),
                                Some(&mut total),
                            );
                            assert!(total <= u64::from(unit.size) + 256, "the unit's layout");
                            made.push((texture.clone(), *unit, *r, first, places, rows, row_bytes, to));
                            to = (to + total).next_multiple_of(512);
                        }
                    }
                    value += 1;
                    queue.signal(fence.as_raw(), value);
                    queue.submit();
                    fence.SetEventOnCompletion(value, Default::default()).unwrap();
                    assert_eq!(queue.failures(), None);

                    allocator.Reset().unwrap();
                    list.Reset(&allocator, None).unwrap();
                    for (texture, _, _, first, places, _, _, to) in &made {
                        for (i, place) in places.iter().enumerate() {
                            let mut place = *place;
                            place.Offset += to;
                            let side = |resource: &ID3D12Resource, kind, side| D3D12_TEXTURE_COPY_LOCATION {
                                pResource: std::mem::transmute_copy(resource),
                                Type: kind,
                                Anonymous: side,
                            };
                            list.CopyTextureRegion(
                                &side(&back, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place }),
                                0,
                                0,
                                0,
                                &side(
                                    texture,
                                    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                    D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: first + i as u32 },
                                ),
                                None,
                            );
                        }
                    }
                    list.Close().unwrap();
                    direct.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
                    value += 1;
                    direct.Signal(&fence, value).unwrap();
                    fence.SetEventOnCompletion(value, Default::default()).unwrap();
                    device.GetDeviceRemovedReason().unwrap();

                    for (_, unit, r, first, places, rows, row_bytes, to) in &made {
                        let cpu = unpack(&pack, unit).unwrap();
                        let mut off = 0u64;
                        for ((place, rows), row_bytes) in places.iter().zip(rows).zip(row_bytes) {
                            let f = &place.Footprint;
                            for row in 0..u64::from(*rows) * u64::from(f.Depth) {
                                let at = place.Offset + row * u64::from(f.RowPitch);
                                let got = std::slice::from_raw_parts((seen as u64 + to + at) as *const u8, *row_bytes as usize);
                                if got != &cpu[at as usize..][..*row_bytes as usize] {
                                    off += 1;
                                }
                            }
                        }
                        units += 1;
                        bytes += u64::from(unit.size);
                        if off != 0 {
                            wrong += 1;
                            if wrong <= 12 {
                                println!("wrong: {off} rows, unit {unit:?}, first {first}, {}x{}x{} mips {} format {}", r.width(), r.height(), r.depth(), r.mips(), r.format());
                            }
                        }
                    }
                    rounds += 1;
                }
                println!(
                    "queue {}: {units} units, {:.0} MB in {rounds} rounds, {wrong} wrong",
                    if plain { "for all formats" } else { "for GDeflate" },
                    bytes as f64 / 1e6
                );
                assert_eq!(wrong, 0);
            }
        }
    }
}
