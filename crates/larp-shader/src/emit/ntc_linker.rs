//! In-process DXC library linker for the experimental NTC path.
#![allow(dead_code)]

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows::core::{GUID, HRESULT, Interface, PCWSTR};
use windows::Win32::Graphics::Direct3D::Dxc::{IDxcBlob, IDxcLinker, IDxcUtils, CLSID_DxcLinker, CLSID_DxcUtils, DXC_CP_ACP};
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type Create = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

/// The helper bytes used for linking and their cache identity. The compiler
/// files must be checked again before they are loaded to prevent a changed
/// compiler from producing a shader under the old cache key.
pub(crate) struct Runtime {
    pub(crate) compiler: PathBuf,
    pub(crate) helper: Vec<u8>,
    pub(crate) version: Vec<u8>,
    key: [u8; 32],
    compiler_digest: blake3::Hash,
    validator_digest: Option<blake3::Hash>,
}

fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size == 0 || size > max { return Err(format!("invalid file size: {}", path.display())); }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 != size { return Err(format!("file changed while reading: {}", path.display())); }
    Ok(bytes)
}

impl Runtime {
    pub(crate) fn load(compiler: PathBuf, helper_path: PathBuf) -> Result<Self, String> {
        let helper = read_bounded(&helper_path, 64 * 1024 * 1024)?;
        let version = library_version(&helper)?;
        let compiler_bytes = read_bounded(&compiler, 256 * 1024 * 1024)?;
        let validator = compiler.with_file_name("dxil.dll");
        // A missing companion is distinct from every actual DLL. DXC may use
        // an installed validator when the adjacent file is absent.
        let validator_bytes = if validator.exists() { Some(read_bounded(&validator, 256 * 1024 * 1024)?) } else { None };
        let mut hash = blake3::Hasher::new();
        hash.update(b"vodka-ntc-dxil-link-v1\0");
        for bytes in [&helper[..], &compiler_bytes] {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
        let compiler_digest = blake3::hash(&compiler_bytes);
        let validator_digest = validator_bytes.as_deref().map(blake3::hash);
        if let Some(bytes) = validator_bytes {
            hash.update(&[1]);
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(&bytes);
        } else { hash.update(&[0]); }
        Ok(Self { compiler, helper, version, key: *hash.finalize().as_bytes(), compiler_digest, validator_digest })
    }

    /// Refuse changed compiler files; callers must not cache a fallback under
    /// this runtime's NTC key when this returns an error.
    pub(crate) fn checked_linker(&self) -> Result<Linker, String> {
        let check = || -> Result<(), String> {
            if blake3::hash(&read_bounded(&self.compiler, 256 * 1024 * 1024)?) != self.compiler_digest {
                return Err("DXC changed after the NTC cache key was established".into());
            }
            let validator = self.compiler.with_file_name("dxil.dll");
            let current = if validator.exists() { Some(blake3::hash(&read_bounded(&validator, 256 * 1024 * 1024)?)) } else { None };
            if current != self.validator_digest { return Err("DXIL validator changed after the NTC cache key was established".into()); }
            Ok(())
        };
        check()?;
        let linker = Linker::load(&self.compiler)?;
        check()?;
        Ok(linker)
    }

    /// Each translation worker owns its DXC instance; it is checked once
    /// against the process's immutable runtime configuration, then reused.
    pub(crate) fn link(&self, shader: &[u8], profile: &str) -> Result<Vec<u8>, String> {
        // NTC inference can produce very large shaders. Do not let multiple
        // workers expand and link them at the same time.
        static LINK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LINK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        thread_local! {
            static LINKER: std::cell::RefCell<Option<([u8; 32], Linker)>> = const { std::cell::RefCell::new(None) };
        }
        LINKER.with_borrow_mut(|slot| {
            if slot.as_ref().is_none_or(|(key, _)| key != &self.key) { *slot = Some((self.key, self.checked_linker()?)); }
            slot.as_ref().unwrap().1.link(shader, &self.helper, profile)
        })
    }
}

// NTC translation is an explicit per-thread variant. Normal startup and
// pipeline warmup never enter this scope, even when NTC is enabled.
thread_local! {
    static VARIANT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static EXCLUSIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn with_ntc_variant<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool, bool);
    impl Drop for Reset {
        fn drop(&mut self) { VARIANT.with(|v| v.set(self.0)); EXCLUSIVE.with(|v| v.set(self.1)); }
    }
    let previous = VARIANT.with(|v| v.replace(true));
    let prior_coverage = EXCLUSIVE.with(|v| v.replace(true));
    let _reset = Reset(previous, prior_coverage);
    f()
}
pub(crate) fn needs_native_texture() { EXCLUSIVE.with(|v| v.set(false)); }
pub fn ntc_exclusive_coverage() -> bool { VARIANT.with(|v| v.get()) && EXCLUSIVE.with(|v| v.get()) }

pub(crate) fn runtime() -> Option<&'static Runtime> {
    if !VARIANT.with(|v| v.get()) { return None; }
    static CONFIG: OnceLock<Option<Runtime>> = OnceLock::new();
    CONFIG.get_or_init(|| {
        if std::env::var("VODKA_NTC_LINK_SHADERS").as_deref() != Ok("1") { return None; }
        let Some(compiler) = std::env::var_os("VODKA_NTC_DXC_DLL") else { return None };
        let Some(helper) = std::env::var_os("VODKA_NTC_HELPER_DXIL") else { return None };
        match Runtime::load(compiler.into(), helper.into()) {
            Ok(runtime) => Some(runtime),
            Err(error) => { tracing::warn!(%error, "NTC shader linker unavailable"); None }
        }
    }).as_ref()
}

pub fn cache_key() -> Option<[u8; 32]> { runtime().map(|runtime| runtime.key) }

struct Module(windows_sys::Win32::Foundation::HMODULE);
impl Drop for Module { fn drop(&mut self) { unsafe { FreeLibrary(self.0) }; } }

pub(crate) struct Linker {
    utils: IDxcUtils,
    create: Create,
    // Must outlive every COM object whose methods reside in this library.
    _module: Module,
}

unsafe fn create<T: Interface>(f: Create, class: &GUID) -> Result<T, String> {
    let mut out = std::ptr::null_mut();
    unsafe { f(class, &T::IID, &mut out) }.ok().map_err(|e| e.to_string())?;
    if out.is_null() { return Err("DXC returned a null COM object".into()); }
    Ok(unsafe { T::from_raw(out) })
}

impl Linker {
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let raw = unsafe { LoadLibraryW(wide.as_ptr()) };
        if raw.is_null() { return Err(format!("could not load {}", path.display())); }
        let module = Module(raw);
        let proc = unsafe { GetProcAddress(raw, c"DxcCreateInstance".as_ptr().cast()) }
            .ok_or("dxcompiler.dll has no DxcCreateInstance")?;
        let f: Create = unsafe { std::mem::transmute(proc) };
        let utils = unsafe { create::<IDxcUtils>(f, &CLSID_DxcUtils) }?;
        Ok(Self { utils, create: f, _module: module })
    }

    /// Link a generated DXIL library and the compiled NTC helper into a
    /// single shader. A fresh linker isolates registrations per invocation.
    pub(crate) fn link(&self, shader: &[u8], helper: &[u8], profile: &str) -> Result<Vec<u8>, String> {
        if !matches!(profile, "ps_6_6" | "cs_6_6" | "vs_6_6") { return Err("unsupported DXC profile".into()); }
        if shader.len() > 1024 * 1024 || helper.len() > 2 * 1024 * 1024 {
            return Err("NTC shader library exceeds the experimental size limit".into());
        }
        let blob = |bytes: &[u8]| -> Result<IDxcBlob, String> {
            let size: u32 = bytes.len().try_into().map_err(|_| "DXIL library too large")?;
            let encoded = unsafe { self.utils.CreateBlob(bytes.as_ptr().cast(), size, DXC_CP_ACP) }.map_err(|e| e.to_string())?;
            encoded.cast().map_err(|e| format!("DXC blob: {e}"))
        };
        unsafe {
            let linker: IDxcLinker = create(self.create, &CLSID_DxcLinker)?;
            let shader_blob = blob(shader)?;
            let helper_blob = blob(helper)?;
            let a: Vec<u16> = "vodka".encode_utf16().chain(Some(0)).collect();
            let b: Vec<u16> = "ntc".encode_utf16().chain(Some(0)).collect();
            let entry: Vec<u16> = "main".encode_utf16().chain(Some(0)).collect();
            let target: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
            linker.RegisterLibrary(PCWSTR(a.as_ptr()), &shader_blob).map_err(|e| format!("register shader: {e}"))?;
            linker.RegisterLibrary(PCWSTR(b.as_ptr()), &helper_blob).map_err(|e| format!("register NTC helper: {e}"))?;
            let result = linker.Link(PCWSTR(entry.as_ptr()), PCWSTR(target.as_ptr()), &[PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())], None)
                .map_err(|e| format!("DXC link: {e}"))?;
            if let Err(status) = result.GetStatus().map_err(|e| e.to_string())?.ok() {
                let detail = result.GetErrorBuffer().ok().map(|b| {
                    let bytes = std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize());
                    String::from_utf8_lossy(bytes).into_owned()
                }).unwrap_or_else(|| status.to_string());
                return Err(format!("DXC linker rejected shader: {detail}"));
            }
            let output = result.GetResult().map_err(|e| e.to_string())?;
            Ok(std::slice::from_raw_parts(output.GetBufferPointer().cast::<u8>(), output.GetBufferSize()).to_vec())
        }
    }
}

/// Extract the compiler version part to attach to generated libraries. DXC
/// rejects linking libraries made by different compiler versions.
pub(crate) fn library_version(data: &[u8]) -> Result<Vec<u8>, String> {
    let read = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
    };
    if data.get(..4) != Some(b"DXBC") { return Err("NTC helper is not a DXIL container".into()); }
    let total = read(24).ok_or("truncated DXIL header")?;
    let count = read(28).ok_or("truncated DXIL header")?;
    if total != data.len() || count > 1024 || 32usize.checked_add(count * 4).is_none_or(|n| n > data.len()) {
        return Err("invalid DXIL container header".into());
    }
    let mut version = None;
    for i in 0..count {
        let at = read(32 + 4 * i).ok_or("missing DXIL part offset")?;
        let end = at.checked_add(8).ok_or("DXIL part overflow")?;
        let tag = data.get(at..at.checked_add(4).ok_or("DXIL part overflow")?).ok_or("truncated DXIL part")?;
        let len = read(at + 4).ok_or("truncated DXIL part")?;
        let bytes = data.get(end..end.checked_add(len).ok_or("DXIL part overflow")?).ok_or("truncated DXIL part")?;
        if tag == b"VERS" {
            if version.replace(bytes.to_vec()).is_some() { return Err("multiple DXC versions".into()); }
        }
    }
    version.ok_or_else(|| "DXIL helper has no compiler version".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ntc_variant_scope_restores_thread_state() {
        assert!(!VARIANT.with(|v| v.get()));
        with_ntc_variant(|| {
            assert!(VARIANT.with(|v| v.get()));
            with_ntc_variant(|| assert!(VARIANT.with(|v| v.get())));
            assert!(VARIANT.with(|v| v.get()));
        });
        assert!(!VARIANT.with(|v| v.get()));
    }
    #[test]
    fn version_parser_rejects_truncation_and_duplicate_parts() {
        assert!(library_version(b"DXBC").is_err());
        let good = crate::emit::container::build(&[(b"VERS", &[1, 2, 3, 4])]);
        assert_eq!(library_version(&good).unwrap(), [1, 2, 3, 4]);
        let duplicate = crate::emit::container::build(&[(b"VERS", &[1]), (b"VERS", &[2])]);
        assert!(library_version(&duplicate).is_err());
        assert!(library_version(&good[..good.len() - 1]).is_err());
    }

    #[test]
    fn runtime_key_tracks_helper_compiler_and_validator_contents() {
        let dir = std::env::temp_dir().join(format!("vodka-ntc-link-key-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let compiler = dir.join("dxcompiler.dll");
        let validator = dir.join("dxil.dll");
        let helper = dir.join("helper.dxil");
        std::fs::write(&compiler, b"compiler a").unwrap();
        std::fs::write(&helper, crate::emit::container::build(&[(b"VERS", &[1, 2, 3, 4])])).unwrap();
        let a = Runtime::load(compiler.clone(), helper.clone()).unwrap();
        assert_eq!(a.version, [1, 2, 3, 4]);
        std::fs::write(&compiler, b"compiler b").unwrap();
        assert!(a.checked_linker().err().unwrap().contains("changed after"));
        let b = Runtime::load(compiler.clone(), helper.clone()).unwrap();
        assert_ne!(a.key, b.key);
        std::fs::write(&validator, b"validator").unwrap();
        assert!(b.checked_linker().err().unwrap().contains("validator changed"));
        let c = Runtime::load(compiler.clone(), helper.clone()).unwrap();
        assert_ne!(b.key, c.key);
        std::fs::write(&helper, crate::emit::container::build(&[(b"VERS", &[1, 2, 3, 5])])).unwrap();
        let d = Runtime::load(compiler, helper).unwrap();
        assert_ne!(c.key, d.key);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
