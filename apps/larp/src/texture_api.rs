//! Live texture overrides for native mods (`larp_gpu::texture_override`),
//! exported by name (`build.rs`): a mod finds them with `GetProcAddress` on
//! the process's own module.
//!
//! The same exports, under the same names, in every larp-based runner that
//! takes them, so one mod works on all of them. A texture is named by its
//! content: `path`, the hash of its mip file's path (the file record's
//! +0x24), and `index`, its texinfo's index in that file. An id list is
//! `count` (path, index) pairs, `2 * count` u32s.

use larp_gpu::texture_override as tex;

/// The version of these exports. A mod checks it before it calls anything
/// else, and leaves them alone if it is not one it knows.
pub const VERSION: u32 = 2;

/// The version of these exports ([`VERSION`]). 1 was a test build's
/// one-texture form, never released.
#[unsafe(no_mangle)]
pub extern "C" fn larp_texture_api_version() -> u32 {
    VERSION
}

/// One texture of [`larp_texture_list`].
#[repr(C)]
pub struct LarpTexture {
    pub path: u32,
    pub index: u32,
    pub width: u32,
    pub height: u32,
    /// Its DXGI format.
    pub format: u32,
    /// 1 if an override paints it now.
    pub overridden: u32,
}

/// The id list `ids` of `count` pairs, or none if it can't be one.
///
/// # Safety
/// `ids` points to `2 * count` readable u32s.
unsafe fn id_list(ids: *const u32, count: u32) -> Option<Vec<(u32, u32)>> {
    if ids.is_null() || count > 1 << 20 {
        return None;
    }
    // SAFETY: the caller's.
    let flat = unsafe { std::slice::from_raw_parts(ids, 2 * count as usize) };
    Some(flat.chunks_exact(2).map(|p| (p[0], p[1])).collect())
}

/// Writes the streamed textures on the card now that an override can paint
/// (plain 2D textures), `min` to `max` texels on their longer side, to `out`
/// (at most `most` of them), sorted by (path, index). The number there are,
/// which may be more than `most`.
///
/// # Safety
/// `out` points to `most` writable [`LarpTexture`]s (or is null with `most` 0).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn larp_texture_list(
    min: u32,
    max: u32,
    out: *mut LarpTexture,
    most: u32,
) -> i32 {
    let all = tex::texture_list(min, max);
    if !out.is_null() {
        for (i, t) in all.iter().take(most as usize).enumerate() {
            // SAFETY: the caller's.
            unsafe {
                out.add(i).write(LarpTexture {
                    path: t.path,
                    index: t.index,
                    width: t.width,
                    height: t.height,
                    format: t.format,
                    overridden: u32::from(t.overridden),
                });
            }
        }
    }
    i32::try_from(all.len()).unwrap_or(i32::MAX)
}

/// Paints the `count` streamed textures `ids` with an image, now and whenever
/// a copy of them comes onto the card, until [`larp_texture_clear`]. `rgba`:
/// `width` x `height` RGBA rows, top first (a 1x1 image paints one colour).
/// Up to 192 ids are painted now; more are painted over the next frames. The
/// number of textures on the card painted now, or -1 if refused.
///
/// # Safety
/// `ids` points to `2 * count` readable u32s, `rgba` to `width * height * 4`
/// readable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn larp_texture_override(
    ids: *const u32,
    count: u32,
    rgba: *const u8,
    width: u32,
    height: u32,
) -> i32 {
    if rgba.is_null() || width == 0 || height == 0 || width > 8192 || height > 8192 {
        return -1;
    }
    // SAFETY: the caller's.
    let Some(ids) = (unsafe { id_list(ids, count) }) else {
        return -1;
    };
    // SAFETY: the caller's.
    let bytes =
        unsafe { std::slice::from_raw_parts(rgba, (width as usize) * (height as usize) * 4) };
    match tex::texture_override(&ids, bytes, width, height) {
        Some(n) => i32::try_from(n).unwrap_or(i32::MAX),
        None => -1,
    }
}

/// Takes the overrides of the `count` textures `ids` away; the textures on
/// the card get their own texels back. The number of them that had one, or
/// -1 if refused.
///
/// # Safety
/// `ids` points to `2 * count` readable u32s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn larp_texture_clear(ids: *const u32, count: u32) -> i32 {
    // SAFETY: the caller's.
    let Some(ids) = (unsafe { id_list(ids, count) }) else {
        return -1;
    };
    i32::try_from(tex::texture_clear(&ids)).unwrap_or(i32::MAX)
}
