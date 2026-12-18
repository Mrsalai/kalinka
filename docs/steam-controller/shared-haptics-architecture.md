# Steam Controller: common GameInput integration and output ownership — RC

**Branch:** `main`  
**Scope:** the implemented Steam Controller SDL source and the shared GameInput wrapper.

This document describes how the Steam Controller mapper fits into VODKA's existing controller infrastructure. Native PlayStation output remains a separate implementation.

**Manual status:** the user reports that the implemented Steam Controller input and output functions work on Windows x64 through both direct USB and Proteus Puck, and that live switching with a Bluetooth Flydigi Direwolf 2 works through both transports. These are hardware results, not automated regression evidence. Remaining cross-controller checks are edge-case coverage, not a claim that the current setup is broken.

## 1. Common GameInput source model

VODKA exposes its existing virtual GameInput pad backed by a source abstraction. The active source supplies pad snapshots and a rumble callback. The Steam Controller mapper is part of the SDL source; it does not create another gamepad backend.

The common flow is:

1. Host devices publish pad states through the active source.
2. VODKA merges/selects the active host or HID input according to the existing PlayStation input mode.
3. The title reads the existing virtual GameInput device.
4. GameInput motor requests enter the common output mailbox.
5. The common output worker routes the newest request to the selected host-source rumbler or native PlayStation HID output.

The output worker and SDL polling thread are distinct owners. The common wrapper selects the target; the SDL source performs its SDL and HIDAPI operations on its owner thread.

## 2. Device capability advertisement

The virtual GameInput device advertises a motor capability mask when it is created:

| Mask | Meaning in VODKA |
|---|---|
| `0x3` | Standard low/high rumble channels |
| `0xF` | Standard channels plus the extended capabilities required by the native PlayStation haptics integration |

In RC, `Device::new` advertises `0xF` when native PlayStation extended-effect hooks are enabled. Otherwise it advertises `0x3`. Steam Controller settings do not widen the mask.

The capability is a creation-time snapshot for the virtual GameInput device. It is not rewritten when a UI setting changes after the hub is constructed.

## 3. Shared feedback-strength gate

`gameinput/feedback.rs` stores a generation-based feedback-strength state. A mute transition invalidates previously packed requests so a stale nonzero rumble cannot be replayed after mute/unmute between worker ticks.

When the game setting reaches zero, the common gate:
- causes generic GameInput motor requests to resolve to zero;
- clears pending native PlayStation effects;
- clears pending PadHaptics audio.

The Steam general low/high rumble goes through the same common motor request and is suppressed by the common feedback generation gate. Discrete trackpad events are generated separately by the mapper.

## 4. Motor target selection and handoff

The common wrapper tracks which physical source currently owns output. In Auto mode, it selects one host pad when that is the active source; otherwise it can select the active native HID pad. It does not intentionally send the same rumble request to both the virtual host counterpart and a native HID counterpart.

The output worker compares the previous target set with the new one. It sends a zero motor request to every target that has departed before applying a new request to current targets. This prevents a device that was previously rumbling from continuing to hold its output after ownership changes.

This target-selection and handoff logic is shared controller infrastructure. It is not Steam-specific and does not define the protocol used by SDL or native PlayStation hardware.

## 5. Steam SDL input and output path

The Steam side has three layers:

| Layer | Role |
|---|---|
| Common GameInput/source wrapper | Receives input snapshots and generic low/high rumble requests |
| `gameinput/steam.rs` | Pure mapping from touch/sensor/button samples to pad state, camera deltas and semantic finite trackpad events |
| `gameinput/sdl.rs` | Owns SDL and optional HIDAPI handles, samples devices, applies SDL rumble and writes short Triton trackpad reports |

The general Steam rumble output path is:

`GameInput low/high` → `Feedback::motors` / common rumble mailbox → source rumble callback → `Thread::rumble` → Steam gate/scale → `SDL_RumbleGamepad`.

The discrete trackpad effect path is independent:

`SDL sample` → `steam::Processor::update` → `Haptics { left, right }` → `encode_trackpad_effect_report` → `SDL_hid_write`.

The default trackpad report `0x82` uses zero-based selectors left=0/right=1. The optional trackpad `0x83` encoder also uses left=0/right=1. Each report family has its own layout and side table.

## 6. Native PlayStation separation

Native PlayStation pads may own an HID input reader and their own haptic effects. The common wrapper selects the target and invokes the PlayStation adapter for those devices. The SDL source explicitly avoids taking ownership of Sony HIDAPI input where the dedicated reader is active.

PlayStation haptic reports, light-bar operations, PadHaptics and device lifecycle are not routed through Steam's Triton report encoder. Steam SDL/HIDAPI handles are not reused for native PlayStation output, and no shared controller-specific report translator is introduced.

## 7. Thread ownership and invariants

- GameInput callbacks publish state; they do not call SDL or HIDAPI.
- The common rumble worker owns source-target routing and invokes the selected source's rumbler.
- The SDL polling thread owns SDL initialization, enumeration, sampling, SDL rumble and the Steam HIDAPI output handle.
- The native PlayStation path owns its own HID reader/output and PadHaptics integration.
- Native handles are not moved between workers.
- Disconnect/target changes stop departed motor targets; SDL disconnect closes the optional output handle.
- Missing/failed Steam haptic output must not disable ordinary pad input.
- A successful host-side report write does not prove a physical actuator responded.

## 8. Source map

- `crates/larp-hle/src/modules/gameinput.rs` — `Device::new`, `Hub`, source abstraction, `motor_updates`, common rumble worker.
- `crates/larp-hle/src/modules/gameinput/feedback.rs` — feedback generation gate and generic `Motors`.
- `crates/larp-hle/src/modules/gameinput/steam.rs` — pure input mapper and discrete semantic trackpad events.
- `crates/larp-hle/src/modules/gameinput/sdl.rs` — SDL source, low/high rumble and Triton short-report output.
- `crates/larp-hle/src/modules/gameinput/playstation.rs` and `haptics.rs` — separate native PlayStation outputs.

See [implementation.md](implementation.md) for a call-by-call walkthrough and [protocol.md](protocol.md) for device/API/report details.
