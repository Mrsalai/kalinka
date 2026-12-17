//! Opt-in recovery for two script calls on an object that isn't there (Series 1.0.2.1).
//! The parachute stage can clear its optional object before one unchecked virtual call.
//! The catering delivery (skuza-oss/vodka #3573) does the same when its cutscene starts.
//! Other exceptions continue through the ordinary crash diagnostics.

use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::Foundation::EXCEPTION_ACCESS_VIOLATION;
use windows_sys::Win32::System::Diagnostics::Debug::{
    CONTEXT, EXCEPTION_RECORD, ReadProcessMemory, WriteProcessMemory,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const TITLE_HASH: &str = "b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93";
const FAULT_RVA: usize = 0x3de5cea;
const DISPATCH_RVA: usize = 0x3de5e47;
const FAULT_CODE: [u8; 9] = [0x49, 0x8b, 0x3f, 0x48, 0x89, 0xf9, 0xc5, 0xf8, 0x77];
const DISPATCH_CODE: [u8; 12] = [
    0x4c, 0x8d, 0x25, 0xb2, 0xda, 0x76, 0x02, 0xe9, 0xd2, 0x37, 0, 0,
];

/// One virtual call of one script that is known to meet an absent object, and whose
/// single result the script tests right after it.
struct Call {
    program: u32,
    /// Where the script goes on, from the start of its code, and the bytes there.
    next_pc: usize,
    next_code: [u8; 8],
    method_type: u64,
    method_slot: u64,
    /// Argument slots, the object first.
    args: usize,
    /// Arguments behind the object that have to be these, where they are known.
    known: &'static [usize],
}

const CALLS: [Call; 2] = [
    // The parachute stage: a false result takes the branch for a missing object.
    Call {
        program: 0x3f825ed2,
        next_pc: 0x1d31e,
        next_code: [0x20, 0xa6, 0xc7, 0x7a, 0x08, 0xb2, 0xc9, 0xbd],
        method_type: 0x82a6,
        method_slot: 40,
        args: 3,
        known: &[0x863939b8, 1],
    },
    // The catering delivery: the script pushes 2 and compares, so 0 is "not that state".
    // All crash blocks in #3573 have this call, on Series S and Series X.
    Call {
        program: 0xa06a51d6,
        next_pc: 0x11a29,
        next_code: [0x57, 0x14, 0x45, 0x4c, 0xcb, 0x94, 0xa7, 0xb6],
        method_type: 0x7eec,
        method_slot: 8,
        args: 5,
        known: &[],
    },
];
const SLOT_BYTES: usize = size_of::<u64>();

static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
/// Recoveries so far, and how many of them are logged.
static RECOVERED: AtomicUsize = AtomicUsize::new(0);
const LOGGED: usize = 8;

/// Enables the recovery of the two [`CALLS`] for one mapped Series 1.0.2.1 image.
/// Call before running title code, with the original title hash and mapped base.
pub fn enable_parachute_guard(hash: &str, base: usize) -> bool {
    let enabled = hash == TITLE_HASH && matches_image(base);
    TITLE_BASE.store(if enabled { base } else { 0 }, Ordering::Relaxed);
    enabled
}

fn matches_image(base: usize) -> bool {
    base != 0
        && base.checked_add(FAULT_RVA).and_then(read) == Some(FAULT_CODE)
        && base.checked_add(DISPATCH_RVA).and_then(read) == Some(DISPATCH_CODE)
}

fn read<const N: usize>(address: usize) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    let mut copied = 0;
    // SAFETY: the OS checks the source range. The destination is a live N-byte array.
    let ok = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            address as *const _,
            bytes.as_mut_ptr().cast(),
            N,
            &mut copied,
        )
    };
    (ok != 0 && copied == N).then_some(bytes)
}

fn word(base: usize, offset: usize) -> Option<usize> {
    Some(usize::from_le_bytes(read(base.checked_add(offset)?)?))
}

fn matched_call(call: &Call, ctx: &CONTEXT) -> Option<(usize, usize)> {
    let program = word(ctx.Rsp as usize, 0x50)?;
    let vm = word(ctx.Rsp as usize, 0x58)?;
    let stack_pointer = vm.checked_add(0x90)?;
    if stack_pointer != ctx.R13 as usize
        || !stack_pointer.is_multiple_of(SLOT_BYTES)
        || read::<4>(program.checked_add(0x10)?)? != call.program.to_le_bytes()
    {
        return None;
    }
    let code = word(program, 0xe8)?;
    let pc = code.checked_add(call.next_pc)?;
    let frame = word(vm, 0x48)?;
    if pc != ctx.Rsi as usize || word(frame, 0)? != pc || read::<8>(pc)? != call.next_code {
        return None;
    }
    let top = word(stack_pointer, 0)?;
    let args = top.checked_sub(call.args * SLOT_BYTES)?;
    if !args.is_multiple_of(SLOT_BYTES) || word(args, 0)? != 0 {
        return None;
    }
    for (i, &known) in call.known.iter().enumerate() {
        if word(args, (1 + i) * SLOT_BYTES)? != known {
            return None;
        }
    }
    // The zero receiver is already the result consumed by the next branch.
    Some((vm, args + SLOT_BYTES))
}

pub(crate) fn recover(fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    let base = TITLE_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return false;
    }
    recover_for(base, fault, ctx)
}

fn recover_for(base: usize, fault: &EXCEPTION_RECORD, ctx: &mut CONTEXT) -> bool {
    if fault.ExceptionCode != EXCEPTION_ACCESS_VIOLATION
        || fault.ExceptionFlags != 0
        || fault.NumberParameters != 2
        || fault.ExceptionInformation[..2] != [0, 0]
        || base.checked_add(FAULT_RVA) != Some(ctx.Rip as usize)
        || fault.ExceptionAddress as usize != ctx.Rip as usize
        || ctx.R15 != 0
        || !matches_image(base)
    {
        return false;
    }
    let Some(call) = CALLS.iter().find(|call| {
        ctx.R14 == call.args as u64 && ctx.Rbx == call.method_type && ctx.Rbp == call.method_slot
    }) else {
        return false;
    };
    let Some((vm, top)) = matched_call(call, ctx) else {
        return false;
    };

    let mut copied = 0;
    // SAFETY: the OS checks the destination. matched_call verified that it is the
    // faulting VM's stack pointer. The write only drops the args behind the object.
    let ok = unsafe {
        WriteProcessMemory(
            GetCurrentProcess(),
            ctx.R13 as *mut _,
            (&top as *const usize).cast(),
            SLOT_BYTES,
            &mut copied,
        )
    };
    if ok == 0 || copied != SLOT_BYTES {
        return false;
    }

    // Resume the interpreter at its post-call dispatch. The script already
    // defines the branch for this result, which handles the unavailable object.
    ctx.Rbp = vm as u64;
    ctx.Rdi = (call.args * SLOT_BYTES) as u64;
    ctx.Rip = (base + DISPATCH_RVA) as u64;
    // The faulting thread is in the title's interpreter, so it can't hold a lock of the
    // log itself. A script that tries again every frame must not fill the log, though.
    let times = RECOVERED.fetch_add(1, Ordering::Relaxed) + 1;
    if times <= LOGGED {
        tracing::warn!(
            script = format_args!("{:#010x}", call.program),
            at = format_args!("{:#x}", call.next_pc),
            times,
            "script call on an absent object: answered with 0, where the title would have ended{}",
            if times == LOGGED { " (not logged again)" } else { "" }
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_only_the_captured_calls() {
        for (i, call) in CALLS.iter().enumerate() {
            recovers_only(call, &CALLS[1 - i]);
        }
    }

    fn recovers_only(call: &Call, other: &Call) {
        let offset = DISPATCH_RVA - FAULT_RVA;
        let mut image = vec![0u8; offset + DISPATCH_CODE.len()];
        image[..FAULT_CODE.len()].copy_from_slice(&FAULT_CODE);
        image[offset..].copy_from_slice(&DISPATCH_CODE);
        let base = image.as_ptr() as usize - FAULT_RVA;
        assert!(!enable_parachute_guard("other image", base));
        assert!(!enable_parachute_guard(TITLE_HASH, usize::MAX));
        assert!(matches_image(base));
        let mut code = vec![0; call.next_pc + call.next_code.len()];
        code[call.next_pc..].copy_from_slice(&call.next_code);
        let pc = code.as_ptr() as usize + call.next_pc;
        let mut program = [0usize; 30];
        program[0x10 / SLOT_BYTES] = call.program as usize;
        program[0xe8 / SLOT_BYTES] = code.as_ptr() as usize;
        let mut vm = [0usize; 19];
        // Something of the script's, the absent object, and the arguments behind it.
        let mut stack = vec![123usize, 0];
        stack.extend((0..call.args - 1).map(|i| call.known.get(i).copied().unwrap_or(0x700 + i)));
        let kept = stack.clone();
        let stack_top = stack.as_mut_ptr().wrapping_add(stack.len()) as usize;
        vm[0x48 / SLOT_BYTES] = &pc as *const usize as usize;
        vm[0x90 / SLOT_BYTES] = stack_top;
        let mut frame = [0usize; 12];
        frame[0x50 / SLOT_BYTES] = program.as_ptr() as usize;
        frame[0x58 / SLOT_BYTES] = vm.as_ptr() as usize;

        // SAFETY: the Windows structs contain integral fields, pointers and byte arrays.
        let mut ctx: CONTEXT = unsafe { std::mem::zeroed() };
        let mut fault: EXCEPTION_RECORD = unsafe { std::mem::zeroed() };
        ctx.Rip = (base + FAULT_RVA) as u64;
        ctx.Rsp = frame.as_ptr() as u64;
        ctx.R13 = vm.as_mut_ptr().wrapping_add(0x90 / SLOT_BYTES) as u64;
        ctx.R14 = call.args as u64;
        ctx.Rsi = pc as u64;
        ctx.Rbx = call.method_type;
        ctx.Rbp = call.method_slot;
        fault.ExceptionCode = EXCEPTION_ACCESS_VIOLATION;
        fault.ExceptionAddress = ctx.Rip as *mut _;
        fault.NumberParameters = 2;

        image[offset] ^= 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        image[offset] ^= 1;
        image[0] ^= 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        image[0] ^= 1;
        fault.ExceptionFlags = 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        fault.ExceptionFlags = 0;
        ctx.R15 = 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        ctx.R15 = 0;
        ctx.Rsi += 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        ctx.Rsi -= 1;
        fault.ExceptionInformation[0] = 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        fault.ExceptionInformation[0] = 0;
        program[0x10 / SLOT_BYTES] ^= 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        program[0x10 / SLOT_BYTES] ^= 1;
        stack[1] = 1; // an object
        assert!(!recover_for(base, &fault, &mut ctx));
        stack[1] = 0;
        for i in 0..call.known.len() {
            stack[2 + i] ^= 1;
            assert!(!recover_for(base, &fault, &mut ctx));
            stack[2 + i] ^= 1;
        }
        code[call.next_pc] ^= 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        code[call.next_pc] ^= 1;
        // Another call of this script, and the other known call's registers in it.
        ctx.Rbp += 1;
        assert!(!recover_for(base, &fault, &mut ctx));
        (ctx.R14, ctx.Rbx, ctx.Rbp) = (other.args as u64, other.method_type, other.method_slot);
        assert!(!recover_for(base, &fault, &mut ctx));
        (ctx.R14, ctx.Rbx, ctx.Rbp) = (call.args as u64, call.method_type, call.method_slot);
        assert_eq!(program[0x10 / SLOT_BYTES], call.program as usize);
        assert_eq!(vm[0x90 / SLOT_BYTES], stack_top);

        assert!(enable_parachute_guard(TITLE_HASH, base));
        assert!(recover(&fault, &mut ctx));
        assert!(!enable_parachute_guard(TITLE_HASH, 0));
        assert_eq!(vm[0x90 / SLOT_BYTES], stack_top - (call.args - 1) * SLOT_BYTES);
        assert_eq!(ctx.Rip, (base + DISPATCH_RVA) as u64);
        assert_eq!(ctx.Rbp, vm.as_ptr() as u64);
        assert_eq!(ctx.Rdi, (call.args * SLOT_BYTES) as u64);
        assert_eq!(ctx.Rsi, pc as u64);
        // What the script finds on top is the object's zero, and nothing on the stack was written.
        assert_eq!(unsafe { *((vm[0x90 / SLOT_BYTES] - SLOT_BYTES) as *const usize) }, 0);
        assert_eq!(stack, kept);
    }
}
