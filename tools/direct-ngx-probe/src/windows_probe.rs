//! Isolated, synchronous direct NGX generation probe. No swap chain or Streamline.
//! NGX ABI follows VODKA's existing dlss.rs bridge; parameter names and feature
//! semantics follow NVIDIA/DLSS revision 9981c6350dc58c0ce21f024fd65e31e851c31689.
use crate::policy::{bounded_count, ppm_rgb, Config};
use std::{
    ffi::{c_void, CString},
    fs::{self, OpenOptions},
    io::Write,
    mem::{size_of, ManuallyDrop},
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, PCSTR, PCWSTR},
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_12_0,
            Direct3D12::*,
            Dxgi::{Common::*, *},
        },
        System::LibraryLoader::{
            GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        },
    },
};

const W: u32 = 1280;
const H: u32 = 720;
const FG: i32 = 11;
const REST: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
type Result<T> = std::result::Result<T, String>;
fn win<T>(r: windows::core::Result<T>) -> Result<T> {
    r.map_err(|e| e.to_string())
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}
fn ok(r: u32) -> bool {
    r & 0xfff0_0000 != 0xbad0_0000
}
fn ngx_check(r: u32, op: &str) -> Result<()> {
    if ok(r) {
        Ok(())
    } else {
        Err(format!("{op}: NGX result {r:#010x}"))
    }
}

/// Use the OS signature verifier, not a filename or a claimed SDK version.
/// User paths are passed via an environment variable, never interpolated as code.
fn verify_nvidia(path: &Path) -> Result<()> {
    let root = std::env::var_os("SystemRoot").ok_or("SystemRoot is unset")?;
    let shell = Path::new(&root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let output = std::process::Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference='Stop'; $s=Get-AuthenticodeSignature -LiteralPath $env:DIRECT_NGX_VERIFY_PATH; if ($s.Status -ne 'Valid' -or $s.SignerCertificate.Subject -notmatch 'CN=NVIDIA Corporation(?:,|$)') { Write-Error 'A valid NVIDIA signature is required'; exit 1 }"])
        .env("DIRECT_NGX_VERIFY_PATH", path).output().map_err(|e| format!("signature verification: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "NVIDIA signature rejected for {}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

type GetParams = unsafe extern "C" fn(*mut *mut c_void) -> u32;
type Destroy = unsafe extern "C" fn(*mut c_void) -> u32;
type Create = unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut *mut c_void) -> u32;
type Evaluate =
    unsafe extern "C" fn(*mut c_void, *const c_void, *const c_void, *const c_void) -> u32;
type Release = unsafe extern "C" fn(*mut c_void) -> u32;
type Shutdown = unsafe extern "C" fn(*mut c_void) -> u32;
type Init = unsafe extern "C" fn(
    *const u8,
    i32,
    *const u8,
    *const u16,
    *mut c_void,
    u32,
    *const CommonInfo,
) -> u32;
#[repr(C)]
struct CommonInfo {
    paths: *const *const u16,
    count: u32,
    internal: *mut c_void,
    log: *const c_void,
    level: u32,
    other_sinks_off: bool,
}

// A private, single-threaded map; the runtime keeps the backing object alive.
#[derive(Clone, Copy)]
struct Map {
    raw: *mut c_void,
    reverse: bool,
}
impl Map {
    unsafe fn slot<T: Copy>(&self, reverse: usize, forward: usize) -> T {
        assert_eq!(size_of::<T>(), size_of::<usize>());
        // SAFETY: a live NGX parameter map has the 17-entry documented interface.
        unsafe {
            let table = *(self.raw as *const *const usize);
            let entry = *table.add(if self.reverse { reverse } else { forward });
            std::mem::transmute_copy(&entry)
        }
    }
    fn ui(self, name: &str, value: u32) {
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void, *const u8, u32) = self.slot(4, 3);
            f(self.raw, CString::new(name).unwrap().as_ptr().cast(), value);
        }
    }
    fn float(self, name: &str, value: f32) {
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void, *const u8, f32) = self.slot(6, 1);
            f(self.raw, CString::new(name).unwrap().as_ptr().cast(), value);
        }
    }
    fn resource(self, name: &str, value: Option<&ID3D12Resource>) {
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void, *const u8, *mut c_void) = self.slot(1, 6);
            f(
                self.raw,
                CString::new(name).unwrap().as_ptr().cast(),
                value.map_or(ptr::null_mut(), Interface::as_raw),
            );
        }
    }
    fn pointer(self, name: &str, value: *const c_void) {
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void, *const u8, *const c_void) = self.slot(0, 7);
            f(self.raw, CString::new(name).unwrap().as_ptr().cast(), value);
        }
    }
    fn get(self, name: &str, float: bool) -> Option<u32> {
        unsafe {
            let f: unsafe extern "C" fn(*const c_void, *const u8, *mut u64) -> u32 = if float {
                self.slot(14, 9)
            } else {
                self.slot(12, 11)
            };
            let mut out = 0u64;
            let r = f(
                self.raw,
                CString::new(name).unwrap().as_ptr().cast(),
                &mut out,
            );
            ok(r).then_some(out as u32)
        }
    }
}
struct Ngx {
    // Module deliberately stays loaded until process exit, including error paths.
    _module: HMODULE,
    device: ID3D12Device,
    destroy: Destroy,
    create: Create,
    evaluate: Evaluate,
    release: Release,
    shutdown: Shutdown,
    map: Option<Map>,
    feature: *mut c_void,
}
impl Ngx {
    fn new(device: &ID3D12Device, core: &Path, paths: &[*const u16], data: &[u16]) -> Result<Self> {
        unsafe {
            let module = win(LoadLibraryExW(
                PCWSTR(wide(core).as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            ))?;
            fn symbol<T: Copy>(m: HMODULE, name: &str) -> Result<T> {
                unsafe {
                    let name = CString::new(name).unwrap();
                    let p = GetProcAddress(m, PCSTR(name.as_ptr().cast()))
                        .ok_or_else(|| format!("missing NGX export {}", name.to_string_lossy()))?;
                    assert_eq!(size_of::<T>(), size_of_val(&p));
                    Ok(std::mem::transmute_copy(&p))
                }
            }
            let init: Init = symbol(module, "NVSDK_NGX_D3D12_Init_ProjectID")?;
            let allocate: GetParams = symbol(module, "NVSDK_NGX_D3D12_AllocateParameters")?;
            let capability: GetParams = symbol(module, "NVSDK_NGX_D3D12_GetCapabilityParameters")?;
            let destroy: Destroy = symbol(module, "NVSDK_NGX_D3D12_DestroyParameters")?;
            let create = symbol(module, "NVSDK_NGX_D3D12_CreateFeature")?;
            let evaluate = symbol(module, "NVSDK_NGX_D3D12_EvaluateFeature")?;
            let release = symbol(module, "NVSDK_NGX_D3D12_ReleaseFeature")?;
            let shutdown = symbol(module, "NVSDK_NGX_D3D12_Shutdown1")?;
            let info = CommonInfo {
                paths: paths.as_ptr(),
                count: paths.len() as u32,
                internal: ptr::null_mut(),
                log: ptr::null(),
                level: 1,
                other_sinks_off: false,
            };
            ngx_check(
                init(
                    c"eb9daaf3-e628-4d42-a62c-bc183551ba2a".as_ptr().cast(),
                    0,
                    c"direct-ngx-probe-0.1".as_ptr().cast(),
                    data.as_ptr(),
                    device.as_raw(),
                    0x15,
                    &info,
                ),
                "initialize",
            )?;
            let mut session = Self {
                _module: module,
                device: device.clone(),
                destroy,
                create,
                evaluate,
                release,
                shutdown,
                map: None,
                feature: ptr::null_mut(),
            };
            let mut layout = None;
            for reverse in [true, false] {
                let mut raw = ptr::null_mut();
                ngx_check(allocate(&mut raw), "allocate layout map")?;
                if raw.is_null() {
                    return Err("NGX returned a null parameter map".into());
                }
                let m = Map { raw, reverse };
                m.ui("direct_ngx_probe.u32", 0x1234_5678);
                m.float("direct_ngx_probe.f32", 2.5);
                let matches = m.get("direct_ngx_probe.u32", false) == Some(0x1234_5678)
                    && m.get("direct_ngx_probe.f32", true) == Some(2.5f32.to_bits());
                ngx_check(destroy(raw), "destroy layout map")?;
                if matches {
                    layout = Some(reverse);
                    break;
                }
            }
            let reverse = layout.ok_or("NGX parameter ABI layout probe failed")?;
            let mut raw = ptr::null_mut();
            ngx_check(capability(&mut raw), "get capabilities")?;
            if raw.is_null() {
                return Err("NGX returned null capabilities".into());
            }
            session.map = Some(Map { raw, reverse });
            Ok(session)
        }
    }
    fn map(&self) -> Map {
        self.map.expect("live NGX session")
    }
}
impl Drop for Ngx {
    fn drop(&mut self) {
        // All submitted lists in this synchronous probe are fence-completed,
        // or the process aborts before any resource destructor can run.
        unsafe {
            if !self.feature.is_null() {
                let r = (self.release)(self.feature);
                if !ok(r) {
                    eprintln!("release feature: {r:#x}");
                }
            }
            if let Some(map) = self.map.take() {
                let r = (self.destroy)(map.raw);
                if !ok(r) {
                    eprintln!("destroy map: {r:#x}");
                }
            }
            let r = (self.shutdown)(self.device.as_raw());
            if !ok(r) {
                eprintln!("NGX shutdown: {r:#x}");
            }
        }
    }
}

struct Gpu {
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    tick: u64,
}
impl Gpu {
    fn new() -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory4 = win(CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)))?;
            let mut index = 0;
            let device = loop {
                let adapter = win(factory.EnumAdapters1(index))
                    .map_err(|e| format!("no supported NVIDIA D3D12 adapter: {e}"))?;
                index += 1;
                let desc = win(adapter.GetDesc1())?;
                if desc.VendorId != 0x10de || desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                {
                    continue;
                }
                let mut device = None;
                if D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).is_ok() {
                    let name = String::from_utf16_lossy(&desc.Description)
                        .trim_end_matches('\0')
                        .to_owned();
                    println!("adapter: {name}");
                    break device.ok_or("D3D12 returned null device")?;
                }
            };
            let device: ID3D12Device = device;
            let queue = win(device.CreateCommandQueue::<ID3D12CommandQueue>(
                &D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                },
            ))?;
            let allocator = win(device
                .CreateCommandAllocator::<ID3D12CommandAllocator>(D3D12_COMMAND_LIST_TYPE_DIRECT))?;
            let list: ID3D12GraphicsCommandList =
                win(device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None))?;
            let fence = win(device.CreateFence::<ID3D12Fence>(0, D3D12_FENCE_FLAG_NONE))?;
            Ok(Self {
                device,
                queue,
                allocator,
                list,
                fence,
                tick: 0,
            })
        }
    }
    fn submit_wait(&mut self) -> Result<()> {
        unsafe {
            win(self.list.Close())?;
            let list: ID3D12CommandList = win(self.list.cast())?;
            self.queue.ExecuteCommandLists(&[Some(list)]);
            self.tick += 1;
            if let Err(e) = self.queue.Signal(&self.fence, self.tick) {
                fatal_gpu(&format!("queue signal failed: {e}"));
            }
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                let completed = self.fence.GetCompletedValue();
                if completed == u64::MAX {
                    fatal_gpu("device removed during fence wait");
                }
                if completed >= self.tick {
                    break;
                }
                if Instant::now() >= deadline {
                    fatal_gpu("GPU fence timed out after 15 seconds");
                }
                thread::sleep(Duration::from_millis(1));
            }
            win(self.allocator.Reset())?;
            win(self.list.Reset(&self.allocator, None))?;
            Ok(())
        }
    }
    fn resource(
        &self,
        desc: D3D12_RESOURCE_DESC,
        heap: D3D12_HEAP_TYPE,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource> {
        unsafe {
            let mut resource = None;
            win(self.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: heap,
                    CreationNodeMask: 1,
                    VisibleNodeMask: 1,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut resource,
            ))?;
            resource.ok_or_else(|| "D3D12 returned null resource".into())
        }
    }
    fn texture(&self, format: DXGI_FORMAT, output: bool) -> Result<ID3D12Resource> {
        self.resource(
            D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                Width: W.into(),
                Height: H,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Flags: if output {
                    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
                } else {
                    D3D12_RESOURCE_FLAG_NONE
                },
                ..Default::default()
            },
            D3D12_HEAP_TYPE_DEFAULT,
            if output {
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS
            } else {
                D3D12_RESOURCE_STATE_COPY_DEST
            },
        )
    }
    fn buffer(&self, bytes: u64, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource> {
        self.resource(
            D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Width: bytes,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                ..Default::default()
            },
            heap,
            if heap == D3D12_HEAP_TYPE_UPLOAD {
                D3D12_RESOURCE_STATE_GENERIC_READ
            } else {
                D3D12_RESOURCE_STATE_COPY_DEST
            },
        )
    }
    fn layout(&self, texture: &ID3D12Resource) -> (D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u64) {
        unsafe {
            let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
            let mut size = 0;
            self.device.GetCopyableFootprints(
                &texture.GetDesc(),
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut size),
            );
            (layout, size)
        }
    }
    fn upload(
        &mut self,
        texture: &ID3D12Resource,
        bytes: &[u8],
        bytes_per_pixel: usize,
        prior: D3D12_RESOURCE_STATES,
    ) -> Result<()> {
        let (layout, size) = self.layout(texture);
        let upload = self.buffer(size, D3D12_HEAP_TYPE_UPLOAD)?;
        unsafe {
            let mut data = ptr::null_mut();
            win(upload.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data)))?;
            let row = W as usize * bytes_per_pixel;
            for y in 0..H as usize {
                ptr::copy_nonoverlapping(
                    bytes.as_ptr().add(y * row),
                    (data as *mut u8)
                        .add(layout.Offset as usize + y * layout.Footprint.RowPitch as usize),
                    row,
                );
            }
            upload.Unmap(0, None);
            barrier(&self.list, texture, prior, D3D12_RESOURCE_STATE_COPY_DEST);
            let src = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(upload.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: layout,
                },
            };
            let dst = texture_location(texture);
            self.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            barrier(&self.list, texture, D3D12_RESOURCE_STATE_COPY_DEST, REST);
            // The upload allocation cannot be freed until its copy completes.
            self.submit_wait()?;
            // These SDK union fields are ManuallyDrop; balance our clones.
            drop_location(src);
            drop_location(dst);
        }
        Ok(())
    }
    fn read_ppm(&mut self, texture: &ID3D12Resource) -> Result<Vec<u8>> {
        let (layout, size) = self.layout(texture);
        let readback = self.buffer(size, D3D12_HEAP_TYPE_READBACK)?;
        unsafe {
            barrier(
                &self.list,
                texture,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            let src = texture_location(texture);
            let dst = D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(readback.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: layout,
                },
            };
            self.list.CopyTextureRegion(&dst, 0, 0, 0, &src, None);
            barrier(
                &self.list,
                texture,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            self.submit_wait()?;
            drop_location(src);
            drop_location(dst);
            let mut data = ptr::null_mut();
            win(readback.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: size as usize,
                }),
                Some(&mut data),
            ))?;
            // Footprints report the last row's unpadded end, not always full pitch*height.
            let mut bytes = vec![0u8; layout.Footprint.RowPitch as usize * H as usize];
            let offset = layout.Offset as usize;
            let count = size as usize - offset;
            ptr::copy_nonoverlapping((data as *const u8).add(offset), bytes.as_mut_ptr(), count);
            readback.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            ppm_rgb(
                W as usize,
                H as usize,
                layout.Footprint.RowPitch as usize,
                &bytes,
            )
        }
    }
}
fn fatal_gpu(message: &str) -> ! {
    eprintln!("fatal: {message}; terminating without reclaiming possibly in-flight objects");
    std::process::abort()
}
unsafe fn drop_location(mut loc: D3D12_TEXTURE_COPY_LOCATION) {
    unsafe {
        ManuallyDrop::drop(&mut loc.pResource);
    }
}
fn texture_location(texture: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(texture.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}
fn barrier(
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    if before == after {
        return;
    }
    unsafe {
        let mut b = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: ManuallyDrop::new(Some(texture.clone())),
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        };
        list.ResourceBarrier(std::slice::from_ref(&b));
        ManuallyDrop::drop(&mut (*b.Anonymous.Transition).pResource);
    }
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(bytes).map_err(|e| e.to_string())
}

pub fn run(config: Config) -> Result<()> {
    let core = fs::canonicalize(&config.ngx_core).map_err(|e| format!("NGX core: {e}"))?;
    let model = fs::canonicalize(&config.model_dir).map_err(|e| format!("model directory: {e}"))?;
    verify_nvidia(&core)?;
    verify_nvidia(&model.join("nvngx_dlssg.dll"))?;
    if config.output_dir.exists() {
        return Err(
            "output directory already exists; choose a new directory to avoid overwriting captures"
                .into(),
        );
    }
    let mut gpu = Gpu::new()?;
    // These buffers outlive Ngx; the runtime may use its search paths after init.
    let model_wide = wide(&model);
    let paths = [model_wide.as_ptr()];
    let data_dir = std::env::temp_dir().join("direct-ngx-probe");
    fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let data = wide(&data_dir);
    let mut ngx = Ngx::new(&gpu.device, &core, &paths, &data)?;
    let map = ngx.map();
    if map.get("FrameGeneration.Available", false) != Some(1) {
        return Err(format!(
            "direct DLSS-FG unavailable; feature init result {:?}",
            map.get("FrameGeneration.FeatureInitResult", false)
        ));
    }
    let maximum = map
        .get("DLSSG.MultiFrameCountMax", false)
        .unwrap_or(1)
        .max(1);
    let count = bounded_count(config.generated, maximum);
    println!(
        "native DLSS-FG available; maximum intermediates={maximum}, requested={}, active={count}",
        config.generated
    );
    let color = gpu.texture(DXGI_FORMAT_R8G8B8A8_UNORM, false)?;
    let depth = gpu.texture(DXGI_FORMAT_R32_FLOAT, false)?;
    let motion = gpu.texture(DXGI_FORMAT_R32G32_FLOAT, false)?;
    let generated = gpu.texture(DXGI_FORMAT_R8G8B8A8_UNORM, true)?;
    let real = gpu.texture(DXGI_FORMAT_R8G8B8A8_UNORM, true)?;
    map.ui("CreationNodeMask", 1);
    map.ui("VisibilityNodeMask", 1);
    map.ui("Width", W);
    map.ui("Height", H);
    map.ui(
        "DLSSG.BackbufferFormat",
        DXGI_FORMAT_R8G8B8A8_UNORM.0 as u32,
    );
    map.ui("DLSSG.InternalWidth", W);
    map.ui("DLSSG.InternalHeight", H);
    map.ui("DLSSG.DynamicResolution", 0);
    unsafe {
        ngx_check(
            (ngx.create)(gpu.list.as_raw(), FG, map.raw, &mut ngx.feature),
            "create DLSS-FG",
        )?;
    }
    if ngx.feature.is_null() {
        return Err("create returned a null feature".into());
    }
    gpu.submit_wait()?;
    fs::create_dir(&config.output_dir).map_err(|e| format!("create output directory: {e}"))?;
    let identity: [f32; 16] = [
        1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    for name in [
        "DLSSG.CameraViewToClip",
        "DLSSG.ClipToCameraView",
        "DLSSG.ClipToLensClip",
        "DLSSG.ClipToPrevClip",
        "DLSSG.PrevClipToClip",
    ] {
        map.pointer(name, identity.as_ptr().cast());
    }
    // Fixed orthographic diagnostic plane, no camera movement or jitter.
    for (name, v) in [
        ("DLSSG.CameraUpY", 1.),
        ("DLSSG.CameraRightX", 1.),
        ("DLSSG.CameraFwdZ", 1.),
        ("DLSSG.CameraNear", 0.),
        ("DLSSG.CameraFar", 1.),
        ("DLSSG.CameraFOV", 1.),
        ("DLSSG.CameraAspectRatio", W as f32 / H as f32),
        ("DLSSG.MvecScaleX", 1.),
        ("DLSSG.MvecScaleY", 1.),
    ] {
        map.float(name, v);
    }
    for name in [
        "DLSSG.JitterOffsetX",
        "DLSSG.JitterOffsetY",
        "DLSSG.CameraPinholeOffsetX",
        "DLSSG.CameraPinholeOffsetY",
        "DLSSG.CameraPosX",
        "DLSSG.CameraPosY",
        "DLSSG.CameraPosZ",
        "DLSSG.CameraUpX",
        "DLSSG.CameraUpZ",
        "DLSSG.CameraRightY",
        "DLSSG.CameraRightZ",
        "DLSSG.CameraFwdX",
        "DLSSG.CameraFwdY",
    ] {
        map.float(name, 0.);
    }
    map.float("DLSSG.MvecInvalidValue", f32::MAX);
    map.ui("DLSSG.OrthoProjection", 1);
    map.ui("DLSSG.CameraMotionIncluded", 0);
    map.ui("DLSSG.DepthInverted", 0);
    map.ui("DLSSG.ColorBuffersHDR", 0);
    map.ui("DLSSG.NotRenderingGameFrames", 0);
    map.ui("DLSSG.MvecDilated", 0);
    map.ui("DLSSG.MenuDetectionEnabled", 0);
    map.ui("DLSSG.MultiFrameCount", count);
    map.resource("DLSSG.Backbuffer", Some(&color));
    map.resource("DLSSG.HUDLess", Some(&color));
    map.resource("DLSSG.Depth", Some(&depth));
    map.resource("DLSSG.MVecs", Some(&motion));
    map.resource("DLSSG.OutputInterpolated", Some(&generated));
    map.resource("DLSSG.OutputReal", Some(&real));
    for name in [
        "DLSSG.UI",
        "DLSSG.UIAlpha",
        "DLSSG.BidirectionalDistortionField",
        "DLSSG.OutputDisableInterpolation",
    ] {
        map.resource(name, None);
    }
    let depth_bytes = 0.5f32.to_le_bytes().repeat((W * H) as usize);
    let mut motion_bytes = Vec::with_capacity((W * H * 8) as usize);
    for _ in 0..W * H {
        motion_bytes.extend_from_slice(&(-4f32).to_le_bytes());
        motion_bytes.extend_from_slice(&0f32.to_le_bytes());
    }
    gpu.upload(&depth, &depth_bytes, 4, D3D12_RESOURCE_STATE_COPY_DEST)?;
    gpu.upload(&motion, &motion_bytes, 8, D3D12_RESOURCE_STATE_COPY_DEST)?;
    for frame in 0..config.frames {
        let mut pixels = Vec::with_capacity((W * H * 4) as usize);
        for y in 0..H {
            for x in 0..W {
                let sx = (x + W - (frame * 4) % W) % W;
                let check = ((sx / 32 + y / 32) % 2) as u8;
                pixels.extend_from_slice(&[
                    check * 160 + 32,
                    (sx * 255 / W) as u8,
                    (y * 255 / H) as u8,
                    255,
                ]);
            }
        }
        gpu.upload(
            &color,
            &pixels,
            4,
            if frame == 0 {
                D3D12_RESOURCE_STATE_COPY_DEST
            } else {
                REST
            },
        )?;
        map.ui("DLSSG.Reset", u32::from(frame == 0));
        for index in 1..=count {
            map.ui("DLSSG.MultiFrameIndex", index);
            unsafe {
                ngx_check(
                    (ngx.evaluate)(gpu.list.as_raw(), ngx.feature, map.raw, ptr::null()),
                    "evaluate DLSS-FG",
                )?;
            }
            gpu.submit_wait()?;
            let image = gpu.read_ppm(&generated)?;
            let prefix = if frame == 0 { "warmup" } else { "generated" };
            let path = config
                .output_dir
                .join(format!("{prefix}-f{frame:02}-g{index}.ppm"));
            write_new(&path, &image)?;
            println!("GPU-completed NGX output: {}", path.display());
        }
        let image = gpu.read_ppm(&real)?;
        write_new(
            &config.output_dir.join(format!("real-f{frame:02}.ppm")),
            &image,
        )?;
    }
    write_new(&config.output_dir.join("manifest.txt"), format!("direct NGX GPU output; synthetic translating orthographic plane, not gameplay\nwidth={W}\nheight={H}\nframes={}\nrequested_generated={}\nactive_generated={count}\nmaximum_generated={maximum}\nfirst_frame_reset=true; warmup outputs are not evidence of interpolation\nno presentation, selector, frame pacing or input-latency measurement\n", config.frames,config.generated).as_bytes())?;
    println!("PASS: actual NGX calls, queue completion and readback finished. No presentation or game performance measured.");
    Ok(())
}
