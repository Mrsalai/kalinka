//! The engine's making of textures and views, taken over where it happens
//! (`larp_gpu::native::texture`, `larp_gpu::native::view`, whose notes say what
//! the objects hold and which rule each class of texture has).
//!
//! `LARP_NATIVE_VIEWS=1|check`: the makers of shader and unordered views
//! (`00164EE0`, `016475F0`) are replaced; those of targets and depth views
//! (`00CC2960`, `014A6940`) run and are told.
//!
//! `LARP_NATIVE_TEXTURES=1|check`: the creation (`0193DE10`) makes what only the
//! card uses without console memory and what it is given bytes for in memory of
//! ours, and the engine's free (`001086B0`) takes
//! the address such a texture has back. Everything else runs as it was.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Acquire, Ordering::Release};

use larp_hle::native::texture::{self, Asked, Shape, WORDS};
use larp_hle::native::view;

use crate::compute::{engine, get, put};

const SHADER_VIEW: usize = 0x16_4EE0;
const UNORDERED_VIEW: usize = 0x164_75F0;
const TARGET_VIEW: usize = 0xCC_2960;
const DEPTH_VIEW: usize = 0x14A_6940;
const CREATE: usize = 0x193_DE10;
const FREE: usize = 0x10_86B0;

static ORIGINAL: [AtomicUsize; 6] = [const { AtomicUsize::new(0) }; 6];

static CREATES: AtomicBool = AtomicBool::new(false);
/// Whether the engine's creation is hooked here.
pub(crate) fn creates() -> bool {
    CREATES.load(Acquire)
}

extern "system" fn shader_view(resource: usize, desc: *const u8, slot: u64) {
    // SAFETY: called as the engine calls its function.
    unsafe { view::make(resource, desc, slot, false) }
}

extern "system" fn unordered_view(resource: usize, desc: *const u8, slot: u64) {
    // SAFETY: as above.
    unsafe { view::make(resource, desc, slot, true) }
}

/// Runs the engine's maker `which`, then tells of the view it left in `object`.
unsafe fn target_view(which: usize, object: usize, range: usize) -> u64 {
    // SAFETY: by the caller, the engine's arguments; its function as it was.
    unsafe {
        let original: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(ORIGINAL[which].load(Acquire));
        let result = original(object, range);
        view::target_made(get(object + view::TARGET_SLOT), which == 3);
        result
    }
}

extern "system" fn colour_view(object: usize, range: usize) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe { target_view(2, object, range) }
}

extern "system" fn depth_view(object: usize, range: usize) -> u64 {
    // SAFETY: as above.
    unsafe { target_view(3, object, range) }
}

/// Whether the chain of attributes at `node` has one of kind 2.
///
/// # Safety
/// `node` is 0 or an attribute of a texture of the engine's.
unsafe fn shares(mut node: usize) -> bool {
    while node != 0 {
        // SAFETY: by the contract; the low 3 bits of its first word are its
        // kind, the rest the next.
        let word = unsafe { get::<usize>(node) };
        if word & 7 == 2 {
            return true;
        }
        node = word & !7;
    }
    false
}

/// # Safety
/// The arguments of the engine's creation.
unsafe fn asked(object: usize, given: usize) -> Asked {
    // SAFETY: by the contract.
    unsafe {
        let of = |at: usize| given != 0 && get::<u64>(given + at) != 0;
        Asked {
            bind: get(object + 0xE),
            mem_flags: get(object + 0x10),
            shape: Shape(get(object + 0x38)),
            shares: shares(get(object + 0x30)),
            bytes: of(0),
            memory: of(0x10),
            loaded: given != 0 && larp_hle::mips::is_handle(get(given + 0x10)),
            finished: given != 0 && get::<u32>(given + 0x20) != 0,
        }
    }
}

/// What a target or a depth texture is cleared to, as the creation takes it: its
/// format, then what lies behind its layouts in the engine's table: four floats,
/// or a depth and one byte of stencil.
///
/// # Safety
/// `object` is a texture of the engine's bound as a target or as `depth`.
unsafe fn cleared_to(object: usize, format: u8, depth: bool) -> Option<[u32; 5]> {
    const STATED: usize = 0xA94_3AC0;
    // SAFETY: by the contract; the texture's entry is there from its number on.
    unsafe {
        let number = usize::from(get::<u16>(object + 0x12));
        if number == 0 {
            return None;
        }
        let stated = get::<usize>(get::<usize>(engine(STATED)) + 8 * (number - 1));
        let layouts = usize::from(get::<u16>(stated + 0x80));
        let [a, b, c, d] = get::<[u32; 4]>(stated + 0x84 + 0x60 * layouts);
        Some(if depth { [u32::from(format), a, b & 0xFF, 0, 0] } else { [u32::from(format), a, b, c, d] })
    }
}

/// # Safety
/// `object` is a texture of the engine's that is `asked` for.
unsafe fn native(object: usize, given: usize, asked: &Asked) -> bool {
    /// `layout(bind, 0)`: the layout a texture is made in.
    const LAYOUT: usize = 0x1F7_5BA0;
    const RESOURCE_IID: usize = 0x63F_A690;
    const TARGET: u16 = 0x20;
    const DEPTH: u16 = 0x40;
    const OWNS: u16 = 4;
    /// `tile(memory, rows, shape, description)`: the bytes a texture begins with.
    const TILE: usize = 0x16F_7100;
    const DESCRIBE: usize = 0x4EC_C7F0;
    const MEASURE: usize = 0x51F_BDD0;
    // SAFETY: by the contract; the engine's function of two arguments.
    unsafe {
        // (A target first, as the engine asks.)
        let clear = if asked.bind & (TARGET | DEPTH) != 0 {
            match cleared_to(object, asked.shape.format(), asked.bind & TARGET == 0) {
                Some(clear) => Some(clear),
                None => return false,
            }
        } else {
            None
        };
        let layout: extern "system" fn(u32, u32) -> u32 = std::mem::transmute(engine(LAYOUT));
        let layout = layout(u32::from(asked.bind), 0);
        // (Where the engine keeps no layouts it describes the bytes' tiling so.)
        let desc = if asked.bytes && get::<u16>(object + 0x12) == 0 {
            let describe: extern "system" fn(*mut u32, usize, u32, u32) -> u64 = std::mem::transmute(engine(DESCRIBE));
            let mut desc = [0u32; 16];
            describe(desc.as_mut_ptr(), object + 0x38, u32::from(asked.bind), 1);
            // (Measured, as the engine does before it tiles: that completes it.)
            let measure: extern "system" fn(*mut u64, *mut u32) -> u64 = std::mem::transmute(engine(MEASURE));
            measure([0u64; 2].as_mut_ptr(), desc.as_mut_ptr());
            std::array::from_fn(|i| desc[i])
        } else {
            texture::describe(&asked.shape, asked.bind)
        };
        let tile: extern "system" fn(usize, u64, usize, *const u32) -> u64 = std::mem::transmute(engine(TILE));
        let fill = |memory: usize, desc: &[u32; WORDS]| _ = tile(memory, get(given), object + 0x38, desc.as_ptr());
        let Some(resource) = texture::make(asked, desc, layout, clear, engine(RESOURCE_IID) as *const u8, fill) else { return false };
        // As the engine's creation leaves them.
        put(object + 0x18, 0u64);
        put(object + 0x20, resource);
        put(object + 0x10, asked.mem_flags | OWNS);
        true
    }
}

extern "system" fn create(object: usize, given: usize) -> u64 {
    // SAFETY: called as the engine calls its function.
    unsafe {
        let asked = asked(object, given);
        let way = texture::way(&asked);
        let on = texture::mode() == texture::Mode::On;
        if on && way.is_ok() {
            let made = native(object, given, &asked);
            texture::counted(&asked, if made { Ok(()) } else { Err(texture::Why::Refused) });
            if made {
                return 1;
            }
        } else {
            texture::counted(&asked, way);
        }
        let made = if crate::seam::way() == crate::seam::Way::Ours {
            crate::creation::create(object, given)
        } else {
            let original: extern "system" fn(usize, usize) -> u64 = std::mem::transmute(ORIGINAL[4].load(Acquire));
            original(object, given)
        };
        let resource = get::<usize>(object + 0x20);
        // (One that is native was made in vain only where it is checked.)
        if !on && way.is_ok() && made as u8 != 0 && resource != 0 {
            let mut theirs = [0u32; WORDS];
            let describe: extern "system" fn(usize, *mut u32) = std::mem::transmute(larp_hle::native::method(resource, 0x50));
            describe(resource, theirs.as_mut_ptr());
            texture::compare(&asked, &theirs);
        }
        made
    }
}

extern "system" fn free(kind: u64, memory: u64) -> u64 {
    if texture::freed(memory) {
        return 0;
    }
    // SAFETY: the engine's function as it was, with its arguments.
    let original: extern "system" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(ORIGINAL[5].load(Acquire)) };
    original(kind, memory)
}

/// Addresses with no memory, for [`texture::open`], below the 40 bits a view's
/// record has room for.
fn reserve() -> bool {
    const SIZE: usize = 32 << 30;
    const MEM_RESERVE: u32 = 0x2000;
    const PAGE_READWRITE: u32 = 4;
    let at = larp_hle::modules::xmem::XMemVirtualAlloc(std::ptr::null_mut(), SIZE, MEM_RESERVE, 0x21, PAGE_READWRITE) as usize;
    if at == 0 || (at + SIZE) >> 40 != 0 {
        tracing::error!("native textures: off, no addresses for them ({at:#x})");
        return false;
    }
    texture::open(at, SIZE);
    true
}

/// Places the hooks the run asked for. Call before the title runs.
pub fn install(hash: &str, base: usize) {
    if larp_hle::native::counts_readiness() {
        texture::watch(base);
    }
    let (views, textures) = (view::mode() != view::Mode::Off, texture::mode());
    if !views && textures == texture::Mode::Off {
        return;
    }
    if !hash.eq_ignore_ascii_case(crate::flush::BUILD) {
        tracing::warn!("native textures and views: off, another build");
        return;
    }
    crate::compute::based(base);
    let on = textures == texture::Mode::On && reserve();
    if textures != texture::Mode::Off {
        texture::watch(base);
    }
    // (The entries: registers pushed, then the stack made.)
    type Hook = (bool, usize, &'static [u8], usize);
    let hooks: [Hook; 6] = [
        (views, SHADER_VIEW, &[0x56, 0x48, 0x83, 0xEC, 0x20], shader_view as *const () as usize),
        (views, UNORDERED_VIEW, &[0x56, 0x48, 0x83, 0xEC, 0x30], unordered_view as *const () as usize),
        (views, TARGET_VIEW, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40], colour_view as *const () as usize),
        (views, DEPTH_VIEW, &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x40], depth_view as *const () as usize),
        // The free first: nothing may be made that cannot end.
        (on, FREE, &[0x56, 0x53, 0x48, 0x83, 0xEC, 0x28], free as *const () as usize),
        (
            on || textures == texture::Mode::Check,
            CREATE,
            &[0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53],
            create as *const () as usize,
        ),
    ];
    let mut failed = false;
    for (asked, at, entry, hook) in hooks {
        if !asked || failed && at == CREATE {
            continue;
        }
        let original = match at {
            SHADER_VIEW => 0,
            UNORDERED_VIEW => 1,
            TARGET_VIEW => 2,
            DEPTH_VIEW => 3,
            CREATE => 4,
            _ => 5,
        };
        // SAFETY: offsets of this exact image, whose bytes are compared first;
        // no title code runs yet.
        match unsafe { larp_loader::detour(base + at, entry, &[], hook, &ORIGINAL[original]) } {
            Ok(()) => {
                CREATES.fetch_or(at == CREATE, Release);
                tracing::info!("native textures and views: title+{at:#x} is hooked");
            }
            Err(e) => {
                failed |= at == FREE;
                tracing::error!("native textures and views: title+{at:#x} not hooked: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_lie_where_a_record_has_room_for_them() {
        assert!(reserve());
        assert!(!texture::holds(0) && !texture::holds(1 << 40));
    }

    #[test]
    fn an_object_is_read_where_the_engine_writes_it() {
        let mut object = [0u64; 12];
        let at = object.as_mut_ptr() as usize;
        // The chain: one of kind 1, then one of kind 2.
        let second = [2u64];
        let first = [second.as_ptr() as u64 | 1];
        let shape: [u8; 14] = std::array::from_fn(|i| i as u8 + 1);
        let mut given = [0u64; 5];
        // SAFETY: inside the two blocks.
        unsafe {
            put(at + 0xE, 0xA8u16);
            put(at + 0x10, 0x981u16);
            put(at + 0x30, first.as_ptr() as u64);
            put(at + 0x38, shape);
            let a = asked(at, 0);
            assert_eq!((a.bind, a.mem_flags, a.shape), (0xA8, 0x981, Shape(shape)));
            assert_eq!([a.shares, a.bytes, a.memory, a.finished], [true, false, false, false]);
            put(at + 0x30, 0u64);
            given[2] = 0x1000;
            let a = asked(at, given.as_ptr() as usize);
            assert_eq!([a.shares, a.bytes, a.memory, a.finished], [false, false, true, false]);
            (given[0], given[2], given[4]) = (1, 0, 1);
            let a = asked(at, given.as_ptr() as usize);
            assert_eq!([a.shares, a.bytes, a.memory, a.finished], [false, true, false, true]);
        }
    }
}
