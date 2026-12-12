//! NGX Feature 18 (`DLSS-NR`) through the driver's NGX core.
//!
//! VODKA does not load `nvngx_dlssnr.dll` itself. It asks the driver's NGX
//! core (`crate::dlss::ngx()`) for Feature `18` (`NVSDK_NGX_Feature_Reserved18`)
//! when NGX reports `DLSSNR.Available == 1`, and NGX loads the runtime from
//! the program's folder or the folders `crate::dlss::search_folders` hands
//! it. At the time of writing the driver offers it on GeForce RTX 50 cards.
//!
//! Before the first feature is made, every copy of the runtime in those
//! folders must have a valid Authenticode signature made with NVIDIA
//! Corporation's certificate ([`signed_runtime`]). A modified build, or one
//! signed by anyone else, ends DLSS 5 for the run instead of being passed
//! over for another copy, since NGX might load it. The check and the folder
//! order follow bangforyourbuck-sudo's skuza-oss/vodka PR #479.

use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList;
use windows::core::Interface;

use crate::dlss::{Map, Params, succeeded};

/// `NVSDK_NGX_Feature_Reserved18` / `NVSDK_NGX_Feature_DLSSNR`.
pub(crate) const NGX_FEATURE_DLSSNR: i32 = 18;

/// The runtime's file name.
pub(crate) const RUNTIME_DLL: &str = "nvngx_dlssnr.dll";

/// Whose certificate the runtime must be signed with.
const SIGNER: &str = "NVIDIA Corporation";

/// The folders NGX may load the runtime from, in the order it looks in them:
/// the program's own, then those `crate::dlss` hands it, each once (Windows
/// paths, so letter case does not tell two apart).
fn search_folders(
    program: Option<PathBuf>,
    ngx: impl IntoIterator<Item = PathBuf>,
) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    for folder in program.into_iter().chain(ngx) {
        let same = |f: &PathBuf| f.as_os_str().eq_ignore_ascii_case(folder.as_os_str());
        if !folders.iter().any(same) {
            folders.push(folder);
        }
    }
    folders
}

/// Checks the runtime's copies NGX may load, once per run. `Ok(Some(path))`
/// is the first in NGX's order ([`search_folders`]), the one it loads;
/// `Ok(None)`: there is none in those folders, and NGX reported the feature
/// from a copy of its own; `Err`: a copy is not NVIDIA's, validly signed.
fn signed_runtime() -> &'static Result<Option<PathBuf>, String> {
    static CHECKED: OnceLock<Result<Option<PathBuf>, String>> = OnceLock::new();
    CHECKED.get_or_init(|| {
        let folders = search_folders(
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(PathBuf::from)),
            crate::dlss::search_folders().iter().map(PathBuf::from),
        );
        let copies: Vec<PathBuf> = folders
            .iter()
            .map(|f| f.join(RUNTIME_DLL))
            .filter(|p| p.is_file())
            .collect();
        for copy in &copies {
            crate::streamline::verify_signed_by(copy, SIGNER)?;
        }
        Ok(copies.into_iter().next())
    })
}

/// Checks whether the driver's `_nvngx.dll` already reports `DLSSNR.Available == 1`.
pub(crate) fn probe_official_ngx() -> Result<bool, String> {
    let Some(ngx) = crate::dlss::ngx() else {
        return Err("NGX core not initialized".to_owned());
    };
    let _held = crate::dlss::lock();
    let mut caps = std::ptr::null_mut();
    // SAFETY: NGX core export writes the capability parameter map pointer.
    let result = unsafe { (ngx.capability)(&mut caps) };
    if !succeeded(result) || caps.is_null() {
        return Err(format!("GetCapabilityParameters failed ({result:#x})"));
    }
    let map = Map {
        params: caps,
        layout: ngx.layout,
    };
    let available = map.get_i32(c"DLSSNR.Available");
    let needs_driver = map.get_i32(c"DLSSNR.NeedsUpdatedDriver");
    // SAFETY: capability map returned by `ngx.capability`.
    unsafe { (ngx.destroy)(caps) };
    if needs_driver.is_some_and(|v| v != 0) {
        return Ok(false);
    }
    Ok(available == Some(1))
}

/// Feature 18 through the driver's NGX, its runtime's copies checked.
pub(crate) struct Runtime {
    /// The copy NGX loads, if it is in one of the folders it was handed.
    dll: Option<PathBuf>,
}

impl Runtime {
    /// Confirms NGX offers Feature 18 and that every copy of the runtime it
    /// may load is NVIDIA's ([`signed_runtime`]).
    pub(crate) fn open() -> Result<Self, String> {
        if !probe_official_ngx()? {
            return Err(format!(
                "NGX reports DLSSNR.Available != 1 (it needs NVIDIA's {RUNTIME_DLL} where NGX looks and a GPU the driver offers it on)"
            ));
        }
        let dll = signed_runtime().clone()?;
        Ok(Self { dll })
    }

    pub(crate) fn summary(&self) -> String {
        match &self.dll {
            Some(path) => format!("NGX Feature 18, {} signed by {SIGNER}", path.display()),
            None => "NGX Feature 18, NGX's own copy of the runtime".to_owned(),
        }
    }

    /// Allocates a dedicated NGX parameter map pre-populated with driver
    /// capabilities (`GetCapabilityParameters`), falling back to empty
    /// `AllocateParameters` only if capability allocation fails.
    pub(crate) fn allocate_params(&self) -> Result<Map, String> {
        let Some(ngx) = crate::dlss::ngx() else {
            return Err("NGX core unavailable".to_owned());
        };
        let mut params = std::ptr::null_mut();
        // SAFETY: NGX core export called under `crate::dlss::lock()`.
        let cap_res = unsafe { (ngx.capability)(&mut params) };
        if succeeded(cap_res) && !params.is_null() {
            return Ok(Map {
                params,
                layout: ngx.layout,
            });
        }
        // SAFETY: fallback to empty parameter map.
        let result = unsafe { (ngx.allocate)(&mut params) };
        if !succeeded(result) || params.is_null() {
            return Err(format!(
                "GetCapabilityParameters ({cap_res:#x}) / AllocateParameters ({result:#x}) failed"
            ));
        }
        Ok(Map {
            params,
            layout: ngx.layout,
        })
    }

    pub(crate) fn destroy_params(&self, params: *mut Params) {
        if let Some(ngx) = crate::dlss::ngx()
            && !params.is_null()
        {
            // SAFETY: parameter map allocated by `allocate_params`.
            unsafe { (ngx.destroy)(params) };
        }
    }

    /// Creates NGX Feature 18 on `list`. Caller must hold `crate::dlss::lock()`.
    pub(crate) fn create_feature(
        &self,
        list: &ID3D12GraphicsCommandList,
        params: *mut Params,
    ) -> Result<usize, u32> {
        let Some(ngx) = crate::dlss::ngx() else {
            return Err(0xBAD0_0007);
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: open command list, feature 18, live parameter map.
        let result =
            unsafe { (ngx.create)(list.as_raw(), NGX_FEATURE_DLSSNR, params, &mut handle) };
        if succeeded(result) && !handle.is_null() {
            Ok(handle as usize)
        } else {
            Err(result)
        }
    }

    /// Evaluates NGX Feature 18 on `list`. Caller must hold `crate::dlss::lock()`.
    pub(crate) fn evaluate_feature(
        &self,
        list: &ID3D12GraphicsCommandList,
        handle: usize,
        params: *mut Params,
    ) -> u32 {
        let Some(ngx) = crate::dlss::ngx() else {
            return 0xBAD0_0007;
        };
        // SAFETY: open command list, live feature handle and parameter map.
        unsafe {
            (ngx.evaluate)(
                list.as_raw(),
                handle as *const c_void,
                params,
                std::ptr::null(),
            )
        }
    }

    /// Releases a Feature 18 handle (only call after GPU completion!).
    pub(crate) fn release_feature(&self, handle: usize) {
        if handle == 0 {
            return;
        }
        let _held = crate::dlss::lock();
        if let Some(ngx) = crate::dlss::ngx() {
            // SAFETY: feature retired after GPU fence completion.
            unsafe { (ngx.release)(handle as *mut c_void) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_is_looked_for_beside_the_program_first_and_in_each_folder_once() {
        let program = PathBuf::from(r"C:\game");
        let model = PathBuf::from(r"C:\game\dlss");
        let latewarp = PathBuf::from(r"C:\ProgramData\NVIDIA\NGX\models\latewarp\1");
        assert_eq!(
            search_folders(Some(program.clone()), [model.clone(), latewarp.clone()]),
            [program.clone(), model.clone(), latewarp.clone()]
        );
        assert_eq!(
            search_folders(
                Some(program.clone()),
                [PathBuf::from(r"c:\GAME"), model.clone()]
            ),
            [program.clone(), model.clone()]
        );
        assert_eq!(search_folders(None, [model.clone()]), [model]);
        assert!(search_folders(None, []).is_empty());
    }

    #[test]
    fn a_valid_signature_counts_only_with_the_signers_certificate() {
        // Files with an embedded signature of Microsoft's on most Windows
        // machines. GitHub's runners have them, so there the test must run;
        // elsewhere, with none of them, there is nothing to try.
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
        ];
        let Some(file) = candidates
            .iter()
            .map(std::path::Path::new)
            .find(|file| crate::streamline::verify_signature(file).is_ok())
        else {
            assert!(
                std::env::var_os("GITHUB_ACTIONS").is_none(),
                "none of {candidates:?} is validly signed here"
            );
            return;
        };
        assert_eq!(
            crate::streamline::verify_signed_by(file, "Microsoft Corporation"),
            Ok(())
        );
        let refused = crate::streamline::verify_signed_by(file, SIGNER).unwrap_err();
        assert!(refused.contains("not NVIDIA Corporation"), "{refused}");
    }

    #[test]
    fn an_unsigned_copy_is_refused() {
        // Programs cargo builds, this test included, carry no signature.
        let unsigned = std::env::current_exe().unwrap();
        let refused = crate::streamline::verify_signed_by(&unsigned, SIGNER).unwrap_err();
        assert!(refused.contains("is not validly signed"), "{refused}");
    }
}
