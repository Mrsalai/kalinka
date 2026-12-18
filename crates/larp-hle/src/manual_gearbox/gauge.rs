//! window (`UpdateLayeredWindow` + 2x supersampled per-pixel premultiplied alpha).
//! No box fill, no border, Speed+km/h flush-left and Gear flush-right with the RPM bar.

use std::ptr::{null, null_mut};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    BLENDFUNCTION, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_BOLD, FW_SEMIBOLD, HDC, HBITMAP, SelectObject,
    SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetForegroundWindow,
    GetWindowThreadProcessId, HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW, RegisterClassW,
    SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
    ShowWindow, TranslateMessage, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const W: i32 = 124;
const H: i32 = 32;
const SS: i32 = 2; // 2x supersampling for crisp, smooth edges
const SW: i32 = W * SS;
const SH: i32 = H * SS;
const PAD_RIGHT: i32 = 24;
const PAD_BOTTOM: i32 = 20;

// Vice City Pink, Sand & Ocean RPM palette
const COL_SAND: [u8; 3] = [234, 194, 128];
const COL_VICE_PINK: [u8; 3] = [255, 110, 199];
const COL_OCEAN: [u8; 3] = [72, 202, 228];
const COL_AMBER: [u8; 3] = [244, 192, 92];
const COL_CORAL: [u8; 3] = [248, 82, 82];
const COL_TRACK: [u8; 3] = [8, 18, 24];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaugeState {
    pub visible: bool,
    /// -1 = R, 0 = N, 1.. = forward gear.
    pub gear: i32,
    pub speed_kmh: u32,
    pub mph: bool,
    /// 0.0..=1.0
    pub rpm_share: f32,
    pub refused: bool,
}

impl Default for GaugeState {
    fn default() -> Self {
        Self {
            visible: false,
            gear: 0,
            speed_kmh: 0,
            mph: false,
            rpm_share: 0.0,
            refused: false,
        }
    }
}

static STATE: LazyLock<Mutex<GaugeState>> = LazyLock::new(|| Mutex::new(GaugeState::default()));
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn update(state: GaugeState) {
    if !STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::thread::Builder::new()
            .name("vodka-gta-gauge".into())
            .spawn(thread_main);
    }
    if let Ok(mut s) = STATE.lock() {
        *s = state;
    }
}

pub fn hide() {
    if let Ok(mut s) = STATE.lock() {
        s.visible = false;
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn own_foreground_rect() -> Option<(i32, i32, i32, i32)> {
    // SAFETY: standard Win32 foreground window query.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, &mut pid);
        if pid != GetCurrentProcessId() {
            return None;
        }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if GetClientRect(fg, &mut rc) == 0 {
            return None;
        }
        let mut tl = POINT { x: rc.left, y: rc.top };
        let mut br = POINT { x: rc.right, y: rc.bottom };
        ClientToScreen(fg, &mut tl);
        ClientToScreen(fg, &mut br);
        if br.x - tl.x < W + PAD_RIGHT || br.y - tl.y < H + PAD_BOTTOM {
            return None;
        }
        Some((tl.x, tl.y, br.x, br.y))
    }
}

/// Returns (min_x, max_x, min_y, max_y) inclusive of non-zero coverage pixels in the 2x mask.
fn mask_ink_bounds(mask: &[u32]) -> Option<(i32, i32, i32, i32)> {
    let mut min_x = SW;
    let mut max_x = -1;
    let mut min_y = SH;
    let mut max_y = -1;
    for y in 0..SH {
        let row = (y * SW) as usize;
        for x in 0..SW {
            if (mask[row + x as usize] & 0xFF) != 0 {
                if x < min_x { min_x = x; }
                if x > max_x { max_x = x; }
                if y < min_y { min_y = y; }
                if y > max_y { max_y = y; }
            }
        }
    }
    (max_x >= 0).then_some((min_x, max_x, min_y, max_y))
}

/// Composites a 2x supersampled grayscale mask into a 2x premultiplied BGRA buffer.
fn stamp_mask_2x(mask: &[u32], dst: &mut [u32], color: [u8; 3], opacity: u32, ox: i32, oy: i32) {
    let [cr, cg, cb] = [color[0] as u32, color[1] as u32, color[2] as u32];
    for y in 0..SH {
        let dy = y + oy;
        if dy < 0 || dy >= SH {
            continue;
        }
        let sy_off = (y * SW) as usize;
        let dy_off = (dy * SW) as usize;
        for x in 0..SW {
            let dx = x + ox;
            if dx < 0 || dx >= SW {
                continue;
            }
            let cov = (mask[sy_off + x as usize] & 0xFF) * opacity / 255;
            if cov == 0 {
                continue;
            }
            let idx = dy_off + dx as usize;
            let d = dst[idx];
            let da = (d >> 24) & 0xFF;
            let dr = (d >> 16) & 0xFF;
            let dg = (d >> 8) & 0xFF;
            let db = d & 0xFF;
            let inv = 255 - cov;
            let oa = (cov + da * inv / 255).min(255);
            let or = (cr * cov / 255 + dr * inv / 255).min(255);
            let og = (cg * cov / 255 + dg * inv / 255).min(255);
            let ob = (cb * cov / 255 + db * inv / 255).min(255);
            dst[idx] = (oa << 24) | (or << 16) | (og << 8) | ob;
        }
    }
}

fn fill_rect_2x(dst: &mut [u32], x0: i32, y0: i32, x1: i32, y1: i32, color: [u8; 3], alpha: u32) {
    let [cr, cg, cb] = [color[0] as u32, color[1] as u32, color[2] as u32];
    let x0 = x0.clamp(0, SW);
    let x1 = x1.clamp(0, SW);
    let y0 = y0.clamp(0, SH);
    let y1 = y1.clamp(0, SH);
    let inv = 255 - alpha;
    for y in y0..y1 {
        let row = (y * SW) as usize;
        for x in x0..x1 {
            let idx = row + x as usize;
            let d = dst[idx];
            let da = (d >> 24) & 0xFF;
            let dr = (d >> 16) & 0xFF;
            let dg = (d >> 8) & 0xFF;
            let db = d & 0xFF;
            let oa = (alpha + da * inv / 255).min(255);
            let or = (cr * alpha / 255 + dr * inv / 255).min(255);
            let og = (cg * alpha / 255 + dg * inv / 255).min(255);
            let ob = (cb * alpha / 255 + db * inv / 255).min(255);
            dst[idx] = (oa << 24) | (or << 16) | (og << 8) | ob;
        }
    }
}

/// 2x2 box downsample from premultiplied 2x buffer into final W x H DIB.
fn downsample_2x(src: &[u32], dst: &mut [u32]) {
    for y in 0..H {
        let sy0 = (y * 2 * SW) as usize;
        let sy1 = ((y * 2 + 1) * SW) as usize;
        let dy = (y * W) as usize;
        for x in 0..W {
            let sx = (x * 2) as usize;
            let p0 = src[sy0 + sx];
            let p1 = src[sy0 + sx + 1];
            let p2 = src[sy1 + sx];
            let p3 = src[sy1 + sx + 1];
            let a = (((p0 >> 24) & 0xFF) + ((p1 >> 24) & 0xFF) + ((p2 >> 24) & 0xFF) + ((p3 >> 24) & 0xFF) + 2) >> 2;
            let r = (((p0 >> 16) & 0xFF) + ((p1 >> 16) & 0xFF) + ((p2 >> 16) & 0xFF) + ((p3 >> 16) & 0xFF) + 2) >> 2;
            let g = (((p0 >> 8) & 0xFF) + ((p1 >> 8) & 0xFF) + ((p2 >> 8) & 0xFF) + ((p3 >> 8) & 0xFF) + 2) >> 2;
            let b = ((p0 & 0xFF) + (p1 & 0xFF) + (p2 & 0xFF) + (p3 & 0xFF) + 2) >> 2;
            dst[dy + x as usize] = (a << 24) | (r << 16) | (g << 8) | b;
        }
    }
}

unsafe fn create_dib(dc: HDC, w: i32, h: i32) -> (HBITMAP, *mut u32) {
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            biSizeImage: 0,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        },
        bmiColors: [unsafe { std::mem::zeroed() }],
    };
    let mut bits: *mut core::ffi::c_void = null_mut();
    let bmp = unsafe { CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
    (bmp, bits.cast())
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn thread_main() {
    // SAFETY: owns the layered overlay window and GDI resources on this dedicated thread.
    unsafe {
        let hinst = GetModuleHandleW(null());
        let cls_name = wide("VodkaGtaGaugeClass");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let hwnd = CreateWindowExW(
            ex_style,
            cls_name.as_ptr(),
            wide("VodkaGauge").as_ptr(),
            WS_POPUP,
            0,
            0,
            W,
            H,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }

        let dc = CreateCompatibleDC(null_mut());
        let mask_dc = CreateCompatibleDC(null_mut());
        let (dib, dib_bits) = create_dib(dc, W, H);
        let (mask_dib, mask_bits) = create_dib(mask_dc, SW, SH);
        if dib.is_null() || mask_dib.is_null() || dib_bits.is_null() || mask_bits.is_null() {
            if !dib.is_null() { DeleteObject(dib); }
            if !mask_dib.is_null() { DeleteObject(mask_dib); }
            DeleteDC(dc);
            DeleteDC(mask_dc);
            return;
        }
        let _old_dib = SelectObject(dc, dib);
        let _old_mask_dib = SelectObject(mask_dc, mask_dib);

        let font_name = wide("Segoe UI");
        // 2x supersampled font sizes for smooth, razor-sharp edges
        let font_speed = CreateFontW(-36, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, font_name.as_ptr());
        let font_unit = CreateFontW(-12, 0, 0, 0, FW_SEMIBOLD as i32, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, font_name.as_ptr());
        let font_gear = CreateFontW(-30, 0, 0, 0, FW_BOLD as i32, 0, 0, 0, 0, 0, 0, ANTIALIASED_QUALITY as u32, 0, font_name.as_ptr());
        SetBkMode(mask_dc, TRANSPARENT as i32);
        SetTextColor(mask_dc, 0x00FF_FFFF as COLORREF);

        let ss_len = (SW * SH) as usize;
        let out_len = (W * H) as usize;
        let mut ss_buf = vec![0u32; ss_len];
        let mut last_state = GaugeState::default();
        let mut last_pos = (-1i32, -1i32);
        let mut is_shown = false;
        let t0 = Instant::now();
        let mut last_pulse = false;

        loop {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let state = STATE.lock().map(|s| *s).unwrap_or_default();
            let fg_rect = if state.visible { own_foreground_rect() } else { None };

            let Some((_, _, right, bottom)) = fg_rect else {
                if is_shown {
                    ShowWindow(hwnd, SW_HIDE);
                    is_shown = false;
                }
                std::thread::sleep(Duration::from_millis(35));
                continue;
            };

            let dst_x = right - W - PAD_RIGHT;
            let dst_y = bottom - H - PAD_BOTTOM;

            let shift_zone = !state.refused && state.rpm_share >= 0.92;
            let pulse = shift_zone && ((t0.elapsed().as_millis() / 95) % 2 == 0);
            let need_redraw = !is_shown || state != last_state || pulse != last_pulse;
            let need_move = !is_shown || (dst_x, dst_y) != last_pos;

            if need_redraw {
                let dst = std::slice::from_raw_parts_mut(dib_bits, out_len);
                let mask = std::slice::from_raw_parts_mut(mask_bits, ss_len);
                ss_buf.fill(0);

                // RPM bar bounds (left edge = bar_x0, right/max edge = bar_x1)
                let bar_x0 = 4 * SS;
                let bar_x1 = 104 * SS;
                let bar_w = bar_x1 - bar_x0;
                let bar_y0 = 24 * SS;
                let bar_y1 = 26 * SS;
                let base_y = bar_y0 - 4 * SS;

                // 1. Speed (Sand) — flush left with bar_x0
                let speed_val = if state.mph {
                    ((state.speed_kmh as f32) * 0.621_371).round() as u32
                } else {
                    state.speed_kmh
                };
                let spd_str = format!("{}", speed_val.min(999));
                mask.fill(0);
                SelectObject(mask_dc, font_speed);
                let sw = spd_str.encode_utf16().collect::<Vec<u16>>();
                TextOutW(mask_dc, 4 * SS, 2 * SS, sw.as_ptr(), sw.len() as i32);
                let spd_right_x = if let Some((min_x, max_x, _, max_y)) = mask_ink_bounds(mask) {
                    let ox = bar_x0 - min_x;
                    let oy = base_y - max_y;
                    stamp_mask_2x(mask, &mut ss_buf, [6, 12, 16], 150, ox + 2, oy + 2);
                    stamp_mask_2x(mask, &mut ss_buf, COL_SAND, 242, ox, oy);
                    bar_x0 + (max_x - min_x) + 1
                } else {
                    bar_x0
                };

                // 2. Unit "km/h" or "mph" (same Sand, smaller/softer SI unit tucked right next to speed)
                mask.fill(0);
                SelectObject(mask_dc, font_unit);
                let unit_str = if state.mph { "mph" } else { "km/h" };
                let uw = unit_str.encode_utf16().collect::<Vec<u16>>();
                TextOutW(mask_dc, 4 * SS, 2 * SS, uw.as_ptr(), uw.len() as i32);
                if let Some((min_x, _, _, max_y)) = mask_ink_bounds(mask) {
                    let ox = spd_right_x + 2 * SS - min_x;
                    let oy = base_y - max_y;
                    stamp_mask_2x(mask, &mut ss_buf, [6, 12, 16], 120, ox + 1, oy + 1);
                    stamp_mask_2x(mask, &mut ss_buf, COL_SAND, 195, ox, oy);
                }

                // 3. Gear (Vice City Pink; Amber in R; Coral on shift-pulse / refuse) — flush right with bar_x1
                let gear_str = match state.gear {
                    -1 => "R".to_owned(),
                    0 => "N".to_owned(),
                    g => g.to_string(),
                };
                let gear_color = if state.refused || pulse {
                    COL_CORAL
                } else if state.gear == -1 {
                    COL_AMBER
                } else if state.rpm_share >= 0.88 {
                    COL_CORAL
                } else {
                    COL_VICE_PINK
                };
                mask.fill(0);
                SelectObject(mask_dc, font_gear);
                let gw = gear_str.encode_utf16().collect::<Vec<u16>>();
                TextOutW(mask_dc, 4 * SS, 2 * SS, gw.as_ptr(), gw.len() as i32);
                if let Some((_, max_x, _, max_y)) = mask_ink_bounds(mask) {
                    let ox = bar_x1 - max_x;
                    let oy = base_y - max_y;
                    stamp_mask_2x(mask, &mut ss_buf, [6, 12, 16], 150, ox + 2, oy + 2);
                    stamp_mask_2x(mask, &mut ss_buf, gear_color, 245, ox, oy);
                }

                // Razor-thin 2px RPM bar (4px in 2x space) — unchanged
                fill_rect_2x(&mut ss_buf, bar_x0, bar_y0, bar_x1, bar_y1, COL_TRACK, 120);

                if state.refused || pulse {
                    fill_rect_2x(&mut ss_buf, bar_x0, bar_y0 - 1, bar_x1, bar_y1 + 1, COL_CORAL, 240);
                } else {
                    let fill_w = (state.rpm_share.clamp(0.0, 1.0) * bar_w as f32).round() as i32;
                    let amber_x = bar_x0 + (0.72 * bar_w as f32).round() as i32;
                    let red_x = bar_x0 + (0.88 * bar_w as f32).round() as i32;
                    let end_x = (bar_x0 + fill_w).min(bar_x1);
                    if end_x > bar_x0 {
                        let o_end = end_x.min(amber_x);
                        if o_end > bar_x0 {
                            fill_rect_2x(&mut ss_buf, bar_x0, bar_y0, o_end, bar_y1, COL_OCEAN, 225);
                        }
                        if end_x > amber_x {
                            let a_end = end_x.min(red_x);
                            if a_end > amber_x {
                                fill_rect_2x(&mut ss_buf, amber_x, bar_y0, a_end, bar_y1, COL_AMBER, 235);
                            }
                        }
                        if end_x > red_x {
                            fill_rect_2x(&mut ss_buf, red_x, bar_y0, end_x, bar_y1, COL_CORAL, 245);
                        }
                    }
                    // Tiny redline tick
                    fill_rect_2x(&mut ss_buf, red_x, bar_y0 - 2, red_x + 2, bar_y1 + 2, COL_CORAL, 195);
                }

                downsample_2x(&ss_buf, dst);

                let dst_pt = POINT { x: dst_x, y: dst_y };
                let src_pt = POINT { x: 0, y: 0 };
                let sz = SIZE { cx: W, cy: H };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                UpdateLayeredWindow(hwnd, null_mut(), &dst_pt, &sz, dc, &src_pt, 0, &blend, ULW_ALPHA);
                last_state = state;
                last_pulse = pulse;
                last_pos = (dst_x, dst_y);
            } else if need_move {
                SetWindowPos(hwnd, HWND_TOPMOST, dst_x, dst_y, W, H, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
                last_pos = (dst_x, dst_y);
            }

            if !is_shown {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                is_shown = true;
            }

            std::thread::sleep(Duration::from_millis(28)); // smooth bar/pulse
        }
    }
}
