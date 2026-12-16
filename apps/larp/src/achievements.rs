//! Runtime detours for the title's achievement manager and statically-linked
//! XSAPI achievement APIs (`larp_game::hooks::Achievements`).
//!
//! Two complementary layers are wired so achievements register, persist, and
//! pop reliably while offline:
//! 1. Title manager hooks (`init_table`, `queue_update`) discover the full
//!    achievement table at boot, hydrate previously unlocked entries back into
//!    the title's memory, and capture every progress update and unlock
//!    regardless of online service state.
//! 2. XSAPI hooks (`XblAchievementsUpdateAchievementForTitleIdAsync`,
//!    `XblAchievementsGetAchievementsForTitleIdAsync` and its result/close
//!    helpers) fulfill async Xbox Live achievement requests locally from
//!    `larp_hle::achievements` instead of failing against blocked HTTP hosts.

use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

use larp_hle::achievements::{self, TableEntryDef};
use larp_hle::modules::xasync::{self, AsyncBlock, E_INVALIDARG};
use larp_hle::modules::xgameruntime::{HRESULT, S_OK};

/// Exact 40-byte `rlAchievementInfo` layout in the title's static table
/// (`title + 0x713_4028` on Series X 1.0.2.1).
#[repr(C)]
struct RlAchievementInfo {
    _reserved0: u64,
    name_hash: u32,
    index: u32,
    xbox_id: u32,
    percent: u32,
    progress: u32,
    max_progress: u32,
    achieved: u8,
    _pad: [u8; 7],
}
const _: () = assert!(std::mem::size_of::<RlAchievementInfo>() == 40);

/// Exact 24-byte `XblAchievementRequirement` layout read by the title's
/// `rlReadTask::ProcessSuccess` (`+0x08` current value, `+0x10` target value).
#[repr(C)]
struct XblAchievementRequirementRaw {
    id: *const c_char,
    current_progress_value: *const c_char,
    target_progress_value: *const c_char,
}
const _: () = assert!(std::mem::size_of::<XblAchievementRequirementRaw>() == 24);

/// Exact 200-byte (`0xC8`) `XblAchievement` layout read by the title's
/// `rlReadTask::ProcessSuccess` and `XblAchievementsResultGetAchievements`.
#[repr(C)]
struct XblAchievementRaw {
    id: *const c_char,                                    // +0x00
    service_configuration_id: *const c_char,              // +0x08
    name: *const c_char,                                  // +0x10
    title_associations: *const c_void,                    // +0x18
    title_associations_count: usize,                      // +0x20
    progress_state: u32,                                  // +0x28 (1=Achieved, 2=NotStarted, 3=InProgress)
    _pad2c: u32,                                          // +0x2C
    requirements: *const XblAchievementRequirementRaw,    // +0x30
    requirements_count: usize,                            // +0x38
    _rest: [u8; 200 - 0x40],                              // +0x40..0xC8
}
const _: () = assert!(std::mem::size_of::<XblAchievementRaw>() == 200);

/// Local result object returned through `XblAchievementsGetAchievementsForTitleIdResult`
/// and freed by `XblAchievementsResultCloseHandle`.
struct LocalAchievementsResult {
    _strings: Vec<CString>,
    _reqs: Vec<XblAchievementRequirementRaw>,
    items: Vec<XblAchievementRaw>,
}

impl LocalAchievementsResult {
    fn from_snapshot(snap: &achievements::Snapshot, unlocked_only: bool) -> Box<Self> {
        let filtered: Vec<_> = snap
            .records
            .iter()
            .filter(|r| !unlocked_only || r.unlocked)
            .collect();

        // Pre-allocate all CStrings first so none ever reallocate while referenced.
        let mut strings: Vec<CString> = Vec::with_capacity(filtered.len() * 4 + 2);
        let empty_idx = strings.len();
        strings.push(CString::new("").unwrap());

        struct Indices {
            id: usize,
            title: usize,
            cur: Option<usize>,
            target: Option<usize>,
            state: u32,
        }

        let mut meta = Vec::with_capacity(filtered.len());
        let mut req_count = 0usize;
        for rec in &filtered {
            let id_idx = strings.len();
            strings.push(CString::new(rec.id.as_str()).unwrap_or_else(|_| CString::new("0").unwrap()));
            let title_idx = strings.len();
            let clean_title: String = rec.display_title().chars().filter(|&c| c != '\0').collect();
            strings.push(CString::new(clean_title).unwrap_or_else(|_| CString::new("").unwrap()));

            let (state, cur, target) = if rec.unlocked {
                (1u32, None, None)
            } else if rec.percent > 0 || rec.progress > 0 {
                let c_idx = strings.len();
                strings.push(CString::new(rec.progress.to_string()).unwrap());
                let t_idx = strings.len();
                strings.push(CString::new(rec.max_progress.max(1).to_string()).unwrap());
                req_count += 1;
                (3u32, Some(c_idx), Some(t_idx))
            } else {
                (2u32, None, None)
            };
            meta.push(Indices { id: id_idx, title: title_idx, cur, target, state });
        }

        let empty_ptr = strings[empty_idx].as_ptr();
        let mut reqs = Vec::with_capacity(req_count);
        for m in &meta {
            if let (Some(c), Some(t)) = (m.cur, m.target) {
                reqs.push(XblAchievementRequirementRaw {
                    id: empty_ptr,
                    current_progress_value: strings[c].as_ptr(),
                    target_progress_value: strings[t].as_ptr(),
                });
            }
        }

        let mut items = Vec::with_capacity(meta.len());
        let mut req_cursor = 0usize;
        for m in &meta {
            let (req_ptr, count) = if m.cur.is_some() {
                // SAFETY: `reqs` has exact capacity and will not reallocate again.
                let ptr = unsafe { reqs.as_ptr().add(req_cursor) };
                req_cursor += 1;
                (ptr, 1usize)
            } else {
                (std::ptr::null(), 0usize)
            };
            items.push(XblAchievementRaw {
                id: strings[m.id].as_ptr(),
                service_configuration_id: empty_ptr,
                name: strings[m.title].as_ptr(),
                title_associations: std::ptr::null(),
                title_associations_count: 0,
                progress_state: m.state,
                _pad2c: 0,
                requirements: req_ptr,
                requirements_count: count,
                _rest: [0u8; 200 - 0x40],
            });
        }

        Box::new(Self { _strings: strings, _reqs: reqs, items })
    }
}

static TABLE_BASE: AtomicUsize = AtomicUsize::new(0);
static TABLE_COUNT: AtomicUsize = AtomicUsize::new(0);

static INIT_TABLE_ORIG: AtomicUsize = AtomicUsize::new(0);
static QUEUE_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static XBL_UPDATE_ORIG: AtomicUsize = AtomicUsize::new(0);
static XBL_GET_ORIG: AtomicUsize = AtomicUsize::new(0);
static XBL_GET_RESULT_ORIG: AtomicUsize = AtomicUsize::new(0);
static XBL_RESULT_GET_ORIG: AtomicUsize = AtomicUsize::new(0);
static XBL_RESULT_CLOSE_ORIG: AtomicUsize = AtomicUsize::new(0);

static XBL_UPDATE_ID: u8 = 0;
static XBL_GET_ID: u8 = 0;

/// Loads persisted achievements and installs the title's achievement detours
/// before the title's main thread starts.
pub fn install(blake3_hex: &str, base: usize) {
    let title = larp_hle::runtime::title();
    achievements::load(title.achievements_file(), title.id);

    let Some(spec) = larp_game::hooks::hooks(blake3_hex).and_then(|h| h.achievements) else {
        tracing::debug!("hook: achievements unavailable for this build (generic HLE only)");
        return;
    };

    TABLE_BASE.store(base + spec.table_rva, Ordering::Release);
    TABLE_COUNT.store(spec.table_count, Ordering::Release);

    let hooks: &[(&str, larp_game::hooks::Function, usize, &AtomicUsize)] = &[
        ("init_table", spec.init_table, init_table_detour as *const () as usize, &INIT_TABLE_ORIG),
        ("queue_update", spec.queue_update, queue_update_detour as *const () as usize, &QUEUE_UPDATE_ORIG),
        ("XblAchievementsUpdateAchievementForTitleIdAsync", spec.xbl_update_async, xbl_update_async_detour as *const () as usize, &XBL_UPDATE_ORIG),
        ("XblAchievementsGetAchievementsForTitleIdAsync", spec.xbl_get_async, xbl_get_async_detour as *const () as usize, &XBL_GET_ORIG),
        ("XblAchievementsGetAchievementsForTitleIdResult", spec.xbl_get_result, xbl_get_result_detour as *const () as usize, &XBL_GET_RESULT_ORIG),
        ("XblAchievementsResultGetAchievements", spec.xbl_result_get, xbl_result_get_detour as *const () as usize, &XBL_RESULT_GET_ORIG),
        ("XblAchievementsResultCloseHandle", spec.xbl_result_close, xbl_result_close_detour as *const () as usize, &XBL_RESULT_CLOSE_ORIG),
    ];

    let mut installed = 0usize;
    for &(name, f, detour, orig) in hooks {
        // SAFETY: `spec` is verified for this build hash and no title threads run yet.
        match unsafe { larp_loader::detour(base + f.rva, f.entry, f.rip_relative, detour, orig) } {
            Ok(()) => installed += 1,
            Err(error) => tracing::warn!(name, %error, "hook: achievements detour failed"),
        }
    }
    tracing::info!(
        installed,
        total = hooks.len(),
        table_count = spec.table_count,
        "hook: achievements system active"
    );
}

extern "system" fn init_table_detour() -> u64 {
    type Original = extern "system" fn() -> u64;
    // SAFETY: installed detour trampoline for the title's table initializer.
    let orig: Original = unsafe { std::mem::transmute(INIT_TABLE_ORIG.load(Ordering::Acquire)) };
    let ret = orig();

    let table_addr = TABLE_BASE.load(Ordering::Acquire);
    let count = TABLE_COUNT.load(Ordering::Acquire);
    if table_addr != 0 && count > 0 {
        let ptr = table_addr as *mut RlAchievementInfo;
        let mut defs = Vec::with_capacity(count);
        for i in 0..count {
            // SAFETY: `table_addr` holds `count` valid 40-byte entries in `.data`.
            let entry = unsafe { &*ptr.add(i) };
            defs.push(TableEntryDef {
                index: entry.index,
                xbox_id: entry.xbox_id,
                max_progress: entry.max_progress,
                name_hash: entry.name_hash,
            });
        }
        let hydrated = achievements::register_table(&defs);
        for h in &hydrated {
            if (h.index as usize) < count {
                // SAFETY: bounds checked above.
                let entry = unsafe { &mut *ptr.add(h.index as usize) };
                entry.percent = h.percent.min(100);
                entry.progress = h.progress.min(entry.max_progress.max(1));
                entry.achieved = u8::from(h.unlocked);
            }
        }
        tracing::info!(
            registered = defs.len(),
            hydrated = hydrated.len(),
            "achievements: title table registered and hydrated"
        );
    }

    ret
}

extern "system" fn queue_update_detour(
    index: u32,
    entry: *mut RlAchievementInfo,
    delay_ms: u16,
) -> u64 {
    type Original = extern "system" fn(u32, *mut RlAchievementInfo, u16) -> u64;
    // SAFETY: installed detour trampoline for `CPlayerAchievementMgr::QueueUpdate`.
    let orig: Original = unsafe { std::mem::transmute(QUEUE_UPDATE_ORIG.load(Ordering::Acquire)) };
    let ret = orig(index, entry, delay_ms);

    if !entry.is_null() {
        // SAFETY: the title passes a pointer into its 55-entry achievement table.
        let rec = unsafe { &mut *entry };
        let xbox_id = rec.xbox_id;
        let name_hash = rec.name_hash;
        let percent = rec.percent;
        let progress = rec.progress;
        let max_progress = rec.max_progress;

        // Offline the async flush never runs `ProcessSuccess`, so set `achieved`
        // right away once 100% is reached so `HAS_ACHIEVEMENT_BEEN_PASSED` agrees.
        if percent >= 100 && rec.achieved == 0 {
            rec.achieved = 1;
            rec.progress = max_progress.max(1);
        }

        achievements::record_game_update(index, xbox_id, name_hash, percent, progress, max_progress);

        // Keep Platinum slot 0 hydrated in-memory if all other achievements are unlocked.
        let table_addr = TABLE_BASE.load(Ordering::Acquire);
        let count = TABLE_COUNT.load(Ordering::Acquire);
        if percent >= 100 && table_addr != 0 && count > 1 {
            let base_ptr = table_addr as *mut RlAchievementInfo;
            // SAFETY: `table_addr` points to `count` valid entries.
            let plat = unsafe { &mut *base_ptr };
            if plat.xbox_id == achievements::store::PLATINUM_XBOX_ID && plat.achieved == 0 {
                let all_done = (1..count).all(|i| unsafe { (*base_ptr.add(i)).achieved != 0 });
                if all_done {
                    plat.achieved = 1;
                    plat.percent = 100;
                    plat.progress = plat.max_progress.max(1);
                }
            }
        }
    }

    ret
}

#[allow(clippy::too_many_arguments)]
extern "system" fn xbl_update_async_detour(
    _context: *const c_void,
    _xuid: u64,
    _title_id: u32,
    scid: *const c_char,
    achievement_id: *const c_char,
    percent_complete: u32,
    async_block: *mut AsyncBlock,
) -> HRESULT {
    if scid.is_null() || achievement_id.is_null() || async_block.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null; XSAPI passes a NUL-terminated ASCII ID string.
    let id = unsafe { CStr::from_ptr(achievement_id) }.to_string_lossy();
    achievements::record_xbl_update(&id, percent_complete);
    xasync::finished(async_block, (&raw const XBL_UPDATE_ID).cast(), S_OK)
}

#[allow(clippy::too_many_arguments)]
extern "system" fn xbl_get_async_detour(
    _context: *const c_void,
    _xuid: u64,
    _title_id: u32,
    _ach_type: u32,
    unlocked_only: bool,
    _order_by: u32,
    _skip_items: u32,
    _max_items: u32,
    async_block: *mut AsyncBlock,
) -> HRESULT {
    if async_block.is_null() {
        return E_INVALIDARG;
    }
    let snap = achievements::snapshot();
    let result = LocalAchievementsResult::from_snapshot(&snap, unlocked_only);
    let handle = Box::into_raw(result) as usize;
    let hr = xasync::finished_with(
        async_block,
        (&raw const XBL_GET_ID).cast(),
        Ok(xasync::bytes(handle)),
    );
    if hr < 0 {
        // SAFETY: `finished_with` failed before handing out the handle.
        drop(unsafe { Box::from_raw(handle as *mut LocalAchievementsResult) });
    }
    hr
}

extern "system" fn xbl_get_result_detour(
    async_block: *mut AsyncBlock,
    out_result: *mut usize,
) -> HRESULT {
    if async_block.is_null() || out_result.is_null() {
        return E_INVALIDARG;
    }
    xasync::result::<usize>(async_block, (&raw const XBL_GET_ID).cast(), out_result)
}

extern "system" fn xbl_result_get_detour(
    result_handle: *const LocalAchievementsResult,
    out_achievements: *mut *const XblAchievementRaw,
    out_count: *mut usize,
) -> HRESULT {
    if result_handle.is_null() || out_achievements.is_null() || out_count.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: `result_handle` was allocated by `xbl_get_async_detour` and not yet closed.
    let res = unsafe { &*result_handle };
    // SAFETY: checked non-null output pointers.
    unsafe {
        out_achievements.write(res.items.as_ptr());
        out_count.write(res.items.len());
    }
    S_OK
}

extern "system" fn xbl_result_close_detour(result_handle: *mut LocalAchievementsResult) {
    if !result_handle.is_null() {
        // SAFETY: `result_handle` was created with `Box::into_raw` in `xbl_get_async_detour`.
        drop(unsafe { Box::from_raw(result_handle) });
    }
}
