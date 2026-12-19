//! Microsoft's DirectStorage for PC (`dstorage.dll`, `dstoragecore.dll`),
//! loaded from the program's folder or `LARP_DIRECTSTORAGE`. Not linked:
//! without it everything goes the old way. They are loaded as they are found,
//! with no check of signature or version: name only a folder you trust.

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::core::GUID;

pub mod ahead;
mod queue;
pub(crate) use queue::{Object, Queue, STAGING};
#[cfg(test)]
pub(crate) use queue::PLAIN;

/// `DSTORAGE_COMPRESSION_FORMAT_GDEFLATE`.
const GDEFLATE: u8 = 1;

type Create = unsafe extern "system" fn(u8, u32, *const GUID, *mut *mut c_void) -> i32;

struct Library {
    create_codec: Create,
    configure: Configure,
    /// `DStorageGetFactory`.
    factory: usize,
}

type Configure = unsafe extern "system" fn(*const c_void) -> i32;

fn folder() -> Option<std::path::PathBuf> {
    match std::env::var_os("LARP_DIRECTSTORAGE") {
        Some(dir) => Some(dir.into()),
        None => Some(std::env::current_exe().ok()?.parent()?.to_owned()),
    }
}

fn load() -> Result<Library, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let dir = folder().ok_or("no folder to look in")?;
    let mut module = std::ptr::null_mut();
    // The second loads the first by its name alone.
    for name in ["dstoragecore.dll", "dstorage.dll"] {
        let path = std::path::absolute(dir.join(name)).map_err(|e| e.to_string())?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: a terminated path.
        module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!("{}: {}", path.display(), std::io::Error::last_os_error()));
        }
    }
    // SAFETY: the loaded module; the function's type is dstorage.h's.
    unsafe {
        let f = |name: &std::ffi::CStr| {
            GetProcAddress(module, name.as_ptr().cast())
                .map(|f| f as usize)
                .ok_or_else(|| format!("no {}", name.to_string_lossy()))
        };
        Ok(Library {
            create_codec: std::mem::transmute::<usize, Create>(f(c"DStorageCreateCompressionCodec")?),
            configure: std::mem::transmute::<usize, Configure>(f(c"DStorageSetConfiguration")?),
            factory: f(c"DStorageGetFactory")?,
        })
    }
}

fn library() -> Result<&'static Library, String> {
    static LIBRARY: OnceLock<Result<Library, String>> = OnceLock::new();
    LIBRARY.get_or_init(load).as_ref().map_err(Clone::clone)
}

/// `IDStorageCompressionCodec` for GDeflate, for one thread.
pub struct Codec(*mut c_void);

impl Codec {
    pub fn new() -> Result<Codec, String> {
        const IID: GUID = GUID::from_u128(0x84ef5121_9b43_4d03_b5c1_cc34606b262d);
        let mut out = std::ptr::null_mut();
        // SAFETY: the function of these arguments.
        let hr = unsafe { (library()?.create_codec)(GDEFLATE, 1, &IID, &mut out) };
        if hr < 0 || out.is_null() { Err(format!("no GDeflate codec: {hr:#010x}")) } else { Ok(Codec(out)) }
    }

    /// The object's function `n`.
    ///
    /// # Safety
    /// `F` is that function's type.
    unsafe fn f<F: Copy>(&self, n: usize) -> F {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        // SAFETY: a COM object: its first word is its table.
        unsafe { (*self.0.cast::<*const usize>()).add(n).cast::<F>().read() }
    }

    /// Appends `source` packed to `out`, at the fastest level.
    pub fn compress(&self, source: &[u8], out: &mut Vec<u8>) -> Result<usize, i32> {
        type Compress = unsafe extern "system" fn(*mut c_void, *const u8, usize, i32, *mut u8, usize, *mut usize) -> i32;
        type Bound = unsafe extern "system" fn(*mut c_void, usize) -> usize;
        const FASTEST: i32 = -1;
        // SAFETY: the table of dstorage.h; `out` has the room it is given.
        unsafe {
            let room = self.f::<Bound>(5)(self.0, source.len());
            out.reserve(room);
            let mut len = 0;
            let to = out.as_mut_ptr().add(out.len());
            let hr = self.f::<Compress>(3)(self.0, source.as_ptr(), source.len(), FASTEST, to, room, &mut len);
            if hr < 0 || len > room {
                return Err(hr);
            }
            out.set_len(out.len() + len);
            Ok(len)
        }
    }

    /// Unpacks `source` into `out`; the bytes written.
    pub fn decompress(&self, source: &[u8], out: &mut [u8]) -> Result<usize, i32> {
        type Decompress = unsafe extern "system" fn(*mut c_void, *const u8, usize, *mut u8, usize, *mut usize) -> i32;
        let mut len = 0;
        // SAFETY: as above.
        let hr = unsafe {
            self.f::<Decompress>(4)(self.0, source.as_ptr(), source.len(), out.as_mut_ptr(), out.len(), &mut len)
        };
        if hr < 0 { Err(hr) } else { Ok(len) }
    }
}

impl Drop for Codec {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: our one reference.
        unsafe { self.f::<Release>(2)(self.0) };
    }
}

/// Whether D3D12 places the levels of every description as
/// [`larp_formats::texpack::places`] does: how many were asked about.
pub fn check_places(records: impl Iterator<Item = larp_formats::ttpf::Record>) -> Result<usize, String> {
    use larp_formats::texture::Dimension;
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: the default adapter.
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_12_0, &mut device) }.map_err(|e| format!("no device: {e}"))?;
    let device = device.ok_or("no device")?;
    let mut seen = std::collections::HashSet::new();
    for r in records {
        if !seen.insert((r.words[0], r.words[1] & 0x7F_FFFF)) {
            continue;
        }
        let volume = r.dimension() == Dimension::Tex3d;
        let block = larp_formats::texture::format(r.format()).ok_or("a format with no layout")?.block;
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
        for entry in 0..r.entries() {
            let levels = r.levels_of(entry);
            let (mine, size) = larp_formats::texpack::places(&r, levels.clone()).ok_or("a format with no places")?;
            let mut at = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); levels.len()];
            let (mut rows, mut bytes, mut total) = (vec![0u32; levels.len()], vec![0u64; levels.len()], 0u64);
            // SAFETY: outputs for that many subresources.
            unsafe {
                device.GetCopyableFootprints(
                    &desc,
                    levels.start,
                    levels.len() as u32,
                    0,
                    Some(at.as_mut_ptr()),
                    Some(rows.as_mut_ptr()),
                    Some(bytes.as_mut_ptr()),
                    Some(&mut total),
                );
            }
            let same = total == size
                && mine.iter().enumerate().all(|(i, m)| {
                    let f = &at[i];
                    (m.offset, m.row_pitch, m.depth, m.rows, u64::from(m.row_bytes))
                        == (f.Offset, f.Footprint.RowPitch, f.Footprint.Depth, rows[i], bytes[i])
                });
            if !same {
                return Err(format!("D3D12 places {r:x?} levels {levels:?} as {at:?} ({total}), not {mine:?} ({size})"));
            }
        }
    }
    Ok(seen.len())
}

/// The packing of the title's textures at the startup (`larp_hle`
/// `texpack`), as the pipelines' progress shows it and waits for it.
pub mod packing {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

    static ACTIVE: AtomicBool = AtomicBool::new(false);
    static DONE: AtomicU64 = AtomicU64::new(0);
    static OF: AtomicU64 = AtomicU64::new(0);

    pub fn begin(of: u64) {
        DONE.store(0, Relaxed);
        OF.store(of, Relaxed);
        ACTIVE.store(true, Relaxed);
    }
    pub fn add(bytes: u64) {
        DONE.fetch_add(bytes, Relaxed);
    }
    pub fn end() {
        ACTIVE.store(false, Relaxed);
    }
    pub fn active() -> bool {
        ACTIVE.load(Relaxed)
    }
    /// Megabytes of the archives done, and of all to do.
    pub(crate) fn progress() -> Option<(u64, u64)> {
        active().then(|| (DONE.load(Relaxed) / 1_000_000, OF.load(Relaxed) / 1_000_000))
    }
}
