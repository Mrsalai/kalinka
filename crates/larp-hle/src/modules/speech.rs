//! Accessibility: speech synthesis for the title's in-game screen narration.
//!
//! Ported from larpcity/larp pull request 1681 by MertBak (GPL-3.0-or-later).
//! Changed here: a budget for all open streams together, stream reads that
//! copy outside the lock, and the first result logged at info or warn.
//!
//! Implements the GDK `XSpeechSynthesizer` COM interface backed on Windows by
//! native SAPI 5 (`ISpVoice` + `ISpStream` over an in-memory `IStream`) running
//! on a dedicated MTA COM worker thread so synthesis never conflicts with caller
//! thread COM apartments and never touches real-time render/audio callbacks.
//!
//! Produces standard 16 kHz, 16-bit mono PCM RIFF WAVE streams so the title
//! retains full control over mixing and playback. Falls back cleanly to a valid
//! 44-byte silent WAVE stream when `LARP_SPEECH=0`, on non-Windows hosts, or if
//! no host SAPI voice is available.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::xgameruntime::{
    Guid, HRESULT, Interface, Methods, Object, S_OK, add_ref, missing, put, text,
};

/// Closed captions, high contrast, speech to text and synthesis.
pub const PROVIDER: Guid = Guid::new(
    0x3e24_1977,
    0x6237,
    0x41e9,
    [0x85, 0x59, 0x10, 0x2c, 0x2d, 0x99, 0x83, 0xf1],
);
/// Unchanged since 2020.
pub const IID: Guid = Guid::new(
    0xd722_b373,
    0x8c4d,
    0x4692,
    [0x9e, 0x51, 0xd6, 0xad, 0x9b, 0x37, 0xaa, 0x7d],
);

pub static OBJECT: Object = Object::new("accessibility", &VTABLE);
pub const INTERFACES: &[Interface] = &[(PROVIDER, IID, &OBJECT)];

/// 16 kHz mono 16-bit PCM format constants matching GDK `XSpeechSynthesizer`.
const SAMPLE_RATE: u32 = 16_000;
const CHANNELS: u16 = 1;
const BITS_PER_SAMPLE: u16 = 16;
const BLOCK_ALIGN: u16 = CHANNELS * (BITS_PER_SAMPLE / 8);
const AVG_BYTES_PER_SEC: u32 = SAMPLE_RATE * BLOCK_ALIGN as u32;

/// Upper bound on text length passed to the speech backend, which bounds
/// in-memory SAPI synthesis work per utterance.
const MAX_INPUT_CHARS: usize = 8_192;
/// Maximum PCM byte length retained from SAPI's in-memory `IStream` after
/// synthesis finishes (~131 seconds at 16 kHz mono 16-bit); oversized buffers
/// are truncated cleanly on a sample boundary with a debug log.
const MAX_PCM_BYTES: usize = 4 * 1024 * 1024;
/// Audio held by all open streams together. A title that never closes its
/// streams gets silence past this instead of unbounded memory use.
const MAX_OPEN_BYTES: usize = 64 * 1024 * 1024;

/// A WAVE file of 16 kHz mono 16-bit PCM with no samples: RIFF size 36,
/// a 16-byte format chunk (PCM, 1 channel, 16,000 Hz, 32,000 bytes/s,
/// block 2, 16 bits), an empty data chunk.
const SILENCE: [u8; 44] =
    *b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\0\0\0";

/// GDK `XSpeechSynthesizerVoiceInformation` (x64 C ABI).
#[repr(C)]
struct VoiceInfo {
    description: *const c_char,
    display_name: *const c_char,
    gender: u32, // 0 = Female, 1 = Male
    voice_id: *const c_char,
    language: *const c_char,
}

/// GDK `XSpeechSynthesizerInstalledVoicesCallback`.
type VoiceCallback = unsafe extern "system" fn(*const VoiceInfo, *mut c_void) -> bool;

#[derive(Clone, Debug, PartialEq, Eq)]
struct InstalledVoice {
    description: String,
    display_name: String,
    gender: u32,
    voice_id: String,
    language: String,
}

#[derive(Default)]
struct Synthesizer {
    /// Selected custom voice token ID (`None` = host default voice).
    voice_id: Option<String>,
}

struct Stream {
    wav: Arc<[u8]>,
}

static NEXT_SYNTH_ID: AtomicUsize = AtomicUsize::new(1);
static NEXT_STREAM_ID: AtomicUsize = AtomicUsize::new(1);
static SYNTHESIZERS: LazyLock<Mutex<HashMap<usize, Synthesizer>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static STREAMS: LazyLock<Mutex<HashMap<usize, Stream>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn lock_synths() -> std::sync::MutexGuard<'static, HashMap<usize, Synthesizer>> {
    SYNTHESIZERS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_streams() -> std::sync::MutexGuard<'static, HashMap<usize, Stream>> {
    STREAMS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens a stream over `wav`, or over silence when the open streams already
/// hold `MAX_OPEN_BYTES`.
fn open_stream(mut wav: Vec<u8>) -> usize {
    let id = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
    let mut streams = lock_streams();
    let held: usize = streams.values().map(|s| s.wav.len()).sum();
    if wav.len() > SILENCE.len() && held + wav.len() > MAX_OPEN_BYTES {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                open = streams.len(),
                held,
                "speech: too much open audio; this line is silent"
            );
        }
        wav = SILENCE.to_vec();
    }
    streams.insert(id, Stream { wav: wav.into() });
    id
}

fn parse_speech_enabled(raw: Option<&str>) -> bool {
    let Some(val) = raw.map(str::trim) else {
        return true;
    };
    !(val == "0"
        || val.eq_ignore_ascii_case("off")
        || val.eq_ignore_ascii_case("false")
        || val.eq_ignore_ascii_case("no"))
}

fn speech_enabled() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| parse_speech_enabled(std::env::var("LARP_SPEECH").ok().as_deref()));
    *ENABLED
}

fn voice_override() -> Option<&'static str> {
    static OVERRIDE: LazyLock<Option<String>> = LazyLock::new(|| {
        std::env::var("LARP_SPEECH_VOICE")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
    });
    OVERRIDE.as_deref()
}

/// Wraps raw 16 kHz mono 16-bit PCM bytes in a 44-byte RIFF WAVE container.
/// Truncates to an even byte count (whole 16-bit samples) and `MAX_PCM_BYTES`.
fn build_wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len().min(MAX_PCM_BYTES) & !1;
    if len == 0 {
        return SILENCE.to_vec();
    }
    let data_len = len as u32;
    let riff_len = 36u32.saturating_add(data_len);
    let mut wav = Vec::with_capacity(44 + len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    wav.extend_from_slice(&CHANNELS.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&AVG_BYTES_PER_SEC.to_le_bytes());
    wav.extend_from_slice(&BLOCK_ALIGN.to_le_bytes());
    wav.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm[..len]);
    wav
}

/// Strips XML/SSML tags and decodes common XML entities as a fallback when a
/// host speech engine rejects malformed SSML markup.
fn strip_ssml_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(char::is_whitespace) && !out.is_empty() {
                    out.push(' ');
                }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    // Decode `&amp;` last so double-escaped entities like `&amp;lt;` become
    // `&lt;` rather than `<`.
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn clamp_input(s: &str) -> &str {
    match s.char_indices().nth(MAX_INPUT_CHARS) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn cstring_lossy(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

type This = *const Object;

extern "system" fn enumerate_voices(
    _: This,
    context: *mut c_void,
    callback: *const c_void,
) -> HRESULT {
    if callback.is_null() || !speech_enabled() {
        return S_OK;
    }
    let voices = backend::enumerate_voices();
    // SAFETY: GDK callback pointer matching `XSpeechSynthesizerInstalledVoicesCallback`.
    let cb: VoiceCallback = unsafe { std::mem::transmute(callback) };
    for voice in &voices {
        let description = cstring_lossy(&voice.description);
        let display_name = cstring_lossy(&voice.display_name);
        let voice_id = cstring_lossy(&voice.voice_id);
        let language = cstring_lossy(&voice.language);
        let info = VoiceInfo {
            description: description.as_ptr(),
            display_name: display_name.as_ptr(),
            gender: voice.gender,
            voice_id: voice_id.as_ptr(),
            language: language.as_ptr(),
        };
        // SAFETY: all CStrings stay alive across the synchronous callback call.
        if !unsafe { cb(&info, context) } {
            break;
        }
    }
    S_OK
}

extern "system" fn create(_: This, out: *mut *const u8) -> HRESULT {
    let id = NEXT_SYNTH_ID.fetch_add(1, Ordering::Relaxed);
    lock_synths().insert(id, Synthesizer::default());
    put(out, id as *const u8)
}

extern "system" fn close_synthesizer(_: This, handle: *const u8) -> HRESULT {
    if !handle.is_null() {
        lock_synths().remove(&(handle as usize));
    }
    S_OK
}

extern "system" fn set_default_voice(_: This, handle: *const u8) -> HRESULT {
    if let Some(synth) = lock_synths().get_mut(&(handle as usize)) {
        synth.voice_id = None;
    }
    S_OK
}

extern "system" fn set_custom_voice(_: This, handle: *const u8, voice: *const c_char) -> HRESULT {
    let chosen = text(voice)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if let Some(synth) = lock_synths().get_mut(&(handle as usize)) {
        synth.voice_id = chosen;
    }
    S_OK
}

fn create_stream_impl(
    handle: *const u8,
    words: *const c_char,
    is_ssml: bool,
    out: *mut *const u8,
) -> HRESULT {
    let raw = text(words).unwrap_or_default();
    let trimmed = clamp_input(raw.trim());
    let voice_id = voice_override().map(str::to_owned).or_else(|| {
        lock_synths()
            .get(&(handle as usize))
            .and_then(|s| s.voice_id.clone())
    });
    let wav = if !speech_enabled() || trimmed.is_empty() {
        tracing::debug!(text = trimmed, is_ssml, "speech: silent");
        SILENCE.to_vec()
    } else {
        match backend::synthesize(trimmed, is_ssml, voice_id.as_deref()) {
            Some(pcm) if !pcm.is_empty() => {
                static TOLD: AtomicBool = AtomicBool::new(false);
                if !TOLD.swap(true, Ordering::Relaxed) {
                    tracing::info!(
                        bytes = pcm.len(),
                        is_ssml,
                        "speech: narration is working; first line synthesized"
                    );
                }
                tracing::debug!(
                    bytes = pcm.len(),
                    is_ssml,
                    text = trimmed,
                    "speech: synthesized"
                );
                build_wav(&pcm)
            }
            _ => {
                static TOLD: AtomicBool = AtomicBool::new(false);
                if !TOLD.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        is_ssml,
                        "speech: Windows made no audio for a narration line; it is silent"
                    );
                }
                tracing::debug!(text = trimmed, is_ssml, "speech: fallback to silence");
                SILENCE.to_vec()
            }
        }
    };
    if out.is_null() {
        return super::xasync::E_INVALIDARG;
    }
    put(out, open_stream(wav) as *const u8)
}

extern "system" fn create_stream_text(
    _: This,
    handle: *const u8,
    words: *const c_char,
    out: *mut *const u8,
) -> HRESULT {
    create_stream_impl(handle, words, false, out)
}

extern "system" fn create_stream_ssml(
    _: This,
    handle: *const u8,
    ssml: *const c_char,
    out: *mut *const u8,
) -> HRESULT {
    create_stream_impl(handle, ssml, true, out)
}

extern "system" fn close_stream(_: This, handle: *const u8) -> HRESULT {
    if !handle.is_null() {
        lock_streams().remove(&(handle as usize));
    }
    S_OK
}

extern "system" fn stream_size(_: This, handle: *const u8, out: *mut usize) -> HRESULT {
    let Some(len) = lock_streams().get(&(handle as usize)).map(|s| s.wav.len()) else {
        return super::xasync::E_INVALIDARG;
    };
    put(out, len)
}

extern "system" fn stream_data(
    _: This,
    handle: *const u8,
    size: usize,
    buffer: *mut u8,
    used: *mut usize,
) -> HRESULT {
    // The copy below runs without the lock.
    let Some(data) = lock_streams()
        .get(&(handle as usize))
        .map(|s| Arc::clone(&s.wav))
    else {
        return super::xasync::E_INVALIDARG;
    };
    if buffer.is_null() || size < data.len() {
        return super::xasync::E_NOT_SUFFICIENT_BUFFER;
    }
    // SAFETY: the buffer holds at least `data.len()` bytes, checked above.
    unsafe { buffer.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
    if !used.is_null() {
        // SAFETY: checked non-null.
        unsafe { used.write(data.len()) };
    }
    S_OK
}

static VTABLE: Methods<22> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),       // 0x18 closed captions
    missing::<4> as *const (),       // 0x20
    missing::<5> as *const (),       // 0x28 high contrast
    missing::<6> as *const (),       // 0x30 speech to text
    missing::<7> as *const (),       // 0x38
    enumerate_voices as *const (),   // 0x40
    create as *const (),             // 0x48
    close_synthesizer as *const (),  // 0x50
    set_default_voice as *const (),  // 0x58
    set_custom_voice as *const (),   // 0x60
    create_stream_text as *const (), // 0x68 from text
    close_stream as *const (),       // 0x70 a stream
    stream_size as *const (),        // 0x78
    stream_data as *const (),        // 0x80
    missing::<17> as *const (),      // 0x88 speech to text
    missing::<18> as *const (),      // 0x90
    missing::<19> as *const (),      // 0x98
    missing::<20> as *const (),      // 0xa0
    create_stream_ssml as *const (), // 0xa8 from SSML
]);

#[cfg(windows)]
mod backend {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::Media::Audio::WAVEFORMATEX;
    use windows::Win32::Media::Speech::{
        ISpObjectToken, ISpObjectTokenCategory, ISpStream, ISpVoice, SPCAT_VOICES, SPF_IS_NOT_XML,
        SPF_IS_XML, SPF_PARSE_SSML, SpObjectTokenCategory, SpStream, SpVoice,
    };
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, IStream,
        STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
    };
    use windows::core::{GUID, IUnknown, PCWSTR, PWSTR, w};

    use super::{
        AVG_BYTES_PER_SEC, BITS_PER_SAMPLE, BLOCK_ALIGN, CHANNELS, InstalledVoice, MAX_PCM_BYTES,
        SAMPLE_RATE, strip_ssml_tags,
    };

    /// `SPDFID_WaveFormatEx` (`{C31ADBAE-527F-4FF5-A230-F62BB61FF70C}`).
    const SPDFID_WAVE_FORMAT_EX: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    /// Maximum steady-state wait on the COM worker thread before returning a
    /// silent fallback so a stalled SAPI or third-party voice engine can never
    /// wedge the title.
    const WORKER_TIMEOUT: Duration = Duration::from_secs(3);
    /// Cold-start wait budget for the first worker call (`CoCreateInstance`
    /// plus first voice engine initialization/speak on slower systems).
    const COLD_START_TIMEOUT: Duration = Duration::from_secs(6);
    const WORKER_QUEUE_CAPACITY: usize = 32;

    pub(super) enum Request {
        Enumerate {
            reply: mpsc::Sender<Vec<InstalledVoice>>,
            deadline: Instant,
        },
        Synthesize {
            text: String,
            is_ssml: bool,
            voice_id: Option<String>,
            reply: mpsc::Sender<Option<Vec<u8>>>,
            deadline: Instant,
        },
    }

    static WORKER: OnceLock<Option<SyncSender<Request>>> = OnceLock::new();
    static ENUM_WARMED: AtomicBool = AtomicBool::new(false);
    static SPEAK_WARMED: AtomicBool = AtomicBool::new(false);

    fn timeout_for(warmed: &AtomicBool) -> Duration {
        if warmed.swap(true, Ordering::AcqRel) {
            WORKER_TIMEOUT
        } else {
            COLD_START_TIMEOUT
        }
    }

    pub(super) fn normalize_voice_request(requested: Option<&str>) -> Option<String> {
        requested
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    fn worker() -> Option<&'static SyncSender<Request>> {
        WORKER
            .get_or_init(|| {
                let (tx, rx) = mpsc::sync_channel::<Request>(WORKER_QUEUE_CAPACITY);
                match std::thread::Builder::new()
                    .name("larp-speech".into())
                    .spawn(move || worker_loop(rx))
                {
                    Ok(_) => Some(tx),
                    Err(e) => {
                        tracing::warn!(error = %e, "speech: worker thread failed to start");
                        None
                    }
                }
            })
            .as_ref()
    }

    pub(super) fn enumerate_voices_via(
        tx: &SyncSender<Request>,
        timeout: Duration,
    ) -> Vec<InstalledVoice> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let deadline = Instant::now() + timeout;
        match tx.try_send(Request::Enumerate {
            reply: reply_tx,
            deadline,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!("speech: worker queue saturated; skipping voice enumeration");
                return Vec::new();
            }
            Err(TrySendError::Disconnected(_)) => return Vec::new(),
        }
        match reply_rx.recv_timeout(timeout) {
            Ok(voices) => voices,
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    timeout_ms = timeout.as_millis() as u64,
                    "speech: voice enumeration timed out"
                );
                Vec::new()
            }
            Err(RecvTimeoutError::Disconnected) => Vec::new(),
        }
    }

    pub(super) fn synthesize_via(
        tx: &SyncSender<Request>,
        text: &str,
        is_ssml: bool,
        voice_id: Option<&str>,
        timeout: Duration,
    ) -> Option<Vec<u8>> {
        let (reply_tx, reply_rx) = mpsc::channel();
        let deadline = Instant::now() + timeout;
        match tx.try_send(Request::Synthesize {
            text: text.to_owned(),
            is_ssml,
            voice_id: voice_id.map(str::to_owned),
            reply: reply_tx,
            deadline,
        }) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                tracing::warn!("speech: worker queue saturated; falling back to silence");
                return None;
            }
            Err(TrySendError::Disconnected(_)) => return None,
        }
        match reply_rx.recv_timeout(timeout) {
            Ok(pcm) => pcm,
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    timeout_ms = timeout.as_millis() as u64,
                    "speech: synthesis timed out; falling back to silence"
                );
                None
            }
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    pub(super) fn enumerate_voices() -> Vec<InstalledVoice> {
        let Some(tx) = worker() else {
            return Vec::new();
        };
        enumerate_voices_via(tx, timeout_for(&ENUM_WARMED))
    }

    pub(super) fn synthesize(text: &str, is_ssml: bool, voice_id: Option<&str>) -> Option<Vec<u8>> {
        let tx = worker()?;
        synthesize_via(tx, text, is_ssml, voice_id, timeout_for(&SPEAK_WARMED))
    }

    pub(super) fn worker_loop(rx: mpsc::Receiver<Request>) {
        // SAFETY: initializes COM MTA once for this dedicated worker thread.
        if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
            tracing::warn!(error = %e, "speech: COM init failed; narration stays silent");
            for req in rx {
                match req {
                    Request::Enumerate { reply, .. } => {
                        let _ = reply.send(Vec::new());
                    }
                    Request::Synthesize { reply, .. } => {
                        let _ = reply.send(None);
                    }
                }
            }
            return;
        }
        // SAFETY: COM is initialized on this thread.
        let voice: Option<ISpVoice> = match unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }
        {
            Ok(v) => Some(v),
            Err(e) => {
                tracing::warn!(error = %e, "speech: SAPI SpVoice unavailable; narration stays silent");
                None
            }
        };
        // A freshly created `ISpVoice` starts on the default voice (`None`).
        // Cache the last applied selection so repeated utterances with the same
        // voice avoid re-enumerating SAPI tokens on every call.
        let mut applied_voice: Option<String> = None;
        for req in rx {
            match req {
                Request::Enumerate { reply, deadline } => {
                    if Instant::now() >= deadline {
                        let _ = reply.send(Vec::new());
                        continue;
                    }
                    // SAFETY: COM is initialized on this thread.
                    let voices = unsafe { list_sapi_voices() };
                    let _ = reply.send(voices);
                }
                Request::Synthesize {
                    text,
                    is_ssml,
                    voice_id,
                    reply,
                    deadline,
                } => {
                    if Instant::now() >= deadline {
                        tracing::debug!("speech: skipping expired queued utterance");
                        let _ = reply.send(None);
                        continue;
                    }
                    let pcm = voice.as_ref().and_then(|v| {
                        let requested = normalize_voice_request(voice_id.as_deref());
                        if applied_voice != requested {
                            // SAFETY: COM is initialized on this thread.
                            unsafe { select_voice(v, requested.as_deref()) };
                            applied_voice = requested;
                        }
                        // SAFETY: COM is initialized on this thread.
                        unsafe { synthesize_sapi(v, &text, is_ssml) }
                    });
                    let _ = reply.send(pcm);
                }
            }
        }
    }

    /// Converts a SAPI `Attributes\Language` hex LCID list (e.g. `"409"` or
    /// `"409;9"`) to a BCP-47 tag (e.g. `"en-US"`).
    pub(super) fn lcid_hex_to_bcp47(raw: &str) -> String {
        for part in raw.split(';') {
            let trimmed = part
                .trim()
                .trim_start_matches("0x")
                .trim_start_matches("0X");
            let Ok(lcid) = u32::from_str_radix(trimmed, 16) else {
                continue;
            };
            if lcid == 0 {
                continue;
            }
            let mut buf = [0u16; 85];
            // SAFETY: writes at most `buf.len()` UTF-16 code units into `buf`.
            let len = unsafe {
                windows_sys::Win32::Globalization::LCIDToLocaleName(
                    lcid,
                    buf.as_mut_ptr(),
                    buf.len() as i32,
                    0,
                )
            };
            if len > 1 {
                let tag = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
                if !tag.is_empty() {
                    return tag;
                }
            }
        }
        "en-US".to_owned()
    }

    unsafe fn take_co_pwstr(pwstr: PWSTR) -> String {
        if pwstr.is_null() {
            return String::new();
        }
        // SAFETY: COM-allocated null-terminated UTF-16 string from SAPI.
        let s = unsafe { pwstr.to_string() }.unwrap_or_default();
        unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
        s
    }

    unsafe fn enumerate_tokens() -> Vec<(ISpObjectToken, InstalledVoice)> {
        let mut out = Vec::new();
        // SAFETY: COM initialized on this thread.
        let Ok(cat): windows::core::Result<ISpObjectTokenCategory> =
            (unsafe { CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_ALL) })
        else {
            return out;
        };
        if unsafe { cat.SetId(SPCAT_VOICES, false) }.is_err() {
            return out;
        }
        let Ok(enumerator) = (unsafe { cat.EnumTokens(PCWSTR::null(), PCWSTR::null()) }) else {
            return out;
        };
        let mut count = 0u32;
        if unsafe { enumerator.GetCount(&mut count) }.is_err() {
            return out;
        }
        for i in 0..count {
            let Ok(token) = (unsafe { enumerator.Item(i) }) else {
                continue;
            };
            let voice_id = unsafe { token.GetId().map(|p| take_co_pwstr(p)) }.unwrap_or_default();
            if voice_id.is_empty() {
                continue;
            }
            let mut display_name = unsafe {
                token
                    .GetStringValue(PCWSTR::null())
                    .map(|p| take_co_pwstr(p))
            }
            .unwrap_or_default();
            let mut gender = 0u32; // Female default per GDK enum
            let mut language = "en-US".to_owned();
            if let Ok(attrs) = unsafe { token.OpenKey(w!("Attributes")) } {
                if display_name.is_empty()
                    && let Ok(p) = unsafe { attrs.GetStringValue(w!("Name")) }
                {
                    display_name = unsafe { take_co_pwstr(p) };
                }
                if let Ok(p) = unsafe { attrs.GetStringValue(w!("Gender")) } {
                    let g = unsafe { take_co_pwstr(p) };
                    if g.eq_ignore_ascii_case("male") {
                        gender = 1;
                    }
                }
                if let Ok(p) = unsafe { attrs.GetStringValue(w!("Language")) } {
                    let lcid = unsafe { take_co_pwstr(p) };
                    language = lcid_hex_to_bcp47(&lcid);
                }
            }
            if display_name.is_empty() {
                display_name = voice_id.clone();
            }
            let description = format!("{display_name} ({language})");
            out.push((
                token,
                InstalledVoice {
                    description,
                    display_name,
                    gender,
                    voice_id,
                    language,
                },
            ));
        }
        out
    }

    unsafe fn list_sapi_voices() -> Vec<InstalledVoice> {
        unsafe { enumerate_tokens() }
            .into_iter()
            .map(|(_, info)| info)
            .collect()
    }

    unsafe fn select_voice(voice: &ISpVoice, requested: Option<&str>) {
        let Some(query) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
            let _ = unsafe { voice.SetVoice(None::<&ISpObjectToken>) };
            return;
        };
        let tokens = unsafe { enumerate_tokens() };
        let needle = query.to_ascii_lowercase();
        let matched = tokens
            .iter()
            .find(|(_, info)| info.voice_id.eq_ignore_ascii_case(query))
            .or_else(|| {
                tokens.iter().find(|(_, info)| {
                    info.display_name.to_ascii_lowercase().contains(&needle)
                        || info.voice_id.to_ascii_lowercase().contains(&needle)
                })
            });
        if let Some((token, _)) = matched {
            let _ = unsafe { voice.SetVoice(token) };
        } else {
            let _ = unsafe { voice.SetVoice(None::<&ISpObjectToken>) };
        }
    }

    unsafe fn speak_to_pcm(voice: &ISpVoice, text: &str, flags: u32) -> Option<Vec<u8>> {
        let mem_stream: IStream =
            unsafe { CreateStreamOnHGlobal(HGLOBAL(std::ptr::null_mut()), true) }.ok()?;
        let sp_stream: ISpStream = unsafe { CoCreateInstance(&SpStream, None, CLSCTX_ALL) }.ok()?;
        let wf = WAVEFORMATEX {
            wFormatTag: 1, // WAVE_FORMAT_PCM
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: AVG_BYTES_PER_SEC,
            nBlockAlign: BLOCK_ALIGN,
            wBitsPerSample: BITS_PER_SAMPLE,
            cbSize: 0,
        };
        unsafe { sp_stream.SetBaseStream(&mem_stream, &SPDFID_WAVE_FORMAT_EX, &wf) }.ok()?;
        unsafe { voice.SetOutput(&sp_stream, false) }.ok()?;
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let speak_res = unsafe { voice.Speak(PCWSTR(wide.as_ptr()), flags, None) };
        // Detach the stream before reading so SAPI flushes pending audio bytes.
        let _ = unsafe { voice.SetOutput(None::<&IUnknown>, false) };
        drop(sp_stream);
        speak_res.ok()?;

        let mut stat = STATSTG::default();
        unsafe { mem_stream.Stat(&mut stat, STATFLAG_NONAME) }.ok()?;
        let raw_bytes = stat.cbSize as usize;
        if raw_bytes > MAX_PCM_BYTES {
            tracing::debug!(
                raw_bytes,
                capped_bytes = MAX_PCM_BYTES,
                "speech: truncating synthesized PCM stream to retention cap"
            );
        }
        let total = raw_bytes.min(MAX_PCM_BYTES);
        if total == 0 {
            return Some(Vec::new());
        }
        unsafe { mem_stream.Seek(0, STREAM_SEEK_SET, None) }.ok()?;
        let mut pcm = vec![0u8; total];
        let mut offset = 0usize;
        while offset < total {
            let mut got = 0u32;
            let chunk = (total - offset).min(u32::MAX as usize) as u32;
            let hr = unsafe {
                mem_stream.Read(
                    pcm.as_mut_ptr().add(offset).cast::<std::ffi::c_void>(),
                    chunk,
                    Some(&mut got),
                )
            };
            if hr.is_err() || got == 0 {
                break;
            }
            offset += got as usize;
        }
        pcm.truncate(offset);
        Some(pcm)
    }

    unsafe fn synthesize_sapi(voice: &ISpVoice, text: &str, is_ssml: bool) -> Option<Vec<u8>> {
        let flags = if is_ssml {
            (SPF_IS_XML.0 | SPF_PARSE_SSML.0) as u32
        } else {
            SPF_IS_NOT_XML.0 as u32
        };
        if let Some(pcm) = unsafe { speak_to_pcm(voice, text, flags) }
            && !pcm.is_empty()
        {
            return Some(pcm);
        }
        if is_ssml {
            let plain = strip_ssml_tags(text);
            if !plain.is_empty() {
                return unsafe { speak_to_pcm(voice, &plain, SPF_IS_NOT_XML.0 as u32) };
            }
        }
        None
    }
}

#[cfg(not(windows))]
mod backend {
    use super::InstalledVoice;

    pub(super) fn enumerate_voices() -> Vec<InstalledVoice> {
        Vec::new()
    }

    pub(super) fn synthesize(
        _text: &str,
        _is_ssml: bool,
        _voice_id: Option<&str>,
    ) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_info_struct_matches_gdk_x64_layout() {
        assert_eq!(std::mem::size_of::<VoiceInfo>(), 40);
        assert_eq!(std::mem::offset_of!(VoiceInfo, description), 0);
        assert_eq!(std::mem::offset_of!(VoiceInfo, display_name), 8);
        assert_eq!(std::mem::offset_of!(VoiceInfo, gender), 16);
        assert_eq!(std::mem::offset_of!(VoiceInfo, voice_id), 24);
        assert_eq!(std::mem::offset_of!(VoiceInfo, language), 32);
    }

    #[test]
    fn wav_builder_writes_valid_16khz_mono_pcm_header_and_empty_matches_silence() {
        assert_eq!(build_wav(&[]), SILENCE);
        assert_eq!(build_wav(&[0x7f]), SILENCE); // odd single byte truncates to 0 samples

        let pcm = [0x01u8, 0x02, 0x03, 0x04, 0x05, 0x06];
        let wav = build_wav(&pcm);
        assert_eq!(wav.len(), 44 + 6);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + 6);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes(wav[20..22].try_into().unwrap()), 1); // PCM
        assert_eq!(u16::from_le_bytes(wav[22..24].try_into().unwrap()), 1); // mono
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(wav[34..36].try_into().unwrap()), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 6);
        assert_eq!(&wav[44..], &pcm);
    }

    #[test]
    fn speech_env_parser_trims_and_ssml_fallback_strips_tags() {
        assert!(parse_speech_enabled(None));
        assert!(parse_speech_enabled(Some("1 ")));
        assert!(!parse_speech_enabled(Some("0")));
        assert!(!parse_speech_enabled(Some("0 ")));
        assert!(!parse_speech_enabled(Some(" off ")));
        assert!(!parse_speech_enabled(Some("FALSE")));

        assert_eq!(
            strip_ssml_tags(
                r#"<speak version="1.0">Play &amp; <emphasis>Settings</emphasis></speak>"#
            ),
            "Play & Settings"
        );
        // `&amp;` must be decoded last so double-escaped entities are not decoded twice.
        assert_eq!(
            strip_ssml_tags(r#"<speak>&amp;lt;tag&amp;gt; &amp;amp;</speak>"#),
            "&lt;tag&gt; &amp;"
        );
    }

    #[test]
    fn handle_lifecycle_supports_multiple_independent_streams_and_cleanup() {
        let mut s1 = std::ptr::null();
        let mut s2 = std::ptr::null();
        assert_eq!(create(&OBJECT, &mut s1), S_OK);
        assert_eq!(create(&OBJECT, &mut s2), S_OK);
        assert!(!s1.is_null() && !s2.is_null() && s1 != s2);

        let custom = CString::new("custom-voice-id").unwrap();
        assert_eq!(set_custom_voice(&OBJECT, s1, custom.as_ptr()), S_OK);
        assert_eq!(set_default_voice(&OBJECT, s2), S_OK);

        // Create two independent streams directly in the table with distinct payloads.
        let id_a = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
        let id_b = NEXT_STREAM_ID.fetch_add(1, Ordering::Relaxed);
        let wav_a = build_wav(&[1, 2, 3, 4]);
        let wav_b = build_wav(&[9, 8, 7, 6, 5, 4, 3, 2]);
        lock_streams().insert(
            id_a,
            Stream {
                wav: wav_a.clone().into(),
            },
        );
        lock_streams().insert(
            id_b,
            Stream {
                wav: wav_b.clone().into(),
            },
        );

        let (ha, hb) = (id_a as *const u8, id_b as *const u8);
        let (mut sz_a, mut sz_b) = (0, 0);
        assert_eq!(stream_size(&OBJECT, ha, &mut sz_a), S_OK);
        assert_eq!(stream_size(&OBJECT, hb, &mut sz_b), S_OK);
        assert_eq!((sz_a, sz_b), (wav_a.len(), wav_b.len()));

        // Too-small buffer returns E_NOT_SUFFICIENT_BUFFER.
        let mut tiny = [0u8; 8];
        let mut used = 0usize;
        assert_eq!(
            stream_data(&OBJECT, ha, tiny.len(), tiny.as_mut_ptr(), &mut used),
            super::super::xasync::E_NOT_SUFFICIENT_BUFFER
        );

        // Full read succeeds repeatedly without mutating the stream.
        let mut buf_a = vec![0u8; sz_a];
        let mut buf_b = vec![0u8; sz_b];
        assert_eq!(
            stream_data(&OBJECT, ha, buf_a.len(), buf_a.as_mut_ptr(), &mut used),
            S_OK
        );
        assert_eq!(used, wav_a.len());
        assert_eq!(buf_a, wav_a);
        assert_eq!(
            stream_data(&OBJECT, hb, buf_b.len(), buf_b.as_mut_ptr(), &mut used),
            S_OK
        );
        assert_eq!(used, wav_b.len());
        assert_eq!(buf_b, wav_b);

        // Closing invalidates `ha` for subsequent reads while leaving `hb` intact;
        // closing an already-closed handle again is a safe no-op.
        assert_eq!(close_stream(&OBJECT, ha), S_OK);
        assert_eq!(
            stream_size(&OBJECT, ha, &mut sz_a),
            super::super::xasync::E_INVALIDARG
        );
        assert_eq!(
            stream_data(&OBJECT, ha, buf_a.len(), buf_a.as_mut_ptr(), &mut used),
            super::super::xasync::E_INVALIDARG
        );
        assert_eq!(stream_size(&OBJECT, hb, &mut sz_b), S_OK);
        assert_eq!(sz_b, wav_b.len());
        assert_eq!(close_stream(&OBJECT, ha), S_OK);
        assert_eq!(close_stream(&OBJECT, hb), S_OK);
        assert_eq!(close_synthesizer(&OBJECT, s1), S_OK);
        assert_eq!(close_synthesizer(&OBJECT, s2), S_OK);
    }

    #[cfg(windows)]
    #[test]
    fn worker_calls_fail_fast_when_queue_full_or_worker_stalls() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        // 1. Saturated bounded queue must fail fast via `try_send` without blocking.
        let (full_tx, _full_rx) = mpsc::sync_channel::<backend::Request>(1);
        let (dummy_tx, _dummy_rx) = mpsc::channel();
        full_tx
            .try_send(backend::Request::Enumerate {
                reply: dummy_tx,
                deadline: Instant::now() + Duration::from_secs(5),
            })
            .unwrap();

        let start = Instant::now();
        assert!(backend::enumerate_voices_via(&full_tx, Duration::from_secs(5)).is_empty());
        assert!(
            backend::synthesize_via(&full_tx, "Hello", false, None, Duration::from_secs(5))
                .is_none()
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "saturated queue blocked caller for {:?}",
            start.elapsed()
        );

        // 2. Stalled worker (request accepted, no reply) must expire at `recv_timeout`.
        let (stalled_tx, _stalled_rx) = mpsc::sync_channel::<backend::Request>(4);
        let timeout = Duration::from_millis(25);
        let t0 = Instant::now();
        assert!(backend::enumerate_voices_via(&stalled_tx, timeout).is_empty());
        assert!(backend::synthesize_via(&stalled_tx, "Hello", false, None, timeout).is_none());
        assert!(
            t0.elapsed() < Duration::from_secs(1),
            "stalled worker exceeded bounded timeout: {:?}",
            t0.elapsed()
        );

        // 3. Expired queued requests must be dropped by `worker_loop` without synthesizing.
        let (exp_tx, exp_rx) = mpsc::sync_channel::<backend::Request>(4);
        let handle = std::thread::spawn(move || backend::worker_loop(exp_rx));
        let (reply_tx, reply_rx) = mpsc::channel();
        let past = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        exp_tx
            .try_send(backend::Request::Synthesize {
                text: "Stale utterance".to_owned(),
                is_ssml: false,
                voice_id: None,
                reply: reply_tx,
                deadline: past,
            })
            .unwrap();
        assert_eq!(
            reply_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            None,
            "expired synthesis request must be skipped"
        );
        let (enum_tx, enum_rx) = mpsc::channel();
        exp_tx
            .try_send(backend::Request::Enumerate {
                reply: enum_tx,
                deadline: past,
            })
            .unwrap();
        assert!(
            enum_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .is_empty(),
            "expired enumerate request must be skipped"
        );
        drop(exp_tx);
        handle.join().unwrap();

        // 4. Voice-request normalization aligns empty/whitespace strings with default `None`.
        assert_eq!(backend::normalize_voice_request(None), None);
        assert_eq!(backend::normalize_voice_request(Some("")), None);
        assert_eq!(backend::normalize_voice_request(Some("   ")), None);
        assert_eq!(
            backend::normalize_voice_request(Some("  Zira  ")),
            Some("Zira".to_owned())
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_lcid_and_sapi_synthesis_produce_valid_wave_audio() {
        assert_eq!(backend::lcid_hex_to_bcp47("409"), "en-US");
        assert_eq!(backend::lcid_hex_to_bcp47("409;9"), "en-US");
        assert_eq!(backend::lcid_hex_to_bcp47("407"), "de-DE");
        assert_eq!(backend::lcid_hex_to_bcp47("invalid"), "en-US");

        // Exercise real Windows SAPI5 voice enumeration and synthesis.
        let voices = backend::enumerate_voices();
        if voices.is_empty() {
            // Headless environments without SAPI voices must still degrade cleanly to silence.
            let mut synth = std::ptr::null();
            let mut stream = std::ptr::null();
            let msg = CString::new("Hello").unwrap();
            assert_eq!(create(&OBJECT, &mut synth), S_OK);
            assert_eq!(
                create_stream_text(&OBJECT, synth, msg.as_ptr(), &mut stream),
                S_OK
            );
            let mut sz = 0;
            assert_eq!(stream_size(&OBJECT, stream, &mut sz), S_OK);
            assert_eq!(sz, SILENCE.len());
            assert_eq!(close_stream(&OBJECT, stream), S_OK);
            assert_eq!(close_synthesizer(&OBJECT, synth), S_OK);
            return;
        }

        // Verify callback enumeration stops cleanly when the callback returns false.
        unsafe extern "system" fn stop_after_one(info: *const VoiceInfo, ctx: *mut c_void) -> bool {
            assert!(!info.is_null());
            let info = unsafe { &*info };
            assert!(!info.voice_id.is_null());
            assert!(!info.display_name.is_null());
            assert!(!info.language.is_null());
            let count = unsafe { &mut *(ctx as *mut usize) };
            *count += 1;
            false
        }
        let mut seen = 0usize;
        assert_eq!(
            enumerate_voices(
                &OBJECT,
                (&raw mut seen).cast::<c_void>(),
                stop_after_one as *const c_void
            ),
            S_OK
        );
        assert_eq!(seen, 1);

        // Plain-text and SSML synthesis must produce non-empty 16 kHz mono WAV audio.
        let mut synth = std::ptr::null();
        assert_eq!(create(&OBJECT, &mut synth), S_OK);
        for (input, ssml) in [
            ("Play", false),
            (
                r#"<speak version="1.0" xml:lang="en-US">Settings</speak>"#,
                true,
            ),
        ] {
            let mut stream = std::ptr::null();
            let cstr = CString::new(input).unwrap();
            let hr = if ssml {
                create_stream_ssml(&OBJECT, synth, cstr.as_ptr(), &mut stream)
            } else {
                create_stream_text(&OBJECT, synth, cstr.as_ptr(), &mut stream)
            };
            assert_eq!(hr, S_OK);
            let mut sz = 0usize;
            assert_eq!(stream_size(&OBJECT, stream, &mut sz), S_OK);
            assert!(
                sz > SILENCE.len(),
                "expected synthesized PCM for {input:?}, got {sz} bytes"
            );
            let mut wav = vec![0u8; sz];
            let mut used = 0usize;
            assert_eq!(
                stream_data(&OBJECT, stream, wav.len(), wav.as_mut_ptr(), &mut used),
                S_OK
            );
            assert_eq!(used, sz);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert!(
                wav[44..].iter().any(|&b| b != 0),
                "expected non-silent PCM samples"
            );
            assert_eq!(close_stream(&OBJECT, stream), S_OK);
        }
        assert_eq!(close_synthesizer(&OBJECT, synth), S_OK);
    }
}
