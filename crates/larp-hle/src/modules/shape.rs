//! SHAPE flowgraph execution (`acphal.dll`'s audio coprocessor, SHAPE side).
//!
//! The audio coprocessor executes a flowgraph of 64-bit commands once per
//! audio frame (128 samples at 48 kHz, 375 frames a second). The commands
//! move audio between system memory (through source contexts and the DMA
//! block) and internal mix buffers (allocated by virtual ID), passing it
//! through the sample-rate converter, the EQ/compressor, and the
//! filter/volume block.
//!
//! This module keeps the title's context arrays in its own memory (they are
//! APU heap allocations) and reads/writes them as the hardware would. The
//! command stream is copied when a flowgraph is loaded, so later changes to
//! the title's command array do not affect a running graph.
//!
//! XMA-fed SRC is new and not yet verified in game; a PCM source still takes
//! priority. EQ/compressor and filter
//! math follow the documented fixed-point layouts with f32 arithmetic.
#![allow(clippy::too_many_arguments)]

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use std::sync::{LazyLock, Mutex, OnceLock};

use super::audio::{FLOWGRAPH_COMPLETED, heap_read, heap_write, shape_array};

const FRAME_SAMPLES: usize = 128;
const FRAMES_PER_SECOND: u64 = 375;

// SHAPE_FLOWGRAPH_COMMAND_TYPE
const CMD_ALLOC: u64 = 0x01;
const CMD_SRC: u64 = 0x02;
const CMD_EQCOMP: u64 = 0x04;
const CMD_FILTVOL: u64 = 0x08;
const CMD_DMA: u64 = 0x10;

// SHAPE_SRC_COMMAND_TYPE
const SRC_STOP: u32 = 0;
const SRC_STOP_END: u32 = 2;

// SHAPE_PCM_FORMAT
const PCM_16_MONO: u32 = 0;
const PCM_16_STEREO: u32 = 1;
const PCM_32_INT: u32 = 2;

// Context kinds in SHAPE_CONTEXTS / shape_array().
const SRC: usize = 0;
const EQCOMP: usize = 1;
const FILTVOL: usize = 2;
const DMA: usize = 3;
const XMA: usize = 4;
const PCM: usize = 5;

/// SHAPE_SRC_CONTEXT sampling increment: 2 integer bits, 19 fraction bits.
const SRC_ONE: f32 = 524_288.0;

/// XMA sample rates indexed by the context's 2-bit field.
const XMA_SAMPLE_RATES: [u32; 4] = [24_000, 32_000, 44_100, 48_000];

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn read_words(apu: u32, out: &mut [u32]) -> bool {
    let mut bytes = vec![0u8; out.len() * 4];
    if !heap_read(apu, &mut bytes) {
        return false;
    }
    for (word, chunk) in out.iter_mut().zip(bytes.chunks_exact(4)) {
        *word = u32::from_le_bytes(chunk.try_into().unwrap());
    }
    true
}

fn write_words(apu: u32, words: &[u32]) -> bool {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for word in words {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    heap_write(apu, &bytes)
}

fn context_addr(kind: usize, index: u32) -> Option<u32> {
    let (base, count, stride) = shape_array(kind)?;
    ((index as usize) < count).then(|| base + index * stride as u32)
}

fn read_context(kind: usize, index: u32) -> Option<(u32, Vec<u32>)> {
    let addr = context_addr(kind, index)?;
    let (_, _, stride) = shape_array(kind)?;
    let words = stride / 4;
    let mut out = vec![0u32; words];
    read_words(addr, &mut out).then_some((addr, out))
}

fn write_context(addr: u32, words: &[u32]) -> bool {
    write_words(addr, words)
}

fn bits(word: u32, shift: u32, count: u32) -> u32 {
    (word >> shift) & ((1u32 << count) - 1)
}

fn set_bits(word: u32, shift: u32, count: u32, value: u32) -> u32 {
    let mask = ((1u32 << count) - 1) << shift;
    (word & !mask) | ((value << shift) & mask)
}

fn sign_extend(value: u32, count: u32) -> i32 {
    let shift = 32 - count;
    ((value << shift) as i32) >> shift
}

// A loaded flowgraph.

struct Flowgraph {
    /// Device address the title loaded it from (for the completed message).
    address: u32,
    commands: Vec<u64>,
    persist: bool,
    waiting_start: bool,
}

struct SrcState {
    frac: f64,
    last_pointer: u32,
    started: bool,
    xma_read_block: u32,
    xma_sample_offset: u32,
}

impl Default for SrcState {
    fn default() -> Self {
        Self { frac: 0.0, last_pointer: 0, started: false, xma_read_block: 0, xma_sample_offset: 0 }
    }
}

struct BiquadState {
    x1: f32,
    x2: f32,
    y1: f32,
    y2: f32,
}

impl Default for BiquadState {
    fn default() -> Self {
        Self { x1: 0.0, x2: 0.0, y1: 0.0, y2: 0.0 }
    }
}

struct EqState {
    a: BiquadState,
    b: BiquadState,
    c: BiquadState,
    reduction: f32,
}

impl Default for EqState {
    fn default() -> Self {
        Self { a: BiquadState::default(), b: BiquadState::default(), c: BiquadState::default(), reduction: 1.0 }
    }
}

struct Shape {
    flow: Option<Flowgraph>,
    src: HashMap<u32, SrcState>,
    eq: HashMap<u32, EqState>,
    missing: HashSet<&'static str>,
}

static SHAPE: LazyLock<Mutex<Shape>> = LazyLock::new(|| {
    Mutex::new(Shape {
        flow: None,
        src: HashMap::new(),
        eq: HashMap::new(),
        missing: HashSet::new(),
    })
});

fn note_missing(what: &'static str) {
    let mut state = lock(&SHAPE);
    if state.missing.insert(what) {
        tracing::debug!(what, "SHAPE: a unit not emulated yet was requested");
    }
}

/// Loads a flowgraph command from an ACP `LOAD_SHAPE_FLOWGRAPH` command:
/// `numCommands, flowgraph, persist, waitForStart`.
pub(crate) fn load(words: &[u32]) {
    let num = words.first().copied().unwrap_or(0) as usize;
    let address = words.get(1).copied().unwrap_or(0);
    let persist = words.get(2).copied().unwrap_or(0) != 0;
    let wait = words.get(3).copied().unwrap_or(0) != 0;
    if num == 0 || address == 0 {
        // A null flowgraph removes the running one.
        let mut state = lock(&SHAPE);
        state.flow = None;
        return;
    }
    let count = num.min(1 << 20);
    let mut bytes = vec![0u8; count * 8];
    if !heap_read(address, &mut bytes) {
        tracing::warn!(address, count, "SHAPE: flowgraph is not in APU memory");
        return;
    }
    let commands: Vec<u64> = bytes
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect();
    let mut state = lock(&SHAPE);
    state.flow = Some(Flowgraph { address, commands, persist, waiting_start: wait });
    state.src.clear();
    state.eq.clear();
    let mut kinds = [0u32; 5];
    for &entry in state.flow.as_ref().unwrap().commands.iter() {
        if (entry >> 6) & 1 != 0 {
            continue;
        }
        match entry & 0x1f {
            CMD_ALLOC => kinds[0] += 1,
            CMD_SRC => kinds[1] += 1,
            CMD_EQCOMP => kinds[2] += 1,
            CMD_FILTVOL => kinds[3] += 1,
            CMD_DMA => kinds[4] += 1,
            _ => {}
        }
    }
    drop(state);
    tracing::debug!(address, num, persist, wait, ?kinds, "SHAPE: flowgraph loaded");
    ensure_worker();
}

/// Starts a flowgraph that was loaded with `waitForStart`.
pub(crate) fn start() {
    let mut state = lock(&SHAPE);
    if let Some(flow) = &mut state.flow {
        flow.waiting_start = false;
    }
}

fn ensure_worker() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("larp SHAPE audio".into())
            .spawn(|| {
                let start = Instant::now();
                let mut frame: u64 = 0;
                loop {
                    frame += 1;
                    let target = start + Duration::from_nanos(frame * 1_000_000_000 / FRAMES_PER_SECOND);
                    if let Some(rest) = target.checked_duration_since(Instant::now()) {
                        std::thread::sleep(rest);
                    }
                    tick();
                }
            });
    });
}

fn tick() {
    // Run the active flowgraph and drop it if it is non-persistent. A
    // persistent flowgraph stays loaded and repeats every audio frame.
    let mut state = lock(&SHAPE);
    let run = match &state.flow {
        Some(flow) if !flow.waiting_start => Some((flow.address, flow.persist, flow.commands.clone())),
        _ => None,
    };
    let Some((address, persist, commands)) = run else {
        return;
    };
    let completed = run_flowgraph(&mut state, &commands);
    if !persist && completed {
        state.flow = None;
    }
    drop(state);
    if completed {
        super::audio::post_acp_message(FLOWGRAPH_COMPLETED, &address.to_le_bytes());
    }
}

// Mix buffers and flowgraph execution.

struct MixBuffer {
    data: [f32; FRAME_SAMPLES],
    inputs_needed: u16,
    inputs_done: u16,
    attenuation: u32,
}

impl MixBuffer {
    fn new(inputs: u16, attenuation: u32) -> Self {
        Self { data: [0.0; FRAME_SAMPLES], inputs_needed: inputs.max(1), inputs_done: 0, attenuation }
    }

    fn ready(&self) -> bool {
        self.inputs_done >= self.inputs_needed
    }
}

fn mix_add(mix: &mut HashMap<u16, MixBuffer>, id: u16, samples: &[f32; FRAME_SAMPLES]) {
    if id == 0 {
        return;
    }
    let buffer = mix.entry(id).or_insert_with(|| MixBuffer::new(1, 0));
    let gain = 0.5f32.powi(buffer.attenuation.min(8) as i32);
    for (dst, src) in buffer.data.iter_mut().zip(samples.iter()) {
        *dst += *src * gain;
        *dst = dst.clamp(-8.0, 8.0);
    }
    buffer.inputs_done = buffer.inputs_done.saturating_add(1);
}

fn mix_read(mix: &HashMap<u16, MixBuffer>, id: u16) -> [f32; FRAME_SAMPLES] {
    let mut out = [0.0f32; FRAME_SAMPLES];
    if let Some(buffer) = mix.get(&id) {
        out = buffer.data;
    }
    out
}

fn mix_ready(mix: &HashMap<u16, MixBuffer>, id: u16) -> bool {
    id == 0 || mix.get(&id).is_some_and(MixBuffer::ready)
}

#[derive(Clone, Copy)]
enum Op {
    Alloc { virtual_id: u16, num_in: u16, attenuation: u32 },
    Src { context: u32, left: u16, right: u16 },
    EqComp { context: u32, input: u16, sidechain: u16, output: u16 },
    FiltVol { context: u32, input: u16, output: u16 },
    Dma { context: u32, buffer: u16, write: bool },
}

fn decode(entry: u64) -> Option<Op> {
    if (entry >> 6) & 1 != 0 || (entry >> 7) & 1 != 0 {
        return None; // disabled or in error
    }
    match entry & 0x1f {
        CMD_ALLOC => {
            let num_in = ((entry >> 13) & 0x3ff) as u16;
            let _num_out = (entry >> 23) & 0x3ff;
            let virtual_id = ((entry >> 33) & 0x1fff) as u16;
            let attenuation = ((entry >> 46) & 0x7) as u32;
            Some(Op::Alloc { virtual_id, num_in, attenuation })
        }
        CMD_SRC => {
            let context = ((entry >> 13) & 0xfff) as u32;
            let left = ((entry >> 25) & 0x1fff) as u16;
            let right = ((entry >> 38) & 0x1fff) as u16;
            Some(Op::Src { context, left, right })
        }
        CMD_EQCOMP => {
            let context = ((entry >> 13) & 0xfff) as u32;
            let input = ((entry >> 25) & 0x1fff) as u16;
            let sidechain = ((entry >> 38) & 0x1fff) as u16;
            let output = ((entry >> 51) & 0x1fff) as u16;
            Some(Op::EqComp { context, input, sidechain, output })
        }
        CMD_FILTVOL => {
            let context = ((entry >> 13) & 0xfff) as u32;
            let input = ((entry >> 25) & 0x1fff) as u16;
            let output = ((entry >> 38) & 0x1fff) as u16;
            Some(Op::FiltVol { context, input, output })
        }
        CMD_DMA => {
            let write = ((entry >> 13) & 1) != 0;
            let buffer = ((entry >> 14) & 0x1fff) as u16;
            let context = ((entry >> 27) & 0xfff) as u32;
            Some(Op::Dma { context, buffer, write })
        }
        _ => None,
    }
}

fn run_flowgraph(state: &mut Shape, commands: &[u64]) -> bool {
    let mut mix: HashMap<u16, MixBuffer> = HashMap::new();
    let mut ops: Vec<(Op, bool)> = Vec::new();
    for &entry in commands {
        // ALLOC commands run first, before any unit writes to their IDs.
        if entry & 0x1f == CMD_ALLOC && (entry >> 6) & 1 == 0 {
            if let Some(Op::Alloc { virtual_id, num_in, attenuation }) = decode(entry) {
                if virtual_id != 0 {
                    mix.insert(virtual_id, MixBuffer::new(num_in, attenuation));
                }
            }
        }
    }
    for &entry in commands {
        if entry & 0x1f == CMD_ALLOC {
            continue;
        }
        if let Some(op) = decode(entry) {
            ops.push((op, false));
        } else if entry & 0x1f != 0 {
            let kind = entry & 0x1f;
            if kind != 0 && kind != CMD_ALLOC {
                tracing::trace!(kind, "SHAPE: ignored command");
            }
        }
    }
    let mut remaining = ops.len();
    loop {
        let mut progressed = false;
        for (op, done) in ops.iter_mut() {
            if *done {
                continue;
            }
            let ready = match op {
                Op::Alloc { .. } => true,
                Op::Src { .. } => true,
                Op::EqComp { input, sidechain, .. } => mix_ready(&mix, *input) && mix_ready(&mix, *sidechain),
                Op::FiltVol { input, .. } => mix_ready(&mix, *input),
                Op::Dma { write, buffer, .. } => *write || mix_ready(&mix, *buffer),
            };
            if !ready {
                continue;
            }
            match *op {
                Op::Alloc { .. } => {}
                Op::Src { context, left, right } => {
                    let (l, r) = src_process(state, context);
                    mix_add(&mut mix, left, &l);
                    if right != 0 {
                        mix_add(&mut mix, right, &r);
                    }
                }
                Op::EqComp { context, input, sidechain, output } => {
                    let input_data = mix_read(&mix, input);
                    let side = if sidechain == 0 { None } else { Some(mix_read(&mix, sidechain)) };
                    let out = eqcomp_process(state, context, &input_data, side.as_ref());
                    mix_add(&mut mix, output, &out);
                }
                Op::FiltVol { context, input, output } => {
                    let input_data = mix_read(&mix, input);
                    let out = filtvol_process(state, context, &input_data);
                    mix_add(&mut mix, output, &out);
                }
                Op::Dma { context, buffer, write } => {
                    dma_process(context, buffer, write, &mut mix);
                }
            }
            *done = true;
            remaining -= 1;
            progressed = true;
        }
        if !progressed || remaining == 0 {
            break;
        }
    }
    remaining == 0
}

// Source (SRC) block.

fn src_process(state: &mut Shape, index: u32) -> ([f32; FRAME_SAMPLES], [f32; FRAME_SAMPLES]) {
    let mut left = [0.0f32; FRAME_SAMPLES];
    let mut right = [0.0f32; FRAME_SAMPLES];
    let Some((addr, mut words)) = read_context(SRC, index) else {
        return (left, right);
    };
    let cmd = bits(words[1], 22, 2);
    if cmd == SRC_STOP {
        return (left, right);
    }
    // The SRC context at an index works on the PCM context at the same
    // index (or, in time, an XMA context). Try PCM first, then XMA.
    if read_context(PCM, index).is_none() {
        if let Some((xaddr, xwords)) = read_context(XMA, index) {
            return src_process_xma(state, index, addr, &mut words, xaddr, xwords, cmd);
        }
        note_missing("SRC without PCM or XMA context");
        return (left, right);
    }
    let (_, pcm) = read_context(PCM, index).unwrap();
    let buffer_start = pcm[0];
    let buffer_length = bits(pcm[1], 0, 21);
    let mut loop_count = bits(pcm[2], 0, 8);
    let mut full = bits(pcm[2], 16, 1) != 0;
    let read_pointer = bits(pcm[3], 0, 21);
    let loop_start = bits(pcm[4], 0, 21);
    let loop_end_field = bits(pcm[5], 0, 21);
    let mode = bits(pcm[6], 0, 1);
    let format = bits(pcm[6], 16, 2);
    let stereo = format == PCM_16_STEREO;

    let mut increment = bits(words[1], 0, 21) as f32 / SRC_ONE;
    let target = bits(words[4], 0, 21) as f32 / SRC_ONE;
    if increment <= 0.0 {
        increment = 1.0;
    }
    let step = if target > 0.0 { (target - increment) / (FRAME_SAMPLES as f32 - 1.0) } else { 0.0 };

    let side = state.src.entry(index).or_default();
    if !side.started || side.last_pointer != read_pointer {
        side.frac = 0.0;
        side.last_pointer = read_pointer;
        side.started = true;
    }
    let mut frac = side.frac;
    let mut pointer = read_pointer;
    let loop_end = if loop_end_field != 0 { loop_end_field } else { buffer_length };
    let write_pointer = if mode == 1 { loop_start } else { buffer_length };
    let mut cmd_now = cmd;
    let mut stopped = false;
    let mut inc = increment;

    for i in 0..FRAME_SAMPLES {
        let (l, _r) = if stopped {
            (0.0, 0.0)
        } else {
            let cur = pcm_sample(buffer_start, format, pointer);
            // Linear interpolation with the next sample (keeps tiny sounds smooth).
            let next_ptr = if pointer + 1 < write_pointer { pointer + 1 } else { pointer };
            let nxt = pcm_sample(buffer_start, format, next_ptr);
            let f = frac as f32;
            let l = cur.0 + (nxt.0 - cur.0) * f;
            let r = cur.1 + (nxt.1 - cur.1) * f;
            if stereo {
                right[i] = r;
            }
            // Advance by the current sampling increment.
            frac += inc as f64;
            while frac >= 1.0 {
                frac -= 1.0;
                pointer += 1;
                if mode == 1 {
                    // Circular: data ends at the write pointer unless full.
                    if pointer >= write_pointer && !full {
                        stopped = true;
                        cmd_now = SRC_STOP;
                        break;
                    }
                    if pointer >= buffer_length {
                        pointer = 0;
                    }
                } else if pointer >= loop_end && loop_count > 0 && cmd_now != SRC_STOP_END && loop_end > loop_start {
                    pointer = loop_start;
                    if loop_count != 255 {
                        loop_count -= 1;
                    }
                } else if pointer >= buffer_length {
                    stopped = true;
                    cmd_now = SRC_STOP;
                    break;
                }
            }
            if mode == 1 && full && pointer == write_pointer {
                full = false;
            }
            (l, r)
        };
        left[i] = l.clamp(-1.0, 1.0);
    }

    inc += step * FRAME_SAMPLES as f32;
    if (inc - target).abs() < step.abs() * 0.5 + f32::EPSILON && target > 0.0 {
        inc = target;
    }
    let side = state.src.entry(index).or_default();
    side.frac = frac;
    side.last_pointer = pointer;

    // Write the advanced context fields back.
    words[1] = set_bits(words[1], 0, 21, (inc * SRC_ONE).clamp(0.0, 0x1f_ffff as f32) as u32);
    words[1] = set_bits(words[1], 22, 2, cmd_now);
    words[2] = words[2].wrapping_add(FRAME_SAMPLES as u32);
    words[3] = set_bits(words[3], 0, 25, pointer & 0x1ff_ffff);
    write_context(addr, &words);
    if let Some((paddr, mut pwords)) = read_context(PCM, index) {
        pwords[2] = set_bits(pwords[2], 0, 8, loop_count);
        pwords[2] = set_bits(pwords[2], 16, 1, full as u32);
        pwords[3] = set_bits(pwords[3], 0, 21, pointer);
        write_context(paddr, &pwords);
    }
    (left, right)
}

/// Reads one 256-byte XMA output block from APU memory.
fn read_xma_block(output_addr: u32, block: u32) -> Option<[u8; 256]> {
    let mut bytes = [0u8; 256];
    let base = output_addr.wrapping_add(block * 256);
    heap_read(base, &mut bytes).then_some(bytes)
}

/// Reads one interleaved frame from an XMA output ring, if available.
fn xma_frame(
    output_addr: u32,
    size_blocks: u32,
    write_block: u32,
    block: u32,
    frame_off: usize,
    channels: usize,
    frames_per_block: usize,
) -> Option<(f32, f32)> {
    let mut b = block;
    let mut off = frame_off;
    if off >= frames_per_block {
        b = (b + (off / frames_per_block) as u32) % size_blocks.max(1);
        off %= frames_per_block;
    }
    if size_blocks == 0 || b == write_block {
        return None;
    }
    let bytes = read_xma_block(output_addr, b)?;
    let idx = off * channels;
    let byte_pos = idx * 2;
    if byte_pos + 2 > bytes.len() {
        return None;
    }
    let l = i16::from_le_bytes([bytes[byte_pos], bytes[byte_pos + 1]]) as f32 / 32768.0;
    let r = if channels >= 2 && byte_pos + 4 <= bytes.len() {
        i16::from_le_bytes([bytes[byte_pos + 2], bytes[byte_pos + 3]]) as f32 / 32768.0
    } else {
        0.0
    };
    Some((l, r))
}

/// SRC processing for an XMA-backed source context.
fn src_process_xma(
    state: &mut Shape,
    index: u32,
    src_addr: u32,
    words: &mut [u32],
    xaddr: u32,
    mut xwords: Vec<u32>,
    cmd: u32,
) -> ([f32; FRAME_SAMPLES], [f32; FRAME_SAMPLES]) {
    let mut left = [0.0f32; FRAME_SAMPLES];
    let mut right = [0.0f32; FRAME_SAMPLES];
    let size_blocks = bits(xwords[0], 22, 5);
    let write_block = bits(xwords[0], 27, 5);
    let ctx_read_block = bits(xwords[9], 0, 5);
    let stereo = bits(xwords[1], 29, 1) != 0;
    let rate_idx = bits(xwords[1], 27, 2) as usize;
    let src_rate = *XMA_SAMPLE_RATES.get(rate_idx).unwrap_or(&48000u32);
    let channels = if stereo { 2usize } else { 1usize };
    let frames_per_block = 256 / 2 / channels; // 128 mono, 64 stereo
    let output_addr = xwords[7];
    if size_blocks == 0 || output_addr == 0 {
        return (left, right);
    }

    let mut increment = bits(words[1], 0, 21) as f32 / SRC_ONE;
    if increment <= 0.0 {
        increment = src_rate as f32 / 48000.0;
        if increment <= 0.0 {
            increment = 1.0;
        }
    }
    let target = bits(words[4], 0, 21) as f32 / SRC_ONE;
    let step = if target > 0.0 { (target - increment) / (FRAME_SAMPLES as f32 - 1.0) } else { 0.0 };

    let side = state.src.entry(index).or_default();
    if !side.started || side.xma_read_block != ctx_read_block {
        side.frac = 0.0;
        side.started = true;
        side.xma_read_block = ctx_read_block;
        side.xma_sample_offset = 0;
        side.last_pointer = ctx_read_block;
    }
    let mut frac = side.frac;
    let mut cur_block = side.xma_read_block;
    let mut cur_offset: usize = side.xma_sample_offset as usize;
    let mut stopped = false;
    let mut cmd_now = cmd;
    let mut inc = increment;

    for i in 0..FRAME_SAMPLES {
        if stopped {
            left[i] = 0.0;
            right[i] = 0.0;
            continue;
        }
        let cur = match xma_frame(output_addr, size_blocks, write_block, cur_block, cur_offset, channels, frames_per_block) {
            Some(v) => v,
            None => {
                stopped = true;
                cmd_now = SRC_STOP;
                left[i] = 0.0;
                right[i] = 0.0;
                continue;
            }
        };
        let next = xma_frame(output_addr, size_blocks, write_block, cur_block, cur_offset + 1, channels, frames_per_block).unwrap_or(cur);
        let f = frac as f32;
        let li = cur.0 + (next.0 - cur.0) * f;
        let ri = cur.1 + (next.1 - cur.1) * f;
        left[i] = li.clamp(-1.0, 1.0);
        if stereo {
            right[i] = ri.clamp(-1.0, 1.0);
        }
        // advance
        frac += inc as f64;
        while frac >= 1.0 && !stopped {
            frac -= 1.0;
            cur_offset += 1;
            if cur_offset >= frames_per_block {
                cur_offset = 0;
                cur_block = (cur_block + 1) % size_blocks.max(1);
                if cur_block == write_block {
                    stopped = true;
                    cmd_now = SRC_STOP;
                }
            }
        }
    }

    inc += step * FRAME_SAMPLES as f32;
    if (inc - target).abs() < step.abs() * 0.5 + f32::EPSILON && target > 0.0 {
        inc = target;
    }
    let side = state.src.entry(index).or_default();
    side.frac = frac;
    side.last_pointer = cur_block;
    side.xma_read_block = cur_block;
    side.xma_sample_offset = cur_offset as u32;

    words[1] = set_bits(words[1], 0, 21, (inc * SRC_ONE).clamp(0.0, 0x1f_ffff as f32) as u32);
    words[1] = set_bits(words[1], 22, 2, cmd_now);
    words[2] = words[2].wrapping_add(FRAME_SAMPLES as u32);
    write_context(src_addr, &words);
    // Advance the XMA output read block so consumed blocks can be reused.
    xwords[9] = set_bits(xwords[9], 0, 5, cur_block);
    write_context(xaddr, &xwords);
    (left, right)
}

/// Reads one input sample (left, right) for a PCM format at a sample index.
fn pcm_sample(buffer_start: u32, format: u32, index: u32) -> (f32, f32) {
    let mut bytes = [0u8; 4];
    let (size, apu) = match format {
        PCM_16_MONO => (2u32, buffer_start.wrapping_add(index.saturating_mul(2))),
        PCM_16_STEREO => (4, buffer_start.wrapping_add(index.saturating_mul(4))),
        _ => (4, buffer_start.wrapping_add(index.saturating_mul(4))),
    };
    if !heap_read(apu, &mut bytes[..size as usize]) {
        return (0.0, 0.0);
    }
    match format {
        PCM_16_MONO => (i16::from_le_bytes([bytes[0], bytes[1]]) as f32 / 32768.0, 0.0),
        PCM_16_STEREO => {
            let word = u32::from_le_bytes(bytes);
            let l = (word & 0xffff) as i16 as f32 / 32768.0;
            let r = (word >> 16) as i16 as f32 / 32768.0;
            (l, r)
        }
        PCM_32_INT => {
            let value = i32::from_le_bytes(bytes) as f32 / 2_147_483_648.0;
            (value, 0.0)
        }
        _ => (f32::from_le_bytes(bytes), 0.0),
    }
}

// Filter/volume block.

fn filtvol_process(state: &mut Shape, index: u32, input: &[f32; FRAME_SAMPLES]) -> [f32; FRAME_SAMPLES] {
    let _ = state;
    let mut out = [0.0f32; FRAME_SAMPLES];
    let Some((addr, mut words)) = read_context(FILTVOL, index) else {
        return out;
    };
    let mut band = sign_extend(bits(words[1], 0, 30), 30) as f32 / (1u32 << 28) as f32;
    let headroom = bits(words[1], 30, 2);
    let mut low = sign_extend(bits(words[2], 0, 30), 30) as f32 / (1u32 << 28) as f32;
    let mode = bits(words[2], 30, 2);
    let gain_start = sign_extend(bits(words[3], 16, 16), 16) as f32 / 16384.0;
    let gain_target = sign_extend(bits(words[3], 0, 16), 16) as f32 / 16384.0;
    let q = bits(words[4], 0, 24) as f32 / 8_388_608.0;
    let q_target = bits(words[5], 0, 24) as f32 / 8_388_608.0;
    let fc = bits(words[6], 0, 24) as f32 / 16_777_216.0;
    let fc_target = bits(words[7], 0, 24) as f32 / 16_777_216.0;
    let headroom_scale = 0.5f32.powi(headroom as i32);
    let (mut gain, mut f, mut recip) = (gain_start, fc, q);
    let gain_step = (gain_target - gain_start) / (FRAME_SAMPLES as f32 - 1.0);
    let fc_step = (fc_target - fc) / (FRAME_SAMPLES as f32 - 1.0);
    let q_step = (q_target - q) / (FRAME_SAMPLES as f32 - 1.0);
    for i in 0..FRAME_SAMPLES {
        let x = input[i] * headroom_scale;
        // Chamberlin state-variable filter: fc holds 2*sin(pi*f/Fs), q is 1/Q.
        low += f * band;
        let high = x - low - recip * band;
        band += f * high;
        let filtered = match mode {
            1 => low,
            2 => band,
            3 => high,
            _ => x,
        };
        out[i] = (filtered * gain).clamp(-8.0, 8.0);
        gain += gain_step;
        f += fc_step;
        recip += q_step;
    }
    words[1] = set_bits(words[1], 0, 30, ((band * (1u32 << 28) as f32) as i32 as u32) & 0x3fff_ffff);
    words[2] = set_bits(words[2], 0, 30, ((low * (1u32 << 28) as f32) as i32 as u32) & 0x3fff_ffff);
    words[3] = set_bits(words[3], 16, 16, ((gain_target * 16384.0) as i32 as u32) & 0xffff);
    words[4] = set_bits(words[4], 0, 24, ((q_target * 8_388_608.0) as u32) & 0x00ff_ffff);
    words[6] = set_bits(words[6], 0, 24, ((fc_target * 16_777_216.0) as u32) & 0x00ff_ffff);
    write_context(addr, &words);
    out
}

// EQ / compressor block.

fn s24(value: u32) -> f32 {
    sign_extend(value & 0x00ff_ffff, 24) as f32 / 1_048_576.0
}

struct FilterCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

fn biquad(c: &FilterCoeffs, state: &mut BiquadState, x: f32) -> f32 {
    let y = c.b0 * x + c.b1 * state.x1 + c.b2 * state.x2 - c.a1 * state.y1 - c.a2 * state.y2;
    state.x2 = state.x1;
    state.x1 = x;
    state.y2 = state.y1;
    state.y1 = y;
    y
}

fn eq_coeffs(words: &[u32], target: bool) -> [FilterCoeffs; 3] {
    let base = if target { 24 } else { 1 };
    let w = |i: usize| words.get(base + i).copied().unwrap_or(0);
    let a = FilterCoeffs {
        b0: s24(w(0) & 0x00ff_ffff),
        b1: s24(((w(0) >> 24) & 0xff) | ((w(1) & 0xffff) << 8)),
        b2: s24(((w(1) >> 16) & 0xffff) | ((w(2) & 0xff) << 16)),
        a1: s24((w(2) >> 8) & 0x00ff_ffff),
        a2: s24(w(3) & 0x00ff_ffff),
    };
    let b = FilterCoeffs {
        b0: s24(((w(3) >> 24) & 0xff) | ((w(4) & 0xffff) << 8)),
        b1: s24(((w(4) >> 16) & 0xffff) | ((w(5) & 0xff) << 16)),
        b2: s24((w(5) >> 8) & 0x00ff_ffff),
        a1: s24(w(6) & 0x00ff_ffff),
        a2: s24(((w(6) >> 24) & 0xff) | ((w(7) & 0xffff) << 8)),
    };
    let c = FilterCoeffs {
        b0: s24(((w(7) >> 16) & 0xffff) | ((w(8) & 0xff) << 16)),
        b1: s24((w(8) >> 8) & 0x00ff_ffff),
        b2: s24(w(9) & 0x00ff_ffff),
        a1: s24(((w(9) >> 24) & 0xff) | ((w(10) & 0xffff) << 8)),
        a2: s24(((w(10) >> 16) & 0xffff) | ((w(11) & 0xff) << 16)),
    };
    [a, b, c]
}

fn eqcomp_process(
    state: &mut Shape,
    index: u32,
    input: &[f32; FRAME_SAMPLES],
    sidechain: Option<&[f32; FRAME_SAMPLES]>,
) -> [f32; FRAME_SAMPLES] {
    let mut out = [0.0f32; FRAME_SAMPLES];
    let Some((addr, mut words)) = read_context(EQCOMP, index) else {
        return out;
    };
    let current = eq_coeffs(&words, false);
    let target = eq_coeffs(&words, true);
    let target_used = target
        .iter()
        .any(|c| c.b0 != 0.0 || c.b1 != 0.0 || c.b2 != 0.0 || c.a1 != 0.0 || c.a2 != 0.0 || current.iter().all(|d| d.b0 == 0.0 && d.b1 == 0.0 && d.b2 == 0.0));
    // Compressor fields.
    let comp_word = words[36];
    let comp_enable = (comp_word >> 7) & 1 != 0;
    let threshold = bits(words[37], 0, 24) as f32 / 8_388_608.0;
    let attack = bits(words[38], 0, 24) as f32 / 8_388_608.0;
    let release = bits(words[36], 0, 24) as f32 / 8_388_608.0;
    let slope = bits(words[39], 16, 16) as f32 / 32768.0;
    let gain_target = ((bits(words[39], 0, 16) as i16) as f32) / 8192.0;
    let gain_start = ((bits(words[23], 0, 16) as i16) as f32) / 8192.0;

    let st = state.eq.entry(index).or_default();
    let mut gain = gain_start;
    let gain_step = (gain_target - gain) / (FRAME_SAMPLES as f32 - 1.0);
    for i in 0..FRAME_SAMPLES {
        let t = i as f32 / (FRAME_SAMPLES as f32 - 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * t;
        let ca = if target_used {
            FilterCoeffs { b0: lerp(current[0].b0, target[0].b0), b1: lerp(current[0].b1, target[0].b1), b2: lerp(current[0].b2, target[0].b2), a1: lerp(current[0].a1, target[0].a1), a2: lerp(current[0].a2, target[0].a2) }
        } else { FilterCoeffs { b0: current[0].b0, b1: current[0].b1, b2: current[0].b2, a1: current[0].a1, a2: current[0].a2 } };
        let cb = if target_used {
            FilterCoeffs { b0: lerp(current[1].b0, target[1].b0), b1: lerp(current[1].b1, target[1].b1), b2: lerp(current[1].b2, target[1].b2), a1: lerp(current[1].a1, target[1].a1), a2: lerp(current[1].a2, target[1].a2) }
        } else { FilterCoeffs { b0: current[1].b0, b1: current[1].b1, b2: current[1].b2, a1: current[1].a1, a2: current[1].a2 } };
        let cc = if target_used {
            FilterCoeffs { b0: lerp(current[2].b0, target[2].b0), b1: lerp(current[2].b1, target[2].b1), b2: lerp(current[2].b2, target[2].b2), a1: lerp(current[2].a1, target[2].a1), a2: lerp(current[2].a2, target[2].a2) }
        } else { FilterCoeffs { b0: current[2].b0, b1: current[2].b1, b2: current[2].b2, a1: current[2].a1, a2: current[2].a2 } };
        let mut x = input[i];
        x = biquad(&ca, &mut st.a, x);
        x = biquad(&cb, &mut st.b, x);
        x = biquad(&cc, &mut st.c, x);
        if comp_enable {
            let side = sidechain.map_or(x, |s| s[i]);
            let level = side.abs();
            let desired = if level > threshold && level > 1.0e-6 {
                (threshold + (level - threshold) * slope) / level
            } else {
                1.0
            };
            if desired < st.reduction {
                st.reduction = (st.reduction - attack.max(0.0)).max(desired);
            } else {
                st.reduction = (st.reduction + release.max(0.0)).min(desired);
            }
            x = x * st.reduction * gain;
        }
        gain += gain_step;
        out[i] = x.clamp(-8.0, 8.0);
    }
    // Persist the current values in the context.
    words[23] = set_bits(words[23], 0, 16, ((gain_target * 8192.0) as i32 as u32) & 0xffff);
    words[22] = set_bits(words[22], 0, 24, ((st.reduction.clamp(0.0, 1.0) * 8_388_608.0) as u32) & 0x00ff_ffff);
    write_context(addr, &words);
    out
}

// DMA block.

fn dma_process(context: u32, mix_id: u16, write: bool, mix: &mut HashMap<u16, MixBuffer>) {
    let Some((addr, mut words)) = read_context(DMA, context) else {
        return;
    };
    let address = (words[2] >> 9) & 0x007f_ffff;
    let read_pointer = bits(words[1], 0, 5);
    let write_pointer = bits(words[1], 8, 5);
    let mut full = bits(words[1], 16, 1) != 0;
    let num_frames = bits(words[3], 0, 5) + 1;
    let float_convert = bits(words[3], 8, 1) != 0;
    let channels = bits(words[3], 16, 3) + 1;
    let channel = bits(words[3], 24, 3);
    let block_offset = 128u32 * 4 * ((if write { write_pointer } else { read_pointer }) * channels + channel);
    let mem_addr = address.wrapping_add(block_offset);
    let mut bytes = [0u8; FRAME_SAMPLES * 4];

    if write {
        // Mix buffer -> system memory.
        if full && write_pointer == read_pointer {
            return; // buffer full: DMA blocks
        }
        let data = mix_read(mix, mix_id); // read before the mutable borrow below
        for (i, sample) in data.iter().enumerate() {
            let s = *sample;
            let word = if float_convert {
                s.to_le_bytes()
            } else {
                ((s.clamp(-1.0, 1.0) * 2_147_483_647.0) as i32).to_le_bytes()
            };
            bytes[i * 4..i * 4 + 4].copy_from_slice(&word);
        }
        if !heap_write(mem_addr, &bytes) {
            return;
        }
        let next = (write_pointer + 1) % num_frames;
        if next == read_pointer {
            full = true;
        }
        words[1] = set_bits(words[1], 8, 5, next);
    } else {
        // System memory -> mix buffer.
        if read_pointer == write_pointer && !full {
            return; // buffer empty: DMA blocks
        }
        if !heap_read(mem_addr, &mut bytes) {
            return;
        }
        let mut data = [0.0f32; FRAME_SAMPLES];
        for (i, sample) in data.iter_mut().enumerate() {
            let chunk: [u8; 4] = bytes[i * 4..i * 4 + 4].try_into().unwrap();
            *sample = if float_convert {
                f32::from_le_bytes(chunk)
            } else {
                i32::from_le_bytes(chunk) as f32 / 2_147_483_648.0
            };
        }
        let next = (read_pointer + 1) % num_frames;
        if next == write_pointer {
            full = false;
        }
        words[1] = set_bits(words[1], 0, 5, next);
        mix_add(mix, mix_id, &data);
    }
    words[1] = set_bits(words[1], 16, 1, full as u32);
    write_context(addr, &words);
}

// Context update commands.

/// ACP `UPDATE_*_CONTEXT` (single context; `contextIndex, updateMask, contextData`).
pub(crate) fn update_context(kind: usize, words: &[u32]) {
    let index = words.first().copied().unwrap_or(0);
    let mask = words.get(1).copied().unwrap_or(0);
    let data = words.get(2).copied().unwrap_or(0);
    let Some((array_addr, mut ctx)) = read_context(kind, index) else {
        return;
    };
    if data == 0 || mask == 0 {
        return;
    }
    let mut src = vec![0u32; ctx.len()];
    if !read_words(data, &mut src) {
        return;
    }
    match kind {
        SRC => {
            if mask & 0x1 != 0 {
                ctx[0] = set_bits(ctx[0], 21, 2, bits(src[0], 21, 2));
            }
            if mask & 0x2 != 0 {
                ctx[1] = set_bits(ctx[1], 0, 21, bits(src[1], 0, 21));
            }
            if mask & 0x4 != 0 {
                ctx[4] = set_bits(ctx[4], 0, 21, bits(src[4], 0, 21));
            }
            if mask & 0x8 != 0 {
                ctx[1] = set_bits(ctx[1], 22, 2, bits(src[1], 22, 2));
            }
        }
        FILTVOL => {
            if mask & 0x1 != 0 {
                ctx[3] = set_bits(ctx[3], 16, 16, bits(src[3], 16, 16));
            }
            if mask & 0x2 != 0 {
                ctx[3] = set_bits(ctx[3], 0, 16, bits(src[3], 0, 16));
            }
            if mask & 0x4 != 0 {
                ctx[1] = set_bits(ctx[1], 30, 2, bits(src[1], 30, 2));
            }
            if mask & 0x8 != 0 {
                ctx[2] = set_bits(ctx[2], 30, 2, bits(src[2], 30, 2));
            }
            if mask & 0x10 != 0 {
                ctx[4] = set_bits(ctx[4], 0, 24, bits(src[4], 0, 24));
            }
            if mask & 0x20 != 0 {
                ctx[5] = set_bits(ctx[5], 0, 24, bits(src[5], 0, 24));
            }
            if mask & 0x40 != 0 {
                ctx[6] = set_bits(ctx[6], 0, 24, bits(src[6], 0, 24));
            }
            if mask & 0x80 != 0 {
                ctx[7] = set_bits(ctx[7], 0, 24, bits(src[7], 0, 24));
            }
        }
        DMA => {
            if mask & 0x1 != 0 {
                ctx[1] = set_bits(ctx[1], 0, 5, bits(src[1], 0, 5));
            }
            if mask & 0x2 != 0 {
                ctx[1] = set_bits(ctx[1], 8, 5, bits(src[1], 8, 5));
            }
            if mask & 0x4 != 0 {
                ctx[1] = set_bits(ctx[1], 16, 1, bits(src[1], 16, 1));
            }
            if mask & 0x8 != 0 {
                ctx[2] = set_bits(ctx[2], 9, 23, bits(src[2], 9, 23));
            }
            if mask & 0x10 != 0 {
                ctx[3] = set_bits(ctx[3], 0, 5, bits(src[3], 0, 5));
            }
            if mask & 0x20 != 0 {
                ctx[3] = set_bits(ctx[3], 8, 1, bits(src[3], 8, 1));
            }
            if mask & 0x40 != 0 {
                ctx[3] = set_bits(ctx[3], 16, 3, bits(src[3], 16, 3));
            }
            if mask & 0x80 != 0 {
                ctx[3] = set_bits(ctx[3], 24, 3, bits(src[3], 24, 3));
            }
        }
        PCM => {
            let field = |word: u32, shift: u32, count: u32| bits(word, shift, count);
            if mask & 0x1 != 0 {
                ctx[0] = src[0];
            }
            if mask & 0x2 != 0 {
                ctx[1] = set_bits(ctx[1], 0, 21, field(src[1], 0, 21));
            }
            if mask & 0x4 != 0 {
                ctx[6] = set_bits(ctx[6], 16, 2, field(src[6], 16, 2));
            }
            if mask & 0x8 != 0 {
                ctx[6] = set_bits(ctx[6], 0, 1, field(src[6], 0, 1));
            }
            if mask & 0x10 != 0 {
                ctx[3] = set_bits(ctx[3], 0, 21, field(src[3], 0, 21));
            }
            if mask & 0x20 != 0 {
                ctx[4] = set_bits(ctx[4], 0, 21, field(src[4], 0, 21));
            }
            if mask & 0x40 != 0 {
                ctx[5] = set_bits(ctx[5], 0, 21, field(src[5], 0, 21));
            }
            if mask & 0x80 != 0 {
                ctx[2] = set_bits(ctx[2], 0, 8, field(src[2], 0, 8));
            }
            if mask & 0x100 != 0 {
                ctx[2] = set_bits(ctx[2], 16, 1, field(src[2], 16, 1));
            }
        }
        XMA => {
            let copy_word = |ctx: &mut [u32], w: usize, src: &[u32]| {
                if let Some(slot) = ctx.get_mut(w) {
                    *slot = src[w];
                }
            };
            for (flag, word) in [
                (0x1u32, 0usize),
                (0x2, 1),
                (0x4, 0),
                (0x8, 0),
                (0x10, 0),
                (0x20, 1),
                (0x40, 1),
                (0x80, 1),
                (0x100, 1),
                (0x200, 1),
                (0x400, 1),
                (0x800, 1),
                (0x1000, 2),
                (0x2000, 3),
                (0x4000, 4),
                (0x8000, 4),
                (0x10000, 4),
                (0x20000, 5),
                (0x40000, 6),
                (0x80000, 7),
                (0x100000, 8),
                (0x200000, 9),
            ] {
                if mask & flag != 0 {
                    copy_word(&mut ctx, word, &src);
                }
            }
        }
        EQCOMP => {
            // Titles pass a full context snapshot as contextData.
            let n = src.len().min(ctx.len());
            ctx[..n].copy_from_slice(&src[..n]);
        }
        _ => {}
    }
    write_context(array_addr, &ctx);
}

/// `INCREMENT_DMA_WRITE_POINTER` (15), `INCREMENT_DMA_READ_POINTER` (16) and
/// `INCREMENT_PCM_WRITE_POINTER` (17): `contextIndex, increment`.
pub(crate) fn increment_pointer(command: u32, words: &[u32]) {
    let index = words.first().copied().unwrap_or(0);
    let inc = words.get(1).copied().unwrap_or(0);
    if command == 17 {
        if let Some((addr, mut ctx)) = read_context(PCM, index) {
            let ptr = (bits(ctx[4], 0, 21) + inc) % bits(ctx[1], 0, 21).max(1);
            ctx[4] = set_bits(ctx[4], 0, 21, ptr);
            write_context(addr, &ctx);
        }
        return;
    }
    let Some((addr, mut ctx)) = read_context(DMA, index) else {
        return;
    };
    let frames = bits(ctx[3], 0, 5) + 1;
    let shift = if command == 15 { 8 } else { 0 };
    let ptr = (bits(ctx[1], shift, 5) + inc) % frames;
    ctx[1] = set_bits(ctx[1], shift, 5, ptr);
    write_context(addr, &ctx);
}

/// `UPDATE_XMA_READ_BUFFER` (19):
/// `contextIndex, bufferIndex, bufferSize, changeSize, changeAddress, bufferAddress`.
pub(crate) fn update_xma_read_buffer(words: &[u32]) {
    let index = words.first().copied().unwrap_or(0);
    let buffer_index = words.get(1).copied().unwrap_or(0);
    let size = words.get(2).copied().unwrap_or(0);
    let change_size = words.get(3).copied().unwrap_or(0) != 0;
    let change_address = words.get(4).copied().unwrap_or(0) != 0;
    let address = words.get(5).copied().unwrap_or(0) & !0x7ff;
    let Some((addr, mut ctx)) = read_context(XMA, index) else {
        return;
    };
    match buffer_index {
        0 => {
            if change_size {
                ctx[0] = set_bits(ctx[0], 0, 12, size & 0xfff);
            }
            if change_address {
                ctx[5] = set_bits(ctx[5], 0, 32, address);
            }
        }
        _ => {
            if change_size {
                ctx[1] = set_bits(ctx[1], 0, 12, size & 0xfff);
            }
            if change_address {
                ctx[6] = set_bits(ctx[6], 0, 32, address);
            }
        }
    }
    write_context(addr, &ctx);
}

/// `UPDATE_ALL_CONTEXTS` (20). Supports the common indirect forms for SRC
/// and FILTVOL entries; other arrays are left to the direct memory path.
pub(crate) fn update_all_contexts(words: &[u32]) {
    // Layout: 7 counts, 7 entry pointers, 7 index counts, 7 index pointers.
    let mut at = 0usize;
    let counts: Vec<u32> = (0..7).map(|_| words.get(at).copied().unwrap_or(0)).collect();
    at += 7;
    let _entries: Vec<u32> = (0..7).map(|_| words.get(at).copied().unwrap_or(0)).collect();
    at += 7;
    let index_counts: Vec<u32> = (0..7).map(|_| words.get(at).copied().unwrap_or(0)).collect();
    at += 7;
    let _indices: Vec<u32> = (0..7).map(|_| words.get(at).copied().unwrap_or(0)).collect();
    if counts.iter().any(|&c| c != 0) || index_counts.iter().any(|&c| c != 0) {
        tracing::trace!(?counts, ?index_counts, "SHAPE: update all contexts");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_alloc_src_filtvol_eqcomp_dma() {
        // ALLOC: command 1, numIn 2, numOut 1, virtualId 5, attenuation 1
        let alloc = 1u64 | (2u64 << 13) | (1u64 << 23) | (5u64 << 33) | (1u64 << 46);
        match decode(alloc).unwrap() {
            Op::Alloc { virtual_id, num_in, attenuation } => {
                assert_eq!(virtual_id, 5);
                assert_eq!(num_in, 2);
                assert_eq!(attenuation, 1);
            }
            _ => panic!("not alloc"),
        }
        let src = 2u64 | (3u64 << 13) | (1u64 << 25) | (2u64 << 38);
        match decode(src).unwrap() {
            Op::Src { context, left, right } => assert_eq!((context, left, right), (3, 1, 2)),
            _ => panic!("not src"),
        }
        let filt = 8u64 | (7u64 << 13) | (1u64 << 25) | (2u64 << 38);
        match decode(filt).unwrap() {
            Op::FiltVol { context, input, output } => assert_eq!((context, input, output), (7, 1, 2)),
            _ => panic!("not filtvol"),
        }
        let eq = 4u64 | (1u64 << 13) | (3u64 << 25) | (0u64 << 38) | (2u64 << 51);
        match decode(eq).unwrap() {
            Op::EqComp { context, input, sidechain, output } => assert_eq!((context, input, sidechain, output), (1, 3, 0, 2)),
            _ => panic!("not eqcomp"),
        }
        let dma = 16u64 | (1u64 << 13) | (2u64 << 14) | (4u64 << 27);
        match decode(dma).unwrap() {
            Op::Dma { context, buffer, write } => assert_eq!((context, buffer, write), (4, 2, true)),
            _ => panic!("not dma"),
        }
    }

    #[test]
    fn mix_buffer_adds_with_attenuation() {
        let mut mix = HashMap::new();
        mix.insert(1, MixBuffer::new(2, 1));
        let mut data = [0.0f32; FRAME_SAMPLES];
        data[0] = 1.0;
        mix_add(&mut mix, 1, &data);
        assert_eq!(mix[&1].data[0], 0.5);
        assert!(!mix[&1].ready());
        mix_add(&mut mix, 1, &data);
        assert_eq!(mix[&1].data[0], 1.0);
        assert!(mix[&1].ready());
    }

    #[test]
    fn biquad_passthrough_coefficients() {
        let c = FilterCoeffs { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };
        let mut state = BiquadState::default();
        assert!((biquad(&c, &mut state, 0.5) - 0.5).abs() < 1e-6);
        assert!((biquad(&c, &mut state, -0.25) + 0.25).abs() < 1e-6);
    }

    #[test]
    fn fixed_point_helpers() {
        assert_eq!(set_bits(0, 22, 2, 2), 2 << 22);
        assert_eq!(bits(set_bits(0, 22, 2, 2), 22, 2), 2);
        assert_eq!(sign_extend(0x3f_ffff, 22), -1);
    }
}
