# Steam Controller (Triton): source walkthrough — RC

**Branch:** `main`  
**Primary sources:**
- `crates/larp-hle/src/modules/gameinput.rs`
- `crates/larp-hle/src/modules/gameinput/feedback.rs`
- `crates/larp-hle/src/modules/gameinput/sdl.rs`
- `crates/larp-hle/src/modules/gameinput/steam.rs`

This page follows the runtime from the common GameInput facade through SDL sampling, the Steam mapper and the two output paths included in this branch.

**Manual status:** user-reported Windows x64 functional passes cover direct USB and Proteus Puck separately, including ordinary controls, both touchpads, gyro, rear paddles, general rumble and discrete trackpad haptics. Testing is performed on a build assembled from a release artifact. The exact artifact identity and SDL3.dll hash have not been recorded. This manual result does not replace source CI or edge-case coverage in [todo.md](todo.md).

## 1. Component boundaries

| Component | Responsibility | Owns hardware I/O? |
|---|---|---|
| `gameinput.rs` | Virtual GameInput device, source abstraction, host/HID selection, pad-state history and common rumble mailbox | Routes requests; the output worker calls the active source |
| `gameinput/feedback.rs` | Game feedback-strength generation gate and packing of common low/high motor values | No SDL/HID writes |
| `gameinput/sdl.rs` | SDL DLL binding, pad discovery, input/sensor sampling, Steam-device lifecycle, SDL rumble and optional Triton HIDAPI output | Yes, on its SDL owner thread |
| `gameinput/steam.rs` | Pure Steam mapper: config parsing, touchpad/gyro/paddle/shake translation and semantic trackpad haptic events | No |
| `gameinput/playstation.rs` and `haptics.rs` | Native PlayStation output and PadHaptics integration | Separate PlayStation-owned paths |

The Steam mapper deliberately reuses the already existing virtual pad state and mouse-look accumulator. It is not a second GameInput backend and does not create its own worker thread.

## 2. Initialization and device discovery

The SDL source is created by the existing game-input source selection. The SDL thread loads `SDL3.dll`, binds the functions it needs and rejects the runtime unless `SDL_GetVersion` reports exactly 3.4.20.

The polling loop is approximately:

1. Sleep for the 1 ms SDL tick interval.
2. Pump the permitted SDL events.
3. Call `SDL_UpdateGamepads`.
4. Discover connected gamepads and close removed ones.
5. Read axes, buttons, touchpads and any enabled sensor samples.
6. Run the Steam processor for each supported Triton pad.
7. Publish the resulting pad snapshots and camera deltas.
8. Send any semantic haptic event and service held SDL rumble.

The device classification uses `SDL_GetGamepadVendorForID` and `SDL_GetGamepadProductForID`, then `steam::is_device`. Matching is VID/PID-based: vendor `0x28DE`, product `0x1302`, `0x1304` or `0x1305`. A friendly device name is logged but does not decide whether the mapper activates.

On connection, the thread reads the six gamepad axes and current button state. If Steam mapping is enabled, it creates a per-pad `SteamPad` containing a fresh `steam::Processor`, a copy of the parsed settings and flags recording which sensors were successfully enabled. A raw HIDAPI output handle is opened only when trackpad haptics are configured and the device is one of the matched Steam devices. Failure to open the optional handle is logged; it does not reject the gamepad or stop input.

On disconnect, the same thread closes the output handle and SDL gamepad handle, then removes the per-device processor state. A reconnect gets a fresh processor and fresh event/cadence state.

## 3. Input adapter in `sdl.rs`

### 3.1 Raw state conversion

`Raw::read` reads button bits and the six SDL axes. `Raw::state` converts them to VODKA's existing `PadState`:

- stick axes are normalized to -1..1;
- SDL's positive-down Y axis is negated so VODKA's up direction is positive;
- the two additional analog axes are normalized to 0..1 and remain part of the ordinary pad state.

The left touchpad physical click is treated specially only while the Steam left-pad mapper owns it. In that case SDL button 20 is consumed as `Input.left_click`; in ordinary mode it continues to map to the View button. Rear paddles and capacitive contacts are sampled as separate signals for the mapper.

### 3.2 Touchpad and sensor sampling

The adapter queries the number of SDL touchpads and reads finger zero from the left/right touchpad. It constructs `steam::Touch { down, x, y }` values.

Sensor collection is conditional. The adapter enables gyro only if the mapper wants gyro and SDL reports the sensor. Accelerometer is enabled only when a non-`none` shake action needs it. SDL sensor update events are drained using a bounded queue loop; the last-arriving valid sample for each joystick ID and sensor is kept. Non-finite samples and zero timestamps are ignored. The gyro mapper validates timestamp progression and interval length; the SDL gyro watchdog re-enables a stalled sensor stream. Touchpad read failures briefly retain the last contact, then trigger a full SDL gamepad reopen after sustained failure.

### 3.3 Mapper invocation and publication

For each Steam pad, `Thread::read` builds `steam::Input` from touchpad contact, touchpad click, capacitive contact, paddle buttons and the newest gyro/accelerometer samples. It calls:

```rust
let output = steam.processor.update(input, state, steam.settings);
```

The returned `output.pad` replaces the raw `PadState` for publication to the existing common source snapshot. The returned `mouse_delta` is sent to `crate::mouselook::add_controller_delta`; it is not sent to Windows cursor APIs. The returned `haptics` is a pair of optional semantic events, not raw protocol bytes. Only the SDL layer converts these events to HID reports.

## 4. Pure mapper in `steam.rs`

### 4.1 Settings and validation

`Settings::from_env` reads the launcher's environment. Boolean parsing accepts `1/true/yes/on` and `0/false/no/off`; malformed values fall back to defaults. Floating-point values must be finite and are clamped to an explicit range.

Important defaults and ranges:

| Setting / environment key | Default | Range / meaning |
|---|---:|---|
| `LARP_STEAM_CONTROLLER` | Off | Global Steam mapper gate |
| `LARP_STEAM_LEFT_ENABLED` | On | Left-pad mapping gate |
| `LARP_STEAM_LEFT_MODE` | `dpad` | `dpad` or `analog` |
| `LARP_STEAM_LEFT_ALGORITHM` | `hybrid` | `hybrid` or `absolute` analog center |
| `LARP_STEAM_LEFT_SENSITIVITY` | 1.0 | 0.1..3.0 |
| `LARP_STEAM_LEFT_DEADZONE` | 0.10 | 0..0.5 |
| `LARP_STEAM_RIGHT_ENABLED` | On | Right-pad camera gate |
| `LARP_STEAM_RIGHT_SENSITIVITY` | 1400 | 100..6000 |
| `LARP_STEAM_HAPTICS` | Off | Global discrete trackpad effect gate |
| `LARP_STEAM_HAPTIC_INTENSITY` | +50% | -10..+100%; +50% is neutral |
| `LARP_STEAM_LEFT_HAPTICS` / `LARP_STEAM_RIGHT_HAPTICS` | On | Diagnostic per-side trackpad event gates |
| `LARP_STEAM_GRIP_RUMBLE` | On | Gate for ordinary SDL low/high rumble |
| `LARP_STEAM_GRIP_RUMBLE_INTENSITY` | 100% | 0..200% scaling of ordinary low/high channels |
| `LARP_STEAM_GYRO_ENABLED` | On | Global gyro feature gate |
| `LARP_STEAM_GYRO_SENSITIVITY` | 5.0 | 0.05..5.0 |
| `LARP_STEAM_GYRO_DEADZONE` | 0.025 | 0..0.5 |
| `LARP_STEAM_GYRO_INVERT_X/Y` | Off | Independent axis inversion |
| `LARP_STEAM_GYRO_RIGHT_PAD` / `RIGHT_STICK` | On | Gyro activation gates |
| `LARP_STEAM_GYRO_LEFT_STICK` / `LEFT_GRIP` / `RIGHT_GRIP` | Off | Additional gyro activation gates |
| `LARP_STEAM_SHAKE_ACTION` | `none` | `none`, `gyro` or a supported button action |
| `LARP_STEAM_PADDLE_*` | `none` | Four independent paddle actions |

The report-kind and script settings select alternate encoders for discrete trackpad events. They are internal diagnostic/runtime settings.

### 4.2 Left touchpad

In D-pad mode, a direction is emitted only while the physical pad click is held. The contact coordinate is classified into one of eight sectors; a small hysteresis margin prevents unstable switching around sector boundaries. Sector changes alter input only and do not generate haptic events.

In analog mode, the processor converts the normalized touch position to a virtual left-stick vector. Hybrid mode anchors the center to the first touch point; absolute mode uses the pad center `(0.5, 0.5)`. A deadzone is applied and the result is bounded to the stick range. The physical stick remains usable: whichever vector has the larger squared magnitude wins. Releasing the touch clears the virtual-stick state.

For either mode, physical click transitions generate a left-pad semantic click event: one event on press and one on release. Touch movement without click does not generate that event.

### 4.3 Right touchpad camera

The first right-pad contact establishes a baseline. Subsequent samples generate deltas from the previous normalized coordinate. Each axis is capped to ±0.25 per update to prevent large jumps, then multiplied by the configured sensitivity. The values feed VODKA's camera-look accumulator.

The right-pad haptic detector has its own anchor and requires at least 0.006 normalized units of movement before it emits a tick. It allows one tick per 16 mapper updates. A movement during the interval is discarded rather than queued. Initial contact and stationary touch are silent.

### 4.4 Gyroscope and accelerometer

The gyro activation condition is an OR of the configured gates: right-pad contact, right-stick touch, left-stick touch, left-grip touch, right-grip touch, or a paddle/shake action assigned to gyro. It still requires the global gyro option and a working SDL gyro sensor.

The processor consumes timestamped angular velocity. Samples closer than 3.5 ms are skipped. A gap longer than 35 ms re-establishes the baseline instead of accumulating an unexpectedly large delta. The angular velocity is integrated and converted to relative camera counts using the mapper's `MOUSE_COUNTS_PER_RADIAN` constant. Inversion is applied independently.

Accelerometer shake uses a high-pass signal against a slowly updated gravity estimate, with a cooldown to avoid repeated activation from one physical shake. If the configured action is a button, that button is merged into the pad state; if it is gyro, it opens a temporary gyro gate.

### 4.5 Rear paddles

The processor handles four independent booleans in left-upper, left-lower, right-upper, right-lower order. Each can do nothing, emit a supported gamepad button, or open the gyro gate while held. Multiple paddles may be down simultaneously and are processed in the same update.

## 5. Trackpad haptic event generation and encoding

The mapper returns a finite event, `HapticEffect { command, gain_db }`, rather than calling a device API. The current events are:

| Producer | Command | Baseline gain |
|---|---:|---:|
| Left physical click pressed | `0x02` | -14 dB |
| Left physical click released | `0x02` | -14 dB |
| Right-pad movement beyond threshold and cooldown | `0x01` | -3 dB |

No trackpad haptic is emitted for touch-down alone, left-pad movement, D-pad sector changes or stationary right-pad contact.

The intensity slider has +50% as its neutral point. The processor converts the requested percentage to an amplitude multiplier, then to a decibel offset, adds it to the event's baseline gain and clamps the result to -23..24 dB. The SDL layer selects a report family and produces the final report bytes.

The default report `0x82` contains report ID, zero-based trackpad selector, command and signed gain. Optional internal alternatives encode pulse (`0x81`), LFO tone (`0x83`), sweep (`0x84`) or script (`0x85`). Their side tables are not interchangeable. The alternate `0x83` in RC is a trackpad effect with left/right selector 0/1; it is not the removed grip-tone variant.

## 6. General rumble path

General game vibration reaches the common GameInput rumble mailbox as low/high motor values. The shared output worker routes the request to the active host source. When the source is SDL and the pad is a Steam controller, `steam::Settings::grip_rumble_speeds` applies the Steam-specific enabled gate and 0..200% multiplier.

`Thread::rumble` invokes `SDL_RumbleGamepad(gamepad, low, high, duration)`. Nonzero requests use a 2000 ms hold and are refreshed once per second while still active. A zero value requests stop. A refused SDL rumble is logged once to avoid per-tick log spam.

Its low/high physical actuator mapping is not confirmed, and the launcher setting is not a claim that the channels correspond to two independently addressable grips.

## 7. Common controller wrapper changes and retained invariants

The Steam mapper is integrated into the existing GameInput source abstraction:

- GameInput publishes pad snapshots and keeps the existing virtual pad/device model.
- A shared rumble output worker consumes the newest packed `Motors` request and routes it to the active host rumble callback or native PlayStation HID output.
- When the motor target changes, `motor_updates` sends zero to departed targets before applying output to replacement targets.
- In Auto mode, the wrapper chooses a single active host or HID target; it does not intentionally rumble both physical and virtual counterparts.
- `DeviceInfo.rumble_motors` advertises `0xF` when native PlayStation extended-effect hooks are available. Otherwise it advertises `0x3` (low/high only). Steam uses the ordinary low/high rumble channels.
- The feedback-strength generation gate invalidates stale requests. When feedback is muted in RC, it clears native PlayStation effects and pending PadHaptics output.
- Native PlayStation HID output and Steam SDL/HIDAPI output remain separate implementations with separate device handles and protocol encoders.

The net common-wrapper impact is intentionally narrow: Steam contributes an SDL source implementation and a pure mapper, while the existing GameInput virtual device, source abstraction, pad-state model and common rumble worker remain shared. There is no universal cross-controller haptics router.

## 8. Failure handling and concurrency

- SDL initialization, gamepad calls, rumble calls and HIDAPI writes remain on the SDL owner thread.
- GameInput callbacks publish state; they do not call SDL or HIDAPI.
- The HIDAPI handle is optional. Its absence disables the discrete output path, not gamepad input.
- Failed HID writes produce a rate-limited warning and may retry on a later eligible semantic event.
- Disconnect closes the output handle and gamepad handle on the owner thread.
- A successful host-side HID write reports transport acceptance only; it does not prove that the selected physical actuator moved.

## 9. Source index

| Source | Primary symbols / review targets |
|---|---|
| `gameinput/steam.rs` | `is_device`, `Settings::from_env`, `Processor::update`, `SlideFeedback`, `HapticEffect::with_intensity`, gyro/shake helpers |
| `gameinput/sdl.rs` | SDL ABI/API binding macro, `Api::bind/load`, `open_haptics`, `write_trackpad_haptic`, `Thread::plug/read/rumble/stop`, report encoders |
| `gameinput.rs` | `Device::new`, `Hub::new/start/poll/rumble`, `AutoHid::motor_targets`, `motor_updates`, source abstraction |
| `gameinput/feedback.rs` | `Feedback::current/enabled/motors`, `set_feedback_strength`, `Motors::needs_send` |
| `process/environment.rs` in launcher | Environment projection from LaunchOptions to the child process |

For exact byte layouts and SDL entry-point signatures see [protocol.md](protocol.md). For user-facing behavior see [mapper.md](mapper.md) and [haptics.md](haptics.md).
