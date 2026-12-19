//! The queue that reads files into textures (dstorage.h's structures).

use std::ffi::{c_char, c_void};

use windows::core::GUID;

/// A COM object of DirectStorage's, called by its functions' numbers.
pub(crate) struct Object(pub(super) *mut c_void);

// SAFETY: DirectStorage's factory, queues and files are free-threaded.
unsafe impl Send for Object {}
// SAFETY: as above.
unsafe impl Sync for Object {}

impl Object {
    /// The object's function `n`.
    ///
    /// # Safety
    /// `F` is that function's type.
    pub(super) unsafe fn f<F: Copy>(&self, n: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        // SAFETY: a COM object: its first word is its table.
        unsafe { (*self.0.cast::<*const usize>()).add(n).cast::<F>().read() }
    }
}

impl Object {
    /// The object a call answered with. A tool that stands between (Nsight
    /// Graphics 2026.4) says yes to an interface it does not know and gives
    /// none: that is a no.
    fn given(hr: i32, out: *mut c_void) -> Result<Object, i32> {
        const NO_INTERFACE: i32 = 0x8000_4002_u32 as i32;
        match (hr < 0, out.is_null()) {
            (true, _) => Err(hr),
            (false, true) => Err(NO_INTERFACE),
            (false, false) => Ok(Object(out)),
        }
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: our one reference.
        unsafe { self.f::<Release>(2)(self.0) };
    }
}

/// `DSTORAGE_REQUEST` for a file range unpacked into subresources.
#[repr(C)]
struct Request {
    format: u8,
    transform: u8,
    reserved: [u8; 6],
    /// Bit 0 the source's type (0: a file), bits 1-7 the destination's.
    kinds: u64,
    file: *mut c_void,
    offset: u64,
    packed: u64,
    resource: *mut c_void,
    first: u32,
    count: u32,
    rest: [u64; 3],
    size: u64,
    tag: u64,
    name: *const c_char,
}
const _: () = assert!(size_of::<Request>() == 104);

#[repr(C)]
struct QueueDesc {
    source: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    device: *mut c_void,
}

/// `DSTORAGE_QUEUE_DESC1` (1.4): a queue says which format it unpacks. It
/// takes requests that are not packed as well.
#[repr(C)]
struct QueueDesc1 {
    queue: QueueDesc,
    format: u8,
    /// `UsesGaclShuffleTransform`, for Zstandard only.
    shuffled: i32,
}
const _: () = assert!(size_of::<QueueDesc1>() == 40 && std::mem::offset_of!(QueueDesc1, shuffled) == 36);

/// What `IDStorageQueue2::GetCompressionSupport` says of GDeflate.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Support(u32);

impl std::fmt::Display for Support {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names =
            [(1, "the driver's own"), (2, "a compute shader"), (4, "the CPU"), (8, "compute queue"), (16, "copy queue")];
        let said: Vec<_> = names.iter().filter(|n| self.0 & n.0 != 0).map(|n| n.1).collect();
        f.write_str(&said.join(", "))
    }
}

/// A queue that reads files into textures of a device, unpacked on the card.
pub(crate) struct Queue {
    pub(super) factory: Object,
    pub(super) queue: Object,
    failed: *mut c_void,
    pub support: Support,
    /// It was made for GDeflate alone ([`Queue::declared`]).
    pub declared: bool,
}

// SAFETY: as [`Object`]; the event's handle is the queue's.
unsafe impl Send for Queue {}
// SAFETY: as above.
unsafe impl Sync for Queue {}

/// A test's wish for a queue as before 1.4.
#[cfg(test)]
pub(crate) static PLAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Bytes of each staging buffer: what one request can unpack at most, and
/// what unpacking on the card works through at once.
pub(crate) const STAGING: u32 = larp_formats::texpack::MOST;

/// Who unpacks GDeflate (`LARP_TEXTURE_PACKS_BY`): the driver's own way
/// where it has one (unset), the library's shader on the card (`shader`), or
/// the library on the CPU (`cpu`). A picture fault that goes with one of them
/// is in the unpacking. `DSTORAGE_CONFIGURATION`'s last two fields.
fn unpacker(value: Option<&str>) -> [i32; 2] {
    match value.map(str::trim) {
        Some("shader") => [1, 0],
        Some("cpu") => [1, 1],
        _ => [0, 0],
    }
}

impl Queue {
    pub(crate) fn new(device: *mut c_void) -> Result<Queue, String> {
        type Factory = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
        type Create = unsafe extern "system" fn(*mut c_void, *const QueueDesc, *const GUID, *mut *mut c_void) -> i32;
        type Staging = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        type Event = unsafe extern "system" fn(*mut c_void) -> *mut c_void;
        type Supports = unsafe extern "system" fn(*mut c_void, u8) -> u32;
        const FACTORY: GUID = GUID::from_u128(0x6924ea0c_c3cd_4826_b10a_f64f4ed927c1);
        const QUEUE: GUID = GUID::from_u128(0xcfdbd83f_9e06_4fda_8ea5_69042137f49b);
        const QUEUE2: GUID = GUID::from_u128(0xb1c9d643_3a49_44a2_b46f_653649470d18);
        let library = super::library()?;
        let check = |hr: i32, what: &str| if hr < 0 { Err(format!("{what}: {hr:#010x}")) } else { Ok(()) };
        let mut out = std::ptr::null_mut();
        // SAFETY: dstorage.h's functions and structures.
        unsafe {
            // `DSTORAGE_CONFIGURATION`: no telemetry, the rest as the
            // library has it, but for who unpacks ([`unpacker`]).
            let [no_driver, no_card] = unpacker(std::env::var("LARP_TEXTURE_PACKS_BY").ok().as_deref());
            let configuration: [i32; 7] = [0, 0, 0, 0, 1, no_driver, no_card];
            // (Taken before the first factory only, and that one is all
            // queues'.)
            static ONCE: std::sync::OnceLock<[i32; 2]> = std::sync::OnceLock::new();
            let configure = || (library.configure)(configuration.as_ptr().cast());
            let factory = || -> Result<Object, String> {
                let mut out = std::ptr::null_mut();
                check(std::mem::transmute::<usize, Factory>(library.factory)(&FACTORY, &mut out), "factory")?;
                Ok(Object(out))
            };
            let mut first = None;
            let [configured, staged] = *ONCE.get_or_init(|| {
                let configured = configure();
                first = factory().ok();
                [configured, first.as_ref().map_or(-1, |f| f.f::<Staging>(7)(f.0, STAGING))]
            });
            check(configured, "configuration")?;
            check(staged, "staging buffer")?;
            let factory = match first {
                Some(f) => f,
                None => factory()?,
            };
            let desc = QueueDesc { source: 0, capacity: 0x2000, priority: 0, name: c"textures".as_ptr(), device };
            let (queue, declared) = match Self::declared(&factory, desc) {
                Ok(queue) => (queue, true),
                Err(desc) => {
                    check(factory.f::<Create>(3)(factory.0, &desc, &QUEUE, &mut out), "queue")?;
                    (Object(out), false)
                }
            };
            let failed = queue.f::<Event>(9)(queue.0);
            let mut support = Support(0);
            out = std::ptr::null_mut();
            let hr = queue.f::<Query>(0)(queue.0, &QUEUE2, &mut out);
            if let Ok(queue2) = Object::given(hr, out) {
                support = Support(queue2.f::<Supports>(13)(queue2.0, 1));
            }
            Ok(Queue { factory, queue, failed, support, declared })
        }
    }

    /// A queue that says it unpacks GDeflate, as 1.4 asks for: a queue for a
    /// format. An earlier runtime has no such call and gets `desc` back.
    fn declared(factory: &Object, queue: QueueDesc) -> Result<Object, QueueDesc> {
        type Query = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
        type Create1 = unsafe extern "system" fn(*mut c_void, *const QueueDesc1, *const GUID, *mut *mut c_void) -> i32;
        const FACTORY1: GUID = GUID::from_u128(0x1e0da17e_b6d9_4c17_91b0_e57ae9bda12e);
        const QUEUE: GUID = GUID::from_u128(0xcfdbd83f_9e06_4fda_8ea5_69042137f49b);
        #[cfg(test)]
        if PLAIN.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(queue);
        }
        let mut out = std::ptr::null_mut();
        // SAFETY: dstorage.h's functions and structures.
        unsafe {
            let hr = factory.f::<Query>(0)(factory.0, &FACTORY1, &mut out);
            let Ok(factory1) = Object::given(hr, out) else { return Err(queue) };
            out = std::ptr::null_mut();
            let desc = QueueDesc1 { queue, format: super::GDEFLATE, shuffled: 0 };
            let hr = factory1.f::<Create1>(8)(factory1.0, &desc, &QUEUE, &mut out);
            Object::given(hr, out).map_err(|hr| {
                tracing::warn!("DirectStorage: no queue for GDeflate alone ({hr:#010x}), one for every format instead");
                desc.queue
            })
        }
    }

    pub(crate) fn open(&self, path: &std::path::Path) -> Result<Object, String> {
        use std::os::windows::ffi::OsStrExt;
        type Open = unsafe extern "system" fn(*mut c_void, *const u16, *const GUID, *mut *mut c_void) -> i32;
        const FILE: GUID = GUID::from_u128(0x5de95e7b_955a_4868_a73c_243b29f4b8da);
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut out = std::ptr::null_mut();
        // SAFETY: a terminated path and an output.
        let hr = unsafe { self.factory.f::<Open>(4)(self.factory.0, wide.as_ptr(), &FILE, &mut out) };
        if hr < 0 { Err(format!("{}: {hr:#010x}", path.display())) } else { Ok(Object(out)) }
    }

    /// Reads the GDeflate stream at `offset` of `file` into `count`
    /// subresources of `resource` from `first` on, which are in the COMMON
    /// state and stay unused until the signal after it. Blocks while the
    /// queue is full.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn read(
        &self,
        file: &Object,
        offset: u64,
        packed: u32,
        size: u32,
        resource: *mut c_void,
        first: u32,
        count: u32,
    ) {
        type Enqueue = unsafe extern "system" fn(*mut c_void, *const Request);
        const SUBRESOURCES_RANGE: u64 = 5;
        let request = Request {
            format: super::GDEFLATE,
            transform: 0,
            reserved: [0; 6],
            kinds: SUBRESOURCES_RANGE << 1,
            file: file.0,
            offset,
            packed: u64::from(packed),
            resource,
            first,
            count,
            rest: [0; 3],
            size: u64::from(size),
            tag: 0,
            name: std::ptr::null(),
        };
        // SAFETY: the queue copies the request; the caller keeps the file
        // and the resource until the signal.
        unsafe { self.queue.f::<Enqueue>(3)(self.queue.0, &request) }
    }

    /// Enqueues `len` bytes at `offset` of `file`, as they are, to `to`.
    pub(super) fn read_memory(&self, file: &Object, offset: u64, len: u32, to: *mut u8) {
        type Enqueue = unsafe extern "system" fn(*mut c_void, *const Request);
        let request = Request {
            format: 0,
            transform: 0,
            reserved: [0; 6],
            kinds: 0,
            file: file.0,
            offset,
            packed: u64::from(len),
            resource: to.cast(),
            first: len,
            count: 0,
            rest: [0; 3],
            size: u64::from(len),
            tag: 0,
            name: std::ptr::null(),
        };
        // SAFETY: the queue copies the request; the caller keeps the file
        // and the memory until what follows it is done.
        unsafe { self.queue.f::<Enqueue>(3)(self.queue.0, &request) }
    }

    /// Signals `fence` with `value` once everything enqueued before is done.
    pub(crate) fn signal(&self, fence: *mut c_void, value: u64) {
        type Signal = unsafe extern "system" fn(*mut c_void, *mut c_void, u64);
        // SAFETY: a live fence.
        unsafe { self.queue.f::<Signal>(5)(self.queue.0, fence, value) }
    }

    /// Starts what was enqueued.
    pub(crate) fn submit(&self) {
        type Submit = unsafe extern "system" fn(*mut c_void);
        // SAFETY: the queue.
        unsafe { self.queue.f::<Submit>(6)(self.queue.0) }
    }

    /// Requests that failed since the last ask, and the first one's error.
    pub(crate) fn failures(&self) -> Option<(u32, i32)> {
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        type Retrieve = unsafe extern "system" fn(*mut c_void, *mut u64);
        // SAFETY: the queue's event; a record is far smaller than the room.
        unsafe {
            if WaitForSingleObject(self.failed, 0) != 0 {
                return None;
            }
            let mut record = [0u64; 256];
            self.queue.f::<Retrieve>(10)(self.queue.0, record.as_mut_ptr());
            Some((record[0] as u32, record[1] as i32))
        }
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use std::os::windows::fs::FileExt;
    use std::time::Instant;

    /// `LARP_DIRECTSTORAGE=<folder> LARP_BENCH_FILE=<big file> cargo test ... -- --ignored --nocapture reads_into_memory`
    #[test]
    #[ignore = "measures a drive"]
    fn reads_into_memory() {
        let path = std::path::PathBuf::from(std::env::var_os("LARP_BENCH_FILE").unwrap());
        let queue = Queue::new(std::ptr::null_mut()).unwrap();
        let ds = queue.open(&path).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let mut seed = 0x9E37_79B9_97F4_A7C1u64 ^ std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        // SAFETY: an event of ours.
        let event = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        for size in [8u64 << 10, 32 << 10, 80 << 10, 256 << 10, 1 << 20] {
            let n = ((256u64 << 20) / size).min(6000) as usize;
            let mut out = vec![1u8; n * size as usize];
            let mut sums = [[0.0f64; 2]; 3];
            for round in 0..9 {
                let at: Vec<u64> = (0..n).map(|_| next() % (len - size) / 2048 * 2048).collect();
                let way = [0, 1, 2, 2, 1, 0, 1, 0, 2][round];
                let cpu = || {
                    let mut t: [windows_sys::Win32::Foundation::FILETIME; 4] = unsafe { std::mem::zeroed() };
                    let [a, b, c, d] = &mut t;
                    // SAFETY: room for the four times.
                    unsafe { windows_sys::Win32::System::Threading::GetProcessTimes(windows_sys::Win32::System::Threading::GetCurrentProcess(), a, b, c, d) };
                    t[2..].iter().map(|t| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e4).sum::<f64>()
                };
                let (began, spent) = (Instant::now(), cpu());
                if way != 1 {
                    let blocking = way == 2;
                    let each = std::sync::atomic::AtomicUsize::new(0);
                    let to = out.as_mut_ptr() as usize;
                    std::thread::scope(|s| {
                        for _ in 0..8 {
                            let (queue, ds, each, at, path) = (&queue, &ds, &each, &at, &path);
                            s.spawn(move || {
                                let file = std::fs::File::open(&path).unwrap();
                                // SAFETY: an event of this thread's.
                                let mine = unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
                                loop {
                                let i = each.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&at) = at.get(i) else { break };
                                // SAFETY: each read has its own part.
                                let part = unsafe { std::slice::from_raw_parts_mut((to + i * size as usize) as *mut u8, size as usize) };
                                if blocking {
                                    type Enqueue = unsafe extern "system" fn(*mut c_void, *const Request);
                                    type SetEvent = unsafe extern "system" fn(*mut c_void, *mut c_void);
                                    let request = Request { format: 0, transform: 0, reserved: [0; 6], kinds: 0, file: ds.0, offset: at, packed: size, resource: part.as_mut_ptr().cast(), first: size as u32, count: 0, rest: [0; 3], size, tag: 0, name: std::ptr::null() };
                                    // SAFETY: as below; waited for here.
                                    unsafe {
                                        queue.queue.f::<Enqueue>(3)(queue.queue.0, &request);
                                        queue.queue.f::<SetEvent>(12)(queue.queue.0, mine);
                                        queue.submit();
                                        windows_sys::Win32::System::Threading::WaitForSingleObject(mine, 60_000);
                                    }
                                } else {
                                    assert_eq!(file.seek_read(part, at).unwrap(), size as usize);
                                }
                                }
                            });
                        }
                    });
                } else {
                    type Enqueue = unsafe extern "system" fn(*mut c_void, *const Request);
                    type SetEvent = unsafe extern "system" fn(*mut c_void, *mut c_void);
                    for (i, &offset) in at.iter().enumerate() {
                        let request = Request {
                            format: 0,
                            transform: 0,
                            reserved: [0; 6],
                            kinds: 0,
                            file: ds.0,
                            offset,
                            packed: size,
                            // SAFETY: inside the buffer.
                            resource: unsafe { out.as_mut_ptr().add(i * size as usize) }.cast(),
                            first: size as u32,
                            count: 0,
                            rest: [0; 3],
                            size,
                            tag: 0,
                            name: std::ptr::null(),
                        };
                        // SAFETY: file and buffer live until the event.
                        unsafe { queue.queue.f::<Enqueue>(3)(queue.queue.0, &request) };
                    }
                    // SAFETY: `IDStorageQueue1::EnqueueSetEvent`.
                    unsafe { queue.queue.f::<SetEvent>(12)(queue.queue.0, event) };
                    queue.submit();
                    // SAFETY: our event.
                    unsafe { windows_sys::Win32::System::Threading::WaitForSingleObject(event, 60_000) };
                    assert!(queue.failures().is_none());
                }
                sums[way][0] += began.elapsed().as_secs_f64();
                sums[way][1] += cpu() - spent;
                if way == 1 {
                    let mut check = vec![0u8; size as usize];
                    for i in [0, n / 2, n - 1] {
                        file.seek_read(&mut check, at[i]).unwrap();
                        assert!(out[i * size as usize..][..size as usize] == check[..], "read {i} differs");
                    }
                }
            }
            let mb = 3.0 * n as f64 * size as f64 / 1e6;
            let f = |s: [f64; 2]| format!("{:6.0} MB/s {:6.2} CPU ms per 100 MB", mb / s[0], s[1] / mb * 100.0);
            println!("{:5} KiB: threads {} | DirectStorage at once {} | one a thread {}", size >> 10, f(sums[0]), f(sums[1]), f(sums[2]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_driver_unpacks_unless_another_is_named() {
        assert_eq!([unpacker(None), unpacker(Some("driver"))], [[0, 0]; 2]);
        assert_eq!(unpacker(Some("shader")), [1, 0]);
        assert_eq!(unpacker(Some(" cpu ")), [1, 1]);
    }
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::core::Interface;

    #[test]
    fn a_yes_without_an_object_is_a_no() {
        let none = std::ptr::null_mut();
        assert_eq!(Object::given(0, none).err(), Some(0x8000_4002_u32 as i32));
        assert_eq!(Object::given(-5, none).err(), Some(-5));
        let mut word = 0u64;
        let object = Object::given(0, (&raw mut word).cast()).ok().unwrap();
        assert_eq!(object.0, (&raw mut word).cast());
        // (No COM object: not to be released.)
        std::mem::forget(object);
    }

    /// `LARP_DIRECTSTORAGE=<folder> cargo test ... -- --ignored a_packed_texture`
    #[test]
    #[ignore = "requires DirectStorage 1.4 and a D3D12 device"]
    fn a_packed_texture_lands_through_a_queue_for_its_format() {
        const SIDE: u32 = 512;
        const ROW: u32 = SIDE * 4;
        const SIZE: usize = (ROW * SIDE) as usize;
        // Two textures' bytes, each packed on its own, one behind the other in a file.
        let images: [Vec<u8>; 2] =
            [7u32, 13].map(|k| (0..SIZE as u32).map(|i| ((i / 64).wrapping_mul(k) ^ (i % 251)) as u8).collect());
        let mut packed = Vec::new();
        let mut at = Vec::new();
        for image in &images {
            let begin = packed.len();
            let len = super::super::Codec::new().unwrap().compress(image, &mut packed).unwrap();
            at.push((begin as u64, len as u32));
        }
        assert!(packed.len() < 2 * SIZE, "it is packed");
        let path = std::env::temp_dir().join(format!("larp-dstorage-{}.bin", std::process::id()));
        std::fs::write(&path, &packed).unwrap();

        // SAFETY: every object lives until the fences have passed.
        unsafe {
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let queue = Queue::new(device.as_raw()).unwrap();
            println!("declared {}, unpacked by {}", queue.declared, queue.support);
            assert!(queue.declared, "1.4 makes a queue for a format");
            let file = queue.open(&path).unwrap();
            let make = |heap, desc: &D3D12_RESOURCE_DESC, state| {
                let mut out: Option<ID3D12Resource> = None;
                let heap = D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() };
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut out).unwrap();
                out.unwrap()
            };
            let texture = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: u64::from(SIDE),
                Height: SIDE,
                DepthOrArraySize: 2,
                MipLevels: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            let mut places = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); 2];
            let mut total = 0;
            device.GetCopyableFootprints(&texture, 0, 2, 0, Some(places.as_mut_ptr()), None, None, Some(&mut total));
            assert_eq!(places[0].Footprint.RowPitch, ROW);
            let to = make(D3D12_HEAP_TYPE_DEFAULT, &texture, D3D12_RESOURCE_STATE_COMMON);
            let buffer = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: total,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            };
            let back = make(D3D12_HEAP_TYPE_READBACK, &buffer, D3D12_RESOURCE_STATE_COPY_DEST);

            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            for (i, &(offset, len)) in at.iter().enumerate() {
                queue.read(&file, offset, len, SIZE as u32, to.as_raw(), i as u32, 1);
            }
            queue.signal(fence.as_raw(), 1);
            queue.submit();
            fence.SetEventOnCompletion(1, Default::default()).unwrap();
            assert_eq!(queue.failures(), None);

            let direct: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() })
                .unwrap();
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
            for (i, &place) in places.iter().enumerate() {
                let place_of = |resource: &ID3D12Resource, kind, side| D3D12_TEXTURE_COPY_LOCATION {
                    pResource: std::mem::transmute_copy(resource),
                    Type: kind,
                    Anonymous: side,
                };
                list.CopyTextureRegion(
                    &place_of(&back, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: place }),
                    0,
                    0,
                    0,
                    &place_of(&to, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: i as u32 }),
                    None,
                );
            }
            list.Close().unwrap();
            direct.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
            direct.Signal(&fence, 2).unwrap();
            fence.SetEventOnCompletion(2, Default::default()).unwrap();
            let mut seen = std::ptr::null_mut();
            back.Map(0, None, Some(&mut seen)).unwrap();
            for (image, place) in images.iter().zip(&places) {
                let got = std::slice::from_raw_parts(seen.cast::<u8>().add(place.Offset as usize), SIZE);
                assert!(got == &image[..], "the texture's bytes are the packed ones");
            }
            device.GetDeviceRemovedReason().unwrap();
        }
        let _ = std::fs::remove_file(&path);
    }
}
