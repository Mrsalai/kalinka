//! Every command the host's lists are given, written down by list, by putting
//! a note in front of each method of D3D12's list: for tests that hold two ways
//! to record against each other. (The whole process is tapped, and stays so.)

use super::*;
use std::collections::HashMap;

/// A command: the method, and its arguments with what they point at.
pub(super) type Command = (usize, Vec<u64>);

static LISTS: Mutex<Option<HashMap<usize, Vec<Command>>>> = Mutex::new(None);
/// Methods of `ID3D12GraphicsCommandList7`.
const SLOTS: usize = 81;
static METHODS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];

/// The commands of the list at `list` since its last reset.
pub(super) fn commands_of(list: usize) -> Vec<Command> {
    held(&LISTS).as_ref().and_then(|l| l.get(&list)).cloned().unwrap_or_default()
}

/// `args`: r9, r8, rdx, rcx as they came, and the place behind the return
/// address from which on the fifth argument lies 20h further.
extern "system" fn note(slot: usize, args: *const [u64; 4], stack: *const u64) -> usize {
    // SAFETY: as the methods' arguments say.
    unsafe {
        let [c, b, a, list] = *args;
        let more = |i: usize| *stack.add(4 + i);
        let words = |at: u64, n: usize| -> Vec<u64> {
            if at == 0 { vec![u64::MAX] } else { (0..n).map(|i| u64::from((at as *const u32).add(i).read_unaligned())).collect() }
        };
        let low = |v: u64| v & 0xFFFF_FFFF;
        let command = match slot {
            9 => vec![],
            // Reset: another list's beginning.
            10 => {
                held(&LISTS).get_or_insert_default().insert(list as usize, Vec::new());
                return METHODS[slot].load(Relaxed);
            }
            12 => vec![low(a), low(b), low(c), low(more(0))],
            13 => vec![low(a), low(b), low(c), low(more(0)), low(more(1))],
            14 | 79 => vec![low(a), low(b), low(c)],
            15 => vec![a, b, c, more(0), more(1)],
            17 => vec![a, b],
            16 => [words(a, 12), vec![low(b), low(c), low(more(0))], words(more(1), 12), words(more(2), 6)].concat(),
            20 | 24 => vec![low(a)],
            21 => words(b, 6 * low(a) as usize),
            22 => words(b, 4 * low(a) as usize),
            23 => words(a, 4),
            25 | 29 | 30 => vec![a],
            28 => words(b, 2 * low(a) as usize),
            46 => vec![low(a), low(c)],
            47 => [vec![low(b), more(0) & 0xFF], words(more(2), 4 * low(more(1)) as usize)].concat(),
            48 => [words(b, 4), words(more(0), 4 * low(c) as usize)].concat(),
            80 => {
                let mut all = vec![low(a)];
                for g in 0..low(a) as usize {
                    let [head, records] = *(b as *const [u64; 2]).add(g);
                    all.push(head);
                    let (kind, n) = (head as u32, (head >> 32) as usize);
                    // Globals, textures, buffers.
                    all.extend(words(records, n * [4, 16, 10][kind as usize]));
                }
                all
            }
            // (Named, not looked into.)
            _ => vec![],
        };
        if slot > 8 {
            held(&LISTS).get_or_insert_default().entry(list as usize).or_default().push((slot, command));
        }
        METHODS[slot].load(Relaxed)
    }
}

#[unsafe(naked)]
unsafe extern "system" fn noted() {
    core::arch::naked_asm!(
        "push rcx", "push rdx", "push r8", "push r9",
        "sub rsp, 0x68",
        "movups [rsp + 0x20], xmm0", "movups [rsp + 0x30], xmm1", "movups [rsp + 0x40], xmm2", "movups [rsp + 0x50], xmm3",
        "mov ecx, eax",
        "lea rdx, [rsp + 0x68]",
        "lea r8, [rsp + 0x90]",
        "call {note}",
        "movups xmm0, [rsp + 0x20]", "movups xmm1, [rsp + 0x30]", "movups xmm2, [rsp + 0x40]", "movups xmm3, [rsp + 0x50]",
        "add rsp, 0x68",
        "pop r9", "pop r8", "pop rdx", "pop rcx",
        "jmp rax",
        note = sym note,
    )
}

/// Says where a fault was, which a test that ends by one does not.
pub(super) fn say_faults() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn AddVectoredExceptionHandler(first: u32, handler: extern "system" fn(*const [usize; 2]) -> i32) -> usize;
    }
    extern "system" fn fault(info: *const [usize; 2]) -> i32 {
        static ONCE: AtomicBool = AtomicBool::new(false);
        // SAFETY: the system's record: its code, and the address at +28h.
        let (code, at) = unsafe { (((*info)[0] as *const u32).read(), (((*info)[0] + 0x28) as *const usize).read()) };
        if code == 0xC000_0005 && !ONCE.swap(true, Relaxed) {
            eprintln!("a fault, of address {at:#x}:\n{}", std::backtrace::Backtrace::force_capture());
        }
        0
    }
    // SAFETY: a handler that only looks.
    unsafe { AddVectoredExceptionHandler(1, fault) };
}

/// Taps every list of the kind of `list`.
pub(super) fn tap(list: usize) {
    use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc, VirtualProtect};
    static ONCE: std::sync::Once = std::sync::Once::new();
    // SAFETY: a live list's function table, as long as the interface's, and
    // code of ours that goes on to the method it was.
    ONCE.call_once(|| unsafe {
        let table = *(list as *const *mut usize);
        let code = VirtualAlloc(std::ptr::null(), SLOTS * 24, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE).cast::<u8>();
        assert!(!code.is_null());
        let mut old = 0;
        assert_ne!(VirtualProtect(table.cast(), SLOTS * 8, PAGE_READWRITE, &mut old), 0);
        for slot in 9..SLOTS {
            METHODS[slot].store(*table.add(slot), Relaxed);
            let at = code.add(slot * 24);
            // mov eax, slot; mov r11, noted; jmp r11
            let mut bytes = vec![0xB8u8];
            bytes.extend((slot as u32).to_le_bytes());
            bytes.extend([0x49, 0xBB]);
            bytes.extend((noted as *const () as u64).to_le_bytes());
            bytes.extend([0x41, 0xFF, 0xE3]);
            at.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            *table.add(slot) = at as usize;
        }
        VirtualProtect(table.cast(), SLOTS * 8, old, &mut old);
    });
}
