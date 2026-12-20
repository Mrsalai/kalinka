//! The console's audio decoder (`xapu.dll`): Opus packets in, float PCM out.
//!
//! A title connects once for one kind of processing, gets a block of memory
//! for its packets and output, and then queues per-stream commands
//! (activate, process, reset, deactivate) and dequeues one result per
//! command. Workers decode streams in parallel, but results are dequeued
//! in submission order.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::alloc::Layout;
use std::cell::{RefCell, UnsafeCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use opus_pure::OpusDecoder;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};

use super::xasync::E_INVALIDARG;
use super::xgameruntime::{HRESULT, S_OK};
use crate::{HleModule, hle_export};

pub(super) mod workers;
use workers::{Pool, Workers};

const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
const QUEUE_FULL: HRESULT = 0x8AC8_1000_u32 as i32;
/// No result yet, which titles poll for.
pub(crate) const PENDING_RESULTS: HRESULT = 0x8AC8_1001_u32 as i32;
const INVALID_COMMAND: HRESULT = 0x8AC8_1002_u32 as i32;
const INVALID_STREAM: HRESULT = 0x8AC8_1003_u32 as i32;
const ALREADY_ACTIVE: HRESULT = 0x8AC8_1005_u32 as i32;
const BAD_PACKET: HRESULT = 0x8AC8_1008_u32 as i32;

/// Processing kinds (`XApuProcessType`).
const DECODE_OPUS: u32 = 1;
const DECODE_CONVERT_OPUS: u32 = 2;
const CONVERT_PCM: u32 = 3;

const ACTIVATE: u32 = 1;
const DEACTIVATE: u32 = 2;
const PROCESS: u32 = 3;
const NOTIFY: u32 = 4;
const RESET: u32 = 5;

/// Command options: signal the connection's event when the result is ready;
/// give out converted frames without waiting for a whole output; (with a
/// reset) reset the decoder only.
const SIGNAL: u32 = 1;
const FLUSH: u32 = 2;
const RESET_DECODER: u32 = 4;
/// Connect options.
const DEINTERLEAVED_INPUT: u32 = 2;
const DEINTERLEAVED_OUTPUT: u32 = 4;
const RESULT_EVENT: u32 = 8;

/// The longest Opus packet duration at 48 kHz (120 ms).
const MAX_FRAMES: usize = 5760;

#[repr(C)]
pub struct ConnectInput {
    process: u32,
    streams: u32,
    commands_per_stream: u32,
    memory: u32,
    frames_per_output: u32,
    options: u32,
}

#[repr(C)]
pub struct ConnectOutput {
    memory: *mut c_void,
    result_event: HANDLE,
}

/// What every command starts with, and what its result echoes.
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct CommandId {
    kind: u32,
    stream: u32,
    sequence: u32,
    options: u32,
    context: u64,
}

#[repr(C, packed)]
struct Activate {
    id: CommandId,
    channels: u32,
    init_length: u32,
    init: *const c_void,
    start_pitch: f32,
    processing_length: u32,
    processing: *mut c_void,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Process {
    id: CommandId,
    pitch_ramp: f32,
    target_pitch: f32,
    first_frame: u32,
    frame_count: u32,
    input_length: u32,
    input: *const u8,
    output_length: u32,
    output: *mut u8,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct ApuResult {
    id: CommandId,
    state: u32,
    state_data: u64,
    usec: u64,
    error: HRESULT,
    frames: u32,
    output_length: u32,
    output: *mut u8,
    pitch: f32,
    input_length: u32,
    input: *const u8,
}

// SAFETY: the raw pointers are title addresses carried through, never
// dereferenced after the result is made.
unsafe impl Send for ApuResult {}

pub struct Connection {
    memory: *mut u8,
    layout: Layout,
    per_stream: u32,
    asynchronous: bool,
    shared: Arc<Shared>,
    state: Mutex<State>,
}

enum Decoder {
    Lib(larp_opus::Decoder),
    Pure(OpusDecoder),
}

/// Whether `libopus 1.5.2` is used for Opus decoding (default ON;
/// set `LARP_OPUS=pure` to fall back to `opus-pure`).
fn use_libopus() -> bool {
    static USE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *USE.get_or_init(|| {
        let on = !matches!(
            std::env::var("LARP_OPUS").as_deref().map(str::trim),
            Ok("pure") | Ok("opus-pure") | Ok("0")
        );
        if on {
            tracing::info!("audio decoder: Opus packets decoded with libopus 1.5.2 (set LARP_OPUS=pure for opus-pure)");
        }
        on
    })
}

impl Decoder {
    fn new(rate: u32, channels: usize) -> Result<Self, String> {
        if use_libopus() {
            larp_opus::Decoder::new(rate, channels)
                .map(Self::Lib)
                .map_err(|e| format!("libopus {}", e.0))
        } else {
            OpusDecoder::new(rate as i32, channels)
                .map(Self::Pure)
                .map_err(|e| format!("{e:?}"))
        }
    }

    fn channels(&self) -> usize {
        match self {
            Self::Lib(d) => d.channels(),
            Self::Pure(d) => d.channels(),
        }
    }

    fn reset_state(&mut self) {
        match self {
            Self::Lib(d) => {
                let _ = d.reset_state();
            }
            Self::Pure(d) => {
                let _ = d.reset_state();
            }
        }
    }

    fn decode(&mut self, packet: &[u8], max_frames: usize, pcm: &mut [f32]) -> Result<usize, String> {
        match self {
            Self::Lib(d) => d
                .decode(packet, max_frames, pcm)
                .map_err(|e| format!("libopus {}", e.0)),
            Self::Pure(d) => d
                .decode(packet, max_frames, pcm)
                .map_err(|e| format!("{e:?}")),
        }
    }
}

/// `XApuStateOptions`.
const OUTPUT_READY: u32 = 1;
const NEED_MORE_INPUT: u32 = 2;
const MORE_OUTPUT_AVAILABLE: u32 = 4;

/// The pitches the converter takes (1/8 to 8/1).
const PITCHES: std::ops::RangeInclusive<f32> = 0.125..=8.0;

/// Most input or output frames a converter keeps at once (about 2.7 s at
/// 48 kHz), and most input bytes one command may carry.
const MAX_CONVERT_FRAMES: usize = 131_072;
const MAX_CONVERT_INPUT_BYTES: u32 = 1 << 20;

/// A stream's sample-rate converter: `pitch` input frames per output frame,
/// read between neighbouring input frames (linear), the pitch moving toward
/// each command's target by its ramp rate per output frame.
struct Converter {
    channels: usize,
    start_pitch: f32,
    pitch: f32,
    /// Input frames not used up yet (interleaved, starting at `input_head`),
    /// and where in them the next output frame is read.
    input: Vec<f32>,
    input_head: usize,
    pos: f64,
    /// Converted frames not given out yet (interleaved).
    output: VecDeque<f32>,
}

impl Converter {
    fn initial_pitch(pitch: f32) -> f32 {
        if pitch.is_finite() {
            pitch.clamp(*PITCHES.start(), *PITCHES.end())
        } else {
            1.0
        }
    }

    fn new(channels: usize, start_pitch: f32) -> Converter {
        let start_pitch = Self::initial_pitch(start_pitch);
        Converter {
            channels,
            start_pitch,
            pitch: start_pitch,
            input: Vec::new(),
            input_head: 0,
            pos: 0.0,
            output: VecDeque::new(),
        }
    }

    fn reset(&mut self) {
        self.pitch = self.start_pitch;
        self.input.clear();
        self.input_head = 0;
        self.pos = 0.0;
        self.output.clear();
    }

    fn input_frames(&self) -> usize {
        (self.input.len() - self.input_head) / self.channels
    }

    /// Converts as far as the input reaches (an output frame needs the
    /// input frame after its position); the input frames used up.
    // shortcut: linear interpolation, not the hardware's filter.
    fn run(&mut self, target: f32, ramp: f32) -> usize {
        let channels = self.channels;
        let active = &self.input[self.input_head..];
        let frames = active.len() / channels;
        let room = MAX_CONVERT_FRAMES.saturating_sub(self.output.len() / channels);
        let target = if target.is_finite() {
            target.clamp(*PITCHES.start(), *PITCHES.end())
        } else {
            self.pitch
        };
        let ramp = ramp.abs();
        // The zero-phase 1:1 span needs no per-frame pitch/cursor updates.
        if self.pitch == 1.0
            && target == 1.0
            && ramp == 0.0
            && self.pos.to_bits() == 0
            && frames > 1
            && room > 0
        {
            let used = (frames - 1).min(room);
            Self::append_unity(&mut self.output, active, used * channels, channels);
            self.input_head += used * channels;
            self.compact_input();
            return used;
        }
        while (self.pos as usize) + 1 < frames && self.output.len() / channels < MAX_CONVERT_FRAMES {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for c in 0..channels {
                let (a, b) = (active[i * channels + c], active[(i + 1) * channels + c]);
                self.output.push_back(a + (b - a) * t);
            }
            self.pos += f64::from(self.pitch);
            // No ramp: straight to the target.
            self.pitch = if ramp == 0.0 {
                target
            } else if self.pitch < target {
                (self.pitch + ramp).min(target)
            } else {
                (self.pitch - ramp).max(target)
            };
        }
        let used = (self.pos as usize).min(frames);
        self.input_head += used * channels;
        self.pos -= used as f64;
        self.compact_input();
        used
    }

    /// Retains the interpolation expression, including its NaN and
    /// signed-zero behavior, while appending a whole span at once.
    #[inline(never)]
    fn append_unity(output: &mut VecDeque<f32>, active: &[f32], samples: usize, channels: usize) {
        output.extend(
            active[..samples]
                .iter()
                .zip(&active[channels..])
                .map(|(&a, &b)| a + (b - a) * 0.0),
        );
    }

    /// Reclaims consumed prefix without shifting on every command: clears
    /// immediately when empty, or compacts once at least half of `input` has
    /// been consumed.
    fn compact_input(&mut self) {
        if self.input_head == 0 {
            return;
        }
        let remaining = self.input.len() - self.input_head;
        if remaining == 0 {
            self.input.clear();
            self.input_head = 0;
        } else if self.input_head * 2 >= self.input.len() {
            self.input.copy_within(self.input_head.., 0);
            self.input.truncate(remaining);
            self.input_head = 0;
        }
    }
}

/// An active stream: its Opus decoder (decoding kinds) and its converter
/// (converting kinds).
struct Stream {
    decoder: Option<Decoder>,
    converter: Option<Converter>,
}

impl Stream {
    fn new(process: u32, channels: u32, start_pitch: f32) -> Option<Stream> {
        if !(1..=2).contains(&channels) {
            return None;
        }
        let channels = channels as usize;
        let decoder = match process {
            CONVERT_PCM => None,
            _ => Some(Decoder::new(48_000, channels).ok()?),
        };
        let converter = (process != DECODE_OPUS).then(|| Converter::new(channels, start_pitch));
        Some(Stream { decoder, converter })
    }

    fn channels(&self) -> usize {
        match (&self.decoder, &self.converter) {
            (Some(decoder), _) => decoder.channels(),
            (_, Some(converter)) => converter.channels,
            _ => unreachable!("a stream has a decoder or converter"),
        }
    }

    /// A new activation, with no decoded history or queued converted samples.
    fn restart(&mut self, start_pitch: f32) {
        if let Some(converter) = &mut self.converter {
            converter.start_pitch = Converter::initial_pitch(start_pitch);
        }
        self.reset(false);
    }

    /// Back to as activated: the decoder and the converter, or with
    /// `RESET_DECODER` the decoder only.
    fn reset(&mut self, decoder_only: bool) {
        if let Some(d) = &mut self.decoder {
            d.reset_state();
        }
        if let Some(c) = &mut self.converter
            && !decoder_only
        {
            c.reset();
        }
    }

    /// One command of a converting kind: its frames (an Opus packet decoded,
    /// from `first_frame` on and at most `frame_count`, or the title's float
    /// PCM) go into the converter, and a whole output of converted frames
    /// comes out once there is one (all there is, with `FLUSH`).
    fn convert(
        &mut self,
        options: u32,
        chunk: usize,
        command: &Process,
        pcm: &mut Vec<f32>,
        result: &mut ApuResult,
    ) {
        let Some(converter) = &mut self.converter else {
            result.error = INVALID_STREAM;
            return;
        };
        let channels = converter.channels;
        let (input, input_length) = (command.input, command.input_length);
        let (output, output_length) = (command.output, command.output_length);
        (result.input, result.input_length, result.output) = (input, input_length, output);
        if output.is_null() || (input_length > 0 && input.is_null()) {
            result.error = E_INVALIDARG;
            return;
        }
        if input_length > MAX_CONVERT_INPUT_BYTES {
            result.error = E_INVALIDARG;
            return;
        }
        if input_length > 0 {
            let bytes = input_length as usize;
            let room = MAX_CONVERT_FRAMES.saturating_sub(converter.input_frames());
            if self.decoder.is_some() {
                let wanted = (command.frame_count as usize).min(MAX_FRAMES);
                if wanted > room {
                    result.error = QUEUE_FULL;
                    return;
                }
            } else if bytes / 4 / channels > room {
                result.error = QUEUE_FULL;
                return;
            }
            // SAFETY: non-null `input` in the title's connection memory with `input_length > 0`.
            let bytes = unsafe { std::slice::from_raw_parts(input, bytes) };
            match &mut self.decoder {
                Some(decoder) => {
                    let Some(kept) = decode_into_scratch(
                        decoder,
                        bytes,
                        pcm,
                        command.first_frame,
                        command.frame_count as usize,
                    ) else {
                        result.error = BAD_PACKET;
                        return;
                    };
                    converter.input.extend_from_slice(kept);
                }
                None => {
                    let chunks = bytes.as_chunks::<4>().0;
                    let count = chunks.len() / channels;
                    converter.input.reserve(count * channels);
                    if options & DEINTERLEAVED_INPUT != 0 && channels == 2 {
                        for i in 0..count {
                            converter.input.push(f32::from_le_bytes(chunks[i]));
                            converter.input.push(f32::from_le_bytes(chunks[count + i]));
                        }
                    } else {
                        converter.input.extend(
                            chunks[..count * channels]
                                .iter()
                                .map(|b| f32::from_le_bytes(*b)),
                        );
                    }
                }
            }
        }
        let total_input_frames = converter.input_frames();
        let used = converter.run(command.target_pitch, command.pitch_ramp);
        let used_here = used.min(total_input_frames);

        let deinterleaved = options & DEINTERLEAVED_OUTPUT != 0 && channels == 2;
        let ready = converter.output.len() / channels;
        let flush = command.id.options & FLUSH != 0;
        let mut give = if ready >= chunk { chunk } else if flush { ready } else { 0 };
        // Room: a deinterleaved output has its second channel at `chunk`.
        let room = output_length as usize / 4;
        give = give.min(if deinterleaved {
            room.saturating_sub(chunk).min(chunk)
        } else {
            room / channels
        });
        // SAFETY: inside the title's output buffer of `output_length` bytes;
        // written as bytes because it need not be aligned.
        let write = |at: usize, v: f32| unsafe { output.add(at * 4).cast::<[u8; 4]>().write_unaligned(v.to_le_bytes()) };
        let samples = give * channels;
        let values = converter.output.range(..samples).enumerate();
        if deinterleaved {
            values.for_each(|(i, &v)| write(i / 2 + (i % 2) * chunk, v));
        } else {
            values.for_each(|(i, &v)| write(i, v));
        }
        converter.output.drain(..samples);
        let left = converter.output.len() / channels;
        result.frames = give as u32;
        result.output_length = match (give, deinterleaved) {
            (0, _) => 0,
            (_, true) => ((chunk + give) * 4) as u32,
            _ => (give * channels * 4) as u32,
        };
        result.pitch = converter.pitch;
        result.state = (u32::from(give > 0) * OUTPUT_READY)
            | if left >= chunk {
                MORE_OUTPUT_AVAILABLE
            } else {
                NEED_MORE_INPUT
            };
        // As u16s: converted frames kept, input frames converted by this
        // command, an internal value, input frames kept unconverted.
        let kept = converter.input_frames() as u64;
        result.state_data =
            (left as u64).min(0xffff) | (used_here as u64).min(0xffff) << 16 | kept.min(0xffff) << 48;
    }
}

/// Decodes one Opus packet into `pcm`, returning the requested frame slice
/// (`first_frame..`, at most `max_frames` frames), or `None` on a bad packet.
fn decode_into_scratch<'a>(
    decoder: &mut Decoder,
    packet: &[u8],
    pcm: &'a mut Vec<f32>,
    first_frame: u32,
    max_frames: usize,
) -> Option<&'a [f32]> {
    let channels = decoder.channels();
    let needed = MAX_FRAMES * channels;
    if pcm.len() < needed {
        pcm.resize(needed, 0.0);
    }
    let decoded = decoder.decode(packet, MAX_FRAMES, &mut pcm[..needed]).ok()?;
    let first = (first_frame as usize).min(decoded);
    let count = (decoded - first).min(max_frames);
    Some(&pcm[first * channels..(first + count) * channels])
}

struct Shared {
    event: usize,
    options: u32,
    process: u32,
    /// Frames in each converted output (0 for plain decoding).
    chunk: usize,
    streams: Vec<Mutex<Option<Stream>>>,
    spare: Mutex<Vec<Stream>>,
    /// Commands queued and not yet run: disconnecting waits for them.
    in_flight: AtomicU32,
    /// Signalled results done and not yet dequeued (LarpCity `#3858`).
    owed: AtomicU32,
}

struct State {
    /// Results not yet dequeued, per stream.
    queued: Vec<u32>,
    results: VecDeque<Arc<Slot>>,
    commands: u32,
    dequeued: u32,
}

struct Slot {
    signal: bool,
    done: AtomicBool,
    result: UnsafeCell<ApuResult>,
}

// SAFETY: enqueue initializes a fresh slot and gives exactly one non-Clone
// Job to run (inline fallback only receives an unsent job). Only that job
// accesses result until it publishes done with Release, including on decode
// failure or caught panic. The queue reads only after an Acquire of true and
// pops once under the state lock. Slots are never reset. Counting, dropping
// a job and disconnecting never read the cell; each owner keeps an Arc alive.
unsafe impl Sync for Slot {}

impl Slot {
    fn is_done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
}

enum Command {
    Activate { channels: u32, start_pitch: f32 },
    Deactivate,
    Reset { decoder_only: bool },
    Notify,
    Process(Process),
}

struct Job {
    shared: Arc<Shared>,
    stream: usize,
    signal: bool,
    wake_owed: bool,
    command: Command,
    slot: Arc<Slot>,
}

// SAFETY: `Process` carries title buffer addresses in connection memory, which
// lives until disconnect drains `shared.in_flight` to zero.
unsafe impl Send for Job {}

/// `LARP_AUDIO_ASYNC` (default on): run Opus decode and DSP convolution
/// (`dsp.rs`) on dedicated high-priority threads off the title's audio thread.
pub(crate) fn asynchronous() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = !cfg!(test) && std::env::var("LARP_AUDIO_ASYNC").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, "audio: Opus decode and DSP convolution on dedicated threads (LARP_AUDIO_ASYNC)");
        on
    })
}

fn workers() -> &'static Workers<Job> {
    static WORKERS: OnceLock<Workers<Job>> = OnceLock::new();
    WORKERS.get_or_init(|| Workers::new(Pool::Apu, run))
}

thread_local! {
    static PCM: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
}

fn run(job: Job) {
    let Job { shared, stream, signal, wake_owed, command, slot } = job;
    // SAFETY: this job owns the unpublished result (see Slot).
    let before = unsafe { slot.result.get().read() };
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        execute(&shared, stream, command, before)
    }));
    let result = ran.unwrap_or_else(|_| {
        tracing::error!(stream, "audio decoder: a command panicked; stream deactivated");
        *shared.streams[stream].lock().unwrap_or_else(|e| e.into_inner()) = None;
        ApuResult { error: E_FAIL, ..before }
    });
    // SAFETY: final access by the sole producer, before publishing done.
    unsafe { slot.result.get().write(result) };
    if signal {
        shared.owed.fetch_add(1, Ordering::AcqRel);
    }
    slot.done.store(true, Ordering::Release);
    if shared.event != 0 && (signal || (wake_owed && shared.owed.load(Ordering::Acquire) != 0)) {
        // SAFETY: our event, closed only once `in_flight` reaches zero.
        unsafe { SetEvent(shared.event as HANDLE) };
    }
    shared.in_flight.fetch_sub(1, Ordering::AcqRel);
}

fn execute(shared: &Shared, stream: usize, command: Command, before: ApuResult) -> ApuResult {
    let mut result = before;
    let mut decoder = shared.streams[stream].lock().unwrap_or_else(|e| e.into_inner());
    match command {
        Command::Activate { channels, start_pitch } => {
            tracing::trace!(stream, channels, process = shared.process, "audio stream: activated");
            result.error = if decoder.is_some() {
                ALREADY_ACTIVE
            } else {
                let reused = {
                    let mut spare = shared.spare.lock().unwrap_or_else(|e| e.into_inner());
                    spare
                        .iter()
                        .rposition(|s| s.channels() == channels as usize)
                        .map(|at| spare.swap_remove(at))
                };
                if let Some(mut s) = reused {
                    s.restart(start_pitch);
                    *decoder = Some(s);
                    S_OK
                } else {
                    match Stream::new(shared.process, channels, start_pitch) {
                        Some(s) => {
                            *decoder = Some(s);
                            S_OK
                        }
                        None => {
                            odd("Opus stream: activation refused", stream, format_args!("channels={channels}"));
                            E_INVALIDARG
                        }
                    }
                }
            };
        }
        Command::Deactivate => {
            if let Some(s) = decoder.take() {
                shared.spare.lock().unwrap_or_else(|e| e.into_inner()).push(s);
            }
        }
        Command::Reset { decoder_only } => {
            if let Some(s) = decoder.as_mut() {
                s.reset(decoder_only);
            }
        }
        Command::Notify => {}
        Command::Process(command) => match decoder.as_mut() {
            Some(s) if s.converter.is_none() => {
                let d = s.decoder.as_mut().expect("decoding stream has a decoder");
                PCM.with_borrow_mut(|pcm| process(d, shared.options, &command, pcm, &mut result));
            }
            Some(s) => PCM.with_borrow_mut(|pcm| {
                s.convert(shared.options, shared.chunk, &command, pcm, &mut result)
            }),
            None => {
                odd("Opus stream: packet for a stream not active", stream, format_args!(""));
                result.error = INVALID_STREAM;
            }
        },
    }
    result
}

fn lock(c: &Connection) -> std::sync::MutexGuard<'_, State> {
    c.state.lock().unwrap_or_else(|e| e.into_inner())
}

pub extern "system" fn XApuConnect(
    input: *const ConnectInput,
    output: *mut ConnectOutput,
    handle: *mut *mut Connection,
) -> HRESULT {
    if input.is_null() || output.is_null() || handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    let input = unsafe { &*input };
    if !(1..=500).contains(&input.streams)
        || !(1..=16).contains(&input.commands_per_stream)
        || input.memory == 0
    {
        return E_INVALIDARG;
    }
    // Converted outputs come in one of these sizes; decoding alone has none.
    match (input.process, input.frames_per_output) {
        (DECODE_OPUS, 0) => {}
        (DECODE_CONVERT_OPUS | CONVERT_PCM, 256 | 480 | 512 | 960 | 1024) => {}
        (DECODE_OPUS | DECODE_CONVERT_OPUS | CONVERT_PCM, _) => return E_INVALIDARG,
        (process, _) => {
            tracing::warn!(process, "audio decoder: processing kind not implemented");
            return E_NOTIMPL;
        }
    }
    let Ok(layout) = Layout::from_size_align(input.memory as usize, 16) else {
        return E_INVALIDARG;
    };
    // SAFETY: non-zero size.
    let memory = unsafe { std::alloc::alloc_zeroed(layout) };
    if memory.is_null() {
        return E_OUTOFMEMORY;
    }
    let event = if input.options & RESULT_EVENT != 0 {
        // SAFETY: plain auto-reset event, no name.
        unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) }
    } else {
        std::ptr::null_mut()
    };
    let streams = input.streams as usize;
    tracing::debug!(
        streams,
        memory = input.memory,
        options = input.options,
        "audio decoder: connected"
    );
    let connection = Box::new(Connection {
        memory,
        layout,
        per_stream: input.commands_per_stream,
        asynchronous: asynchronous(),
        shared: Arc::new(Shared {
            event: event as usize,
            options: input.options,
            process: input.process,
            chunk: input.frames_per_output as usize,
            streams: (0..streams).map(|_| Mutex::new(None)).collect(),
            spare: Mutex::new(Vec::with_capacity(streams * 2)),
            in_flight: AtomicU32::new(0),
            owed: AtomicU32::new(0),
        }),
        state: Mutex::new(State {
            queued: vec![0; streams],
            results: VecDeque::with_capacity(streams * input.commands_per_stream as usize),
            commands: 0,
            dequeued: 0,
        }),
    });
    // SAFETY: checked non-null.
    unsafe {
        output.write(ConnectOutput {
            memory: memory.cast(),
            result_event: event,
        });
        handle.write(Box::into_raw(connection));
    }
    S_OK
}

pub extern "system" fn XApuDisconnect(handle: *mut Connection) -> HRESULT {
    if handle.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: made by `XApuConnect`; disconnected once.
    let connection = unsafe { Box::from_raw(handle) };
    super::dsp::wait_until_none(&connection.shared.in_flight, "audio decoder: disconnect");
    if connection.shared.event != 0 {
        // SAFETY: our event.
        unsafe { CloseHandle(connection.shared.event as HANDLE) };
    }
    // SAFETY: allocated in `XApuConnect` with this layout.
    unsafe { std::alloc::dealloc(connection.memory, connection.layout) };
    S_OK
}

pub extern "system" fn XApuEnqueueCommand(
    handle: *mut Connection,
    command: *const CommandId,
    total: *mut u32,
) -> HRESULT {
    if handle.is_null() || command.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`; every command starts with an id.
    let (connection, id) = unsafe { (&*handle, command.read_unaligned()) };
    let stream = id.stream as usize;
    if stream >= connection.shared.streams.len() {
        return INVALID_STREAM;
    }
    let parsed = match id.kind {
        ACTIVATE => {
            // SAFETY: an activate command is this struct.
            let activate = unsafe { command.cast::<Activate>().read_unaligned() };
            Command::Activate {
                channels: activate.channels,
                start_pitch: activate.start_pitch,
            }
        }
        DEACTIVATE => Command::Deactivate,
        RESET => Command::Reset {
            decoder_only: id.options & RESET_DECODER != 0,
        },
        NOTIFY => Command::Notify,
        PROCESS => {
            // SAFETY: a process command is this struct.
            let cmd = unsafe { command.cast::<Process>().read_unaligned() };
            Command::Process(cmd)
        }
        _ => return INVALID_COMMAND,
    };
    enqueue(connection, id, parsed, |commands, job| {
        if !total.is_null() {
            // SAFETY: optional out parameter.
            unsafe { total.write(commands) };
        }
        if connection.asynchronous {
            if let Err(job) = workers().send(stream, job) {
                run(job);
            }
        } else {
            run(job);
        }
    })
}

fn enqueue(
    connection: &Connection,
    id: CommandId,
    command: Command,
    dispatch: impl FnOnce(u32, Job),
) -> HRESULT {
    let stream = id.stream as usize;
    let signal = id.options & SIGNAL != 0;
    let slot = Arc::new(Slot {
        signal,
        done: AtomicBool::new(false),
        result: UnsafeCell::new(ApuResult {
            id,
            state: 0,
            state_data: 0,
            usec: 0,
            error: S_OK,
            frames: 0,
            output_length: 0,
            output: std::ptr::null_mut(),
            pitch: 1.0,
            input_length: 0,
            input: std::ptr::null(),
        }),
    });
    let mut state = lock(connection);
    if state.queued[stream] >= connection.per_stream {
        return QUEUE_FULL;
    }
    state.queued[stream] += 1;
    state.commands = state.commands.wrapping_add(1);
    state.results.push_back(Arc::clone(&slot));
    connection.shared.in_flight.fetch_add(1, Ordering::AcqRel);
    let job = Job {
        shared: Arc::clone(&connection.shared),
        stream,
        signal,
        wake_owed: connection.asynchronous,
        command,
        slot,
    };
    // Keep result reservation and dispatch in the same critical section
    // (LarpCity #3858). Otherwise another producer can send a packet before
    // its stream's activation. The FIFO is unbounded and run never locks state.
    dispatch(state.commands, job);
    drop(state);
    S_OK
}

/// Decodes one packet into the command's output buffer, keeping the frames
/// from `first_frame` on, at most `frame_count` of them.
fn process(
    decoder: &mut Decoder,
    options: u32,
    command: &Process,
    pcm: &mut Vec<f32>,
    result: &mut ApuResult,
) {
    let channels = decoder.channels();
    let (input, input_length) = (command.input, command.input_length);
    let (output, output_length) = (command.output, command.output_length);
    result.input = input;
    result.input_length = input_length;
    result.output = output;
    if input.is_null() || output.is_null() || input_length == 0 {
        result.error = E_INVALIDARG;
        return;
    }
    // SAFETY: the title's packet in its connection memory.
    let packet = unsafe { std::slice::from_raw_parts(input, input_length as usize) };
    let needed = MAX_FRAMES * channels;
    if pcm.len() < needed {
        pcm.resize(needed, 0.0);
    }
    let decoded = match decoder.decode(packet, MAX_FRAMES, &mut pcm[..needed]) {
        Ok(n) => n,
        Err(e) => {
            odd("Opus stream: packet did not decode", command.id.stream as usize, format_args!("bytes={input_length} {e:?}"));
            result.error = BAD_PACKET;
            return;
        }
    };
    let first = (command.first_frame as usize).min(decoded);
    let frames = (decoded - first)
        .min(command.frame_count as usize)
        .min(output_length as usize / (4 * channels));
    let kept = &pcm[first * channels..(first + frames) * channels];
    // SAFETY: `frames` is capped by the output byte length, and the guest
    // buffer can be unaligned.
    let write = |at: usize, value: f32| unsafe {
        output
            .add(at * 4)
            .cast::<[u8; 4]>()
            .write_unaligned(value.to_le_bytes());
    };
    if options & DEINTERLEAVED_OUTPUT != 0 && channels == 2 {
        for (i, frame) in kept.as_chunks::<2>().0.iter().enumerate() {
            write(i, frame[0]);
            write(frames + i, frame[1]);
        }
    } else {
        // SAFETY: PCM and guest output are disjoint, with room for the kept samples.
        unsafe {
            std::ptr::copy_nonoverlapping(kept.as_ptr().cast::<u8>(), output, kept.len() * 4)
        };
    }
    result.frames = frames as u32;
    result.output_length = (frames * channels * 4) as u32;
    if frames == 0 {
        odd(
            "Opus stream: packet gave no frames",
            command.id.stream as usize,
            format_args!(
                "decoded={decoded} first_frame={} frame_count={} output_bytes={output_length}",
                { command.first_frame },
                { command.frame_count }
            ),
        );
    }
}

/// TEMPORARY (phone audio): the first few of each kind of Opus command that gives the title no
/// sound, which the title is otherwise told only by a result's error or length.
fn odd(what: &'static str, stream: usize, detail: std::fmt::Arguments) {
    static SAID: Mutex<Vec<(&'static str, u32)>> = Mutex::new(Vec::new());
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    let count = match said.iter_mut().find(|(w, _)| *w == what) {
        Some((_, n)) => n,
        None => {
            said.push((what, 0));
            &mut said.last_mut().expect("pushed").1
        }
    };
    *count += 1;
    if *count <= 20 || count.is_power_of_two() {
        tracing::debug!(stream, count = *count, "{what}: {detail}");
    }
}

pub extern "system" fn XApuDequeueResult(handle: *mut Connection, out: *mut ApuResult) -> HRESULT {
    if handle.is_null() || out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: a connection from `XApuConnect`.
    let connection = unsafe { &*handle };
    let mut state = lock(connection);
    if !state.results.front().is_some_and(|s| s.is_done()) {
        return PENDING_RESULTS;
    }
    let slot = state.results.pop_front().expect("checked front");
    if slot.signal {
        connection.shared.owed.fetch_sub(1, Ordering::AcqRel);
    }
    // SAFETY: is_done acquired this slot's publication under the queue lock.
    let result = unsafe { slot.result.get().read() };
    let stream = result.id.stream as usize;
    state.queued[stream] -= 1;
    state.dequeued = state.dequeued.wrapping_add(1);
    // SAFETY: the title passes room for one result.
    unsafe { out.write_unaligned(result) };
    S_OK
}

pub extern "system" fn XApuGetResultCount(handle: *mut Connection, total: *mut u32) -> u32 {
    if handle.is_null() {
        return 0;
    }
    // SAFETY: a connection from `XApuConnect`.
    let state = lock(unsafe { &*handle });
    if !total.is_null() {
        // SAFETY: optional out parameter.
        unsafe { total.write(state.dequeued) };
    }
    state.results.iter().take_while(|s| s.is_done()).count() as u32
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "apu",
        dlls: &["xapu.dll"],
        exports: vec![
            hle_export!(XApuConnect),
            hle_export!(XApuDisconnect),
            hle_export!(XApuEnqueueCommand),
            hle_export!(XApuDequeueResult),
            hle_export!(XApuGetResultCount),
        ],
    }
}

#[cfg(test)]
#[test]
fn converter_caps_its_input_and_output_queues() {
    let mut converter = Converter::new(2, 1.0);
    converter
        .input
        .resize(2 * (MAX_CONVERT_FRAMES + 64), 0.25);
    assert_eq!(converter.run(1.0, 0.0), MAX_CONVERT_FRAMES);
    assert_eq!(converter.output.len(), 2 * MAX_CONVERT_FRAMES);
    let kept = converter.input_frames();
    assert!(kept > 0);
    assert_eq!(converter.run(1.0, 0.0), 0);
    assert_eq!(converter.input_frames(), kept);
    assert_eq!(converter.output.len(), 2 * MAX_CONVERT_FRAMES);
}

#[cfg(test)]
#[test]
fn out_of_order_worker_completion_only_publishes_the_ready_prefix() {
    let input = ConnectInput {
        process: DECODE_OPUS,
        streams: 2,
        commands_per_stream: 1,
        memory: 16,
        frames_per_output: 0,
        options: 0,
    };
    let mut output = std::mem::MaybeUninit::uninit();
    let mut handle = std::ptr::null_mut();
    assert_eq!(XApuConnect(&input, output.as_mut_ptr(), &mut handle), S_OK);
    // SAFETY: the connection stays live until both workers finish.
    let connection = unsafe { &*handle };
    let mut jobs = Vec::new();
    for stream in 0..2 {
        let id = CommandId { kind: NOTIFY, stream, sequence: 1, options: SIGNAL, context: 0 };
        assert_eq!(enqueue(connection, id, Command::Notify, |_, job| jobs.push(job)), S_OK);
    }
    let second = jobs.pop().unwrap();
    std::thread::spawn(move || run(second)).join().unwrap();
    let mut out = std::mem::MaybeUninit::uninit();
    assert_eq!(XApuGetResultCount(handle, std::ptr::null_mut()), 0);
    assert_eq!(XApuDequeueResult(handle, out.as_mut_ptr()), PENDING_RESULTS);
    let first = jobs.pop().unwrap();
    let worker = std::thread::spawn(move || run(first));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while XApuGetResultCount(handle, std::ptr::null_mut()) != 2 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    for expected in 0..2 {
        assert_eq!(XApuDequeueResult(handle, out.as_mut_ptr()), S_OK);
        // SAFETY: the successful dequeue initialized this result.
        let stream = unsafe { out.assume_init() }.id.stream;
        assert_eq!(stream, expected);
    }
    assert_eq!(connection.shared.owed.load(Ordering::Acquire), 0);
    assert_eq!(XApuDisconnect(handle), S_OK);
    worker.join().unwrap();
}

#[cfg(test)]
#[test]
fn result_reservation_stays_exclusive_through_dispatch() {
    let input = ConnectInput {
        process: DECODE_OPUS,
        streams: 1,
        commands_per_stream: 2,
        memory: 16,
        frames_per_output: 0,
        options: 0,
    };
    let mut output = std::mem::MaybeUninit::uninit();
    let mut handle = std::ptr::null_mut();
    assert_eq!(XApuConnect(&input, output.as_mut_ptr(), &mut handle), S_OK);
    // SAFETY: the connection stays live through the last dequeue.
    let connection = unsafe { &*handle };
    let mut jobs = VecDeque::new();
    for sequence in 1..=3 {
        let id = CommandId {
            kind: NOTIFY,
            stream: 0,
            sequence,
            options: 0,
            context: 0,
        };
        let status = enqueue(connection, id, Command::Notify, |total, job| {
            // A second submitter cannot reserve its slot and overtake us,
            // even if we are descheduled immediately before the FIFO send.
            assert!(matches!(
                connection.state.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
            assert_eq!(total, sequence);
            jobs.push_back(job);
        });
        assert_eq!(status, if sequence <= 2 { S_OK } else { QUEUE_FULL });
    }
    assert_eq!(jobs.len(), 2);
    assert_eq!(XApuGetResultCount(handle, std::ptr::null_mut()), 0);
    for (index, job) in jobs.into_iter().enumerate() {
        run(job);
        let mut out = std::mem::MaybeUninit::uninit();
        assert_eq!(XApuDequeueResult(handle, out.as_mut_ptr()), S_OK);
        // SAFETY: a successful dequeue initializes the complete result.
        let sequence = unsafe { out.assume_init() }.id.sequence;
        assert_eq!(sequence, index as u32 + 1);
    }
    assert_eq!(connection.shared.in_flight.load(Ordering::Acquire), 0);
    assert_eq!(XApuDisconnect(handle), S_OK);
}
