//! Direct NGX DLSS Frame Generation backend. The caller owns presentation,
//! resource transitions and GPU-fence retirement; see `Feature::record`.
use std::ffi::{c_void, CStr};
use std::sync::{Arc, Mutex};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D12::{ID3D12GraphicsCommandList, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;

use super::{Inputs, View};
use crate::dlss::{self, Map};

const FG: i32 = 11; // NVSDK_NGX_Feature_FrameGeneration
fn key(s: &'static CStr) -> &'static CStr {
    s
}
macro_rules! k {
    ($s:literal) => {
        key(cstr!($s))
    };
}
// Avoid relying on SDK headers: these are the documented parameter strings.
macro_rules! cstr {
    ($s:literal) => {{
        const S: &CStr =
            unsafe { CStr::from_bytes_with_nul_unchecked(concat!($s, "\0").as_bytes()) };
        S
    }};
}

fn failed(result: u32) -> bool {
    !dlss::succeeded(result)
}

/// Probe initialized NGX capability data; returns the maximum generated
/// frames (1..=3), or an explanation if direct FG is unavailable.
pub(super) fn supported() -> Result<u32, String> {
    let ngx = dlss::ngx().ok_or("NGX is not initialized")?;
    let _guard = dlss::lock();
    let mut raw = std::ptr::null_mut();
    let result = unsafe { (ngx.capability)(&mut raw) };
    if failed(result) || raw.is_null() {
        return Err(format!(
            "NGX capability map allocation failed ({result:#x})"
        ));
    }
    let map = Map {
        params: raw,
        layout: ngx.layout,
    };
    let result = map.get_i32(k!("FrameGeneration.Available"));
    let max = map.get_u32(k!("DLSSG.MultiFrameCountMax"));
    unsafe {
        (ngx.destroy)(raw);
    }
    if result != Some(1) {
        return Err(format!("direct DLSS-FG unavailable (Available={result:?})"));
    }
    Ok(max.unwrap_or(1).clamp(1, 3))
}

/// Persistent NGX feature. It may be shared across CPU threads: NGX calls and
/// stateful map access are serialized. Keep an Arc alive until every command
/// list evaluating it has completed on the GPU, then drop it to release NGX.
pub(super) struct Feature {
    handle: *mut c_void,
    map: *mut crate::dlss::Params,
    size: [u32; 2],
    format: DXGI_FORMAT,
    serial: Mutex<()>,
}
// NGX's handle/map belong to the process-lifetime initialized NGX object;
// every access including destruction is protected by dlss::lock().
unsafe impl Send for Feature {}
unsafe impl Sync for Feature {}

impl Feature {
    pub(super) fn new(
        list: &ID3D12GraphicsCommandList,
        size: [u32; 2],
        format: DXGI_FORMAT,
        render: [u32; 2],
    ) -> Result<Self, String> {
        if size.contains(&0) || render.contains(&0) {
            return Err("invalid DLSS-FG dimensions".into());
        }
        let ngx = dlss::ngx().ok_or("NGX is not initialized")?;
        let _guard = dlss::lock();
        let mut map_ptr = std::ptr::null_mut();
        let result = unsafe { (ngx.allocate)(&mut map_ptr) };
        if failed(result) || map_ptr.is_null() {
            return Err(format!("NGX parameter-map allocation failed ({result:#x})"));
        }
        let map = Map {
            params: map_ptr,
            layout: ngx.layout,
        };
        map.set_u32(k!("CreationNodeMask"), 1);
        map.set_u32(k!("VisibilityNodeMask"), 1);
        map.set_u32(k!("DLSSG.Width"), size[0]);
        map.set_u32(k!("DLSSG.Height"), size[1]);
        map.set_u32(k!("DLSSG.InternalWidth"), render[0]);
        map.set_u32(k!("DLSSG.InternalHeight"), render[1]);
        map.set_u32(k!("DLSSG.BackbufferFormat"), format.0 as u32);
        map.set_u32(k!("DLSSG.DynamicResolution"), 0);
        map.set_u32(k!("DLSSG.MultiFrameCount"), 1);
        let mut handle = std::ptr::null_mut();
        let result = unsafe { (ngx.create)(list.as_raw(), FG, map_ptr, &mut handle) };
        if failed(result) || handle.is_null() {
            unsafe {
                (ngx.destroy)(map_ptr);
            }
            return Err(format!("NGX DLSS-FG feature creation failed ({result:#x})"));
        }
        Ok(Self {
            handle,
            map: map_ptr,
            size,
            format,
            serial: Mutex::new(()),
        })
    }

    /// Records actual NGX interpolation for the adjacent source pair. Outputs
    /// must be UAV-capable, in the required state, and live through GPU completion.
    /// The shown frame is also bound as Backbuffer; real is optional debug output.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &self,
        list: &ID3D12GraphicsCommandList,
        inputs: &Inputs,
        view: &View,
        earlier: Option<&View>,
        shown: &ID3D12Resource,
        outputs: &[ID3D12Resource],
        real: &ID3D12Resource,
        reset: bool,
    ) -> Result<(), String> {
        let shown_desc = unsafe { shown.GetDesc() };
        if outputs.is_empty()
            || outputs.len() > 3
            || shown_desc.Width != self.size[0] as u64
            || shown_desc.Height != self.size[1]
            || shown_desc.Format != self.format
        {
            return Err("DLSS-FG resources do not match feature dimensions/count/format".into());
        }
        let _serial = self.serial.lock().unwrap_or_else(|e| e.into_inner());
        let ngx = dlss::ngx().ok_or("NGX is not initialized")?;
        let _guard = dlss::lock();
        let map = Map {
            params: self.map,
            layout: ngx.layout,
        };
        let mut constants = crate::streamline::Constants::default();
        let was_reset = view.set_history(&mut constants, earlier, reset || inputs.reset);
        let mat = |m: &[[f64; 4]; 4]| -> [[f32; 4]; 4] { m.map(|row| row.map(|v| v as f32)) };
        let camera_view_clip = mat(&view.to_clip);
        let clip_camera_view = mat(&view.from_clip);
        let clip_prev = constants.clip_to_prev_clip;
        let prev_clip = constants.prev_clip_to_clip;
        for (name, matrix) in [
            (k!("DLSSG.CameraViewToClip"), &camera_view_clip),
            (k!("DLSSG.ClipToCameraView"), &clip_camera_view),
            (k!("DLSSG.ClipToLensClip"), &clip_camera_view),
            (k!("DLSSG.ClipToPrevClip"), &clip_prev),
            (k!("DLSSG.PrevClipToClip"), &prev_clip),
        ] {
            map.set_pointer(name, matrix.as_ptr().cast());
        }
        let axes = view.axes();
        for (name, val) in [
            (k!("DLSSG.CameraPosX"), axes[3][0]),
            (k!("DLSSG.CameraPosY"), axes[3][1]),
            (k!("DLSSG.CameraPosZ"), axes[3][2]),
            (k!("DLSSG.CameraRightX"), axes[0][0]),
            (k!("DLSSG.CameraRightY"), axes[0][1]),
            (k!("DLSSG.CameraRightZ"), axes[0][2]),
            (k!("DLSSG.CameraUpX"), axes[1][0]),
            (k!("DLSSG.CameraUpY"), axes[1][1]),
            (k!("DLSSG.CameraUpZ"), axes[1][2]),
            (k!("DLSSG.CameraFwdX"), axes[2][0]),
            (k!("DLSSG.CameraFwdY"), axes[2][1]),
            (k!("DLSSG.CameraFwdZ"), axes[2][2]),
            (k!("DLSSG.CameraNear"), view.near),
            (k!("DLSSG.CameraFar"), view.far),
            (k!("DLSSG.CameraFOV"), view.fov),
            (k!("DLSSG.CameraAspectRatio"), view.aspect),
        ] {
            map.set_f32(name, val);
        }
        map.set_f32(k!("DLSSG.MvecScaleX"), inputs.vectors_scale[0]);
        map.set_f32(k!("DLSSG.MvecScaleY"), inputs.vectors_scale[1]);
        map.set_f32(k!("DLSSG.JitterOffsetX"), inputs.jitter[0]);
        map.set_f32(k!("DLSSG.JitterOffsetY"), inputs.jitter[1]);
        for (name, val) in [
            (k!("DLSSG.DepthInverted"), inputs.depth_inverted as u32),
            (k!("DLSSG.MvecJittered"), inputs.vectors_jittered as u32),
            (k!("DLSSG.MvecDilated"), 0),
            (k!("DLSSG.CameraMotionIncluded"), 1),
            (k!("DLSSG.OrthoProjection"), 0),
            (k!("DLSSG.ColorBuffersHDR"), 0),
            (k!("DLSSG.NotRenderingGameFrames"), 0),
            (k!("DLSSG.MenuDetectionEnabled"), 0),
            (k!("DLSSG.Reset"), was_reset as u32),
            (k!("DLSSG.MultiFrameCount"), 1),
        ] {
            map.set_u32(name, val);
        }
        let count = outputs.len() as u32;
        map.set_u32(k!("DLSSG.MultiFrameCount"), count);
        map.set_resource(k!("DLSSG.Backbuffer"), shown.as_raw());
        map.set_resource(k!("DLSSG.HUDLess"), shown.as_raw());
        map.set_resource(k!("DLSSG.Depth"), inputs.copies.depth.as_raw());
        map.set_resource(k!("DLSSG.MVecs"), inputs.copies.vectors.as_raw());
        map.set_resource(k!("DLSSG.OutputReal"), real.as_raw());
        for (i, output) in outputs.iter().enumerate() {
            map.set_u32(k!("DLSSG.MultiFrameIndex"), (i + 1) as u32);
            map.set_resource(k!("DLSSG.OutputInterpolated"), output.as_raw());
            let result =
                unsafe { (ngx.evaluate)(list.as_raw(), self.handle, self.map, std::ptr::null()) };
            if failed(result) {
                return Err(format!(
                    "NGX DLSS-FG evaluate frame {} failed ({result:#x})",
                    i + 1
                ));
            }
        }
        Ok(())
    }
}

impl Drop for Feature {
    fn drop(&mut self) {
        let _serial = self.serial.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = dlss::lock();
        if let Some(ngx) = dlss::ngx() {
            unsafe {
                (ngx.release)(self.handle);
                (ngx.destroy)(self.map);
            }
        }
        self.handle = std::ptr::null_mut();
        self.map = std::ptr::null_mut();
    }
}
