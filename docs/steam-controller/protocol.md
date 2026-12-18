# Steam Controller (Triton): device and protocol reference — RC

**Branch:** `main`  
**Implementation sources:** `crates/larp-hle/src/modules/gameinput/sdl.rs` and `gameinput/steam.rs`.

This page documents the protocol surface that the RC code actually uses. Report layouts are based on the VODKA encoders and community reverse-engineering references; they are not an official Valve application specification. Where the source only encodes a report but hardware acceptance is absent, that distinction is explicit.

## 1. Supported hardware identity

The matcher uses USB vendor/product identifiers from SDL, not the localized gamepad name:

| VID | PID | RC classification |
|---|---|---|
| `0x28DE` | `0x1302` | USB controller |
| `0x28DE` | `0x1304` | Proteus Puck |
| `0x28DE` | `0x1305` | Nereid receiver (Steam Machine; Linux) |
| `0x28DE` | `0x1303` | Not enabled (native Bluetooth) |

The predicate is implemented by `steam::is_device(vendor, product)`. The first three IDs are accepted; every other ID is left on the ordinary host-gamepad path. Support is scoped to Windows x64 and the pinned SDL 3.4.20 runtime.

## 2. Input signals and SDL mapping

The SDL adapter reads the standard gamepad axes in this order:

| Axis index | Signal | Normalization |
|---:|---|---|
| 0 | Left stick X | `raw / 32767`, clamped to -1..1 |
| 1 | Left stick Y | Negated before normalization; up is positive |
| 2 | Right stick X | `raw / 32767`, clamped to -1..1 |
| 3 | Right stick Y | Negated before normalization; up is positive |
| 4 | Additional analog input A | `raw / 32767`, clamped to 0..1 |
| 5 | Additional analog input B | `raw / 32767`, clamped to 0..1 |

The two additional analog axes are forwarded as part of the ordinary pad input.

The physical left touchpad click is SDL gamepad button 20. When the left-pad mapper owns the touchpad, this button becomes the mapper's click signal; otherwise the usual SDL View-button mapping remains. The four rear paddles are read from SDL buttons 16–19 and are separately assigned by the mapper.

The Triton SDL 3.4.20 mapping used by the source is:

| SDL button | RC meaning |
|---|---|
| 16 | Right paddle upper |
| 17 | Left paddle upper |
| 18 | Right paddle lower |
| 19 | Left paddle lower |
| 20 | Physical left touchpad click / ordinary View mapping |
| MISC3 (22) | Left-stick capacitive touch |
| MISC4 (23) | Right-stick capacitive touch |
| MISC5 (24) | Left-grip capacitive touch |
| MISC6 (25) | Right-grip capacitive touch |

MISC5/MISC6 grip aliases are explicitly annotated in `sdl.rs`: the SDL 3.4.20 Triton mapping represents left grip touch as MISC5 and right grip touch as MISC6. These are touch-presence signals, not motor output signals.

Two touchpads are sampled through SDL's touchpad API. VODKA reads finger zero from touchpad index 0 (left) and index 1 (right), retaining the normalized x/y coordinates and contact state. Coordinates are used by the mapper, not forwarded as raw touch reports to the game.

## 3. Sensors and event ABI

Gyroscope and accelerometer use SDL's gamepad sensor API:

- `SDL_GamepadHasSensor(gamepad, sensor)` checks availability.
- `SDL_SetGamepadSensorEnabled(gamepad, sensor, true)` requests sampling.
- The event queue accepts only `SDL_EVENT_GAMEPAD_SENSOR_UPDATE` events.
- Sensor event data is checked for a nonzero timestamp and finite XYZ values.
- The last-arriving valid sample per joystick ID and sensor is retained. The event queue arrival order is authoritative; timestamps are validated downstream by the mapper, because a sensor clock can reset and regress.

The event drain is bounded to at most four batches of 64 events per poll. The SDL event ABI is guarded with compile-time size/alignment assertions: the gamepad sensor event is 48 bytes and the enclosing SDL event union is 128 bytes with 8-byte alignment. This is intentionally pinned to the selected SDL ABI; a runtime update requires re-auditing these declarations.

The mapper interprets gyro samples as radians/second and accelerometer samples as metres/second², with timestamps supplied by SDL. Gyro integration skips intervals below 3.5 ms and re-baselines after gaps over 35 ms rather than integrating a large catch-up delta.

## 4. SDL runtime calls used by the adapter

The Windows loader obtains function exports from the selected `SDL3.dll` and validates `SDL_GetVersion` against exactly 3.4.20 before initialization. The relevant bound calls are listed below. The C ABI signatures are shown in Rust-like form for readability.

### Runtime and polling

| SDL call | Bound signature / role |
|---|---|
| `SDL_SetMainReady` | `() -> ()`; marks the executable ready for SDL startup |
| `SDL_SetHint` | `(name: *const c_char, value: *const c_char) -> bool`; configures runtime hints |
| `SDL_Init` / `SDL_Quit` | `(flags: u32) -> bool` / `() -> ()`; start and stop SDL |
| `SDL_GetError` / `SDL_free` | Reads SDL error text and frees SDL-owned allocations |
| `SDL_GetVersion` | `() -> c_int`; exact runtime version gate |
| `SDL_SetJoystickEventsEnabled`, `SDL_SetGamepadEventsEnabled` | `(enabled: bool) -> ()`; controls event sources |
| `SDL_SetEventEnabled` | `(type: u32, enabled: bool) -> ()`; enables the sensor-update event |
| `SDL_PeepEvents` | `(events, count, action, min_type, max_type) -> c_int`; bounded sensor event drain |
| `SDL_UpdateGamepads` | `() -> ()`; refreshes gamepad state |
| `SDL_GetGamepads` | `(count: *mut c_int) -> *mut u32`; enumerates joystick IDs |
| `SDL_OpenGamepad` / `SDL_CloseGamepad` | `(id: u32) -> Gamepad` / `(gamepad: Gamepad) -> ()`; device lifecycle |
| `SDL_GamepadConnected` | `(gamepad: Gamepad) -> bool`; detects disconnect |
| `SDL_GetGamepadName` | `(gamepad: Gamepad) -> *const c_char`; diagnostics only, not device matching |
| `SDL_GetGamepadVendorForID` / `SDL_GetGamepadProductForID` | `(id: u32) -> u16`; hardware identity |
| `SDL_GetGamepadButton` | `(gamepad: Gamepad, button: c_int) -> bool`; digital/paddle/contact input |
| `SDL_GetGamepadAxis` | `(gamepad: Gamepad, axis: c_int) -> i16`; stick and additional analog axes |
| `SDL_GetNumGamepadTouchpads` | `(gamepad: Gamepad) -> c_int`; checks available touchpads |
| `SDL_GetGamepadTouchpadFinger` | `(gamepad, touchpad, finger, down*, x*, y*, pressure*) -> bool`; samples a touch contact |
| `SDL_GamepadHasSensor` / `SDL_SetGamepadSensorEnabled` | `(gamepad, sensor) -> bool` / `(gamepad, sensor, enabled) -> bool`; sensor capability and activation |
| `SDL_RumbleGamepad` | `(gamepad, low: u16, high: u16, duration_ms: u32) -> bool`; general low/high rumble |

Not all functions are used on every poll. Device enumeration and sensor work are performed only where the relevant path is active.

### Optional SDL HIDAPI exports

Trackpad output is optional and must not prevent ordinary input if an export or handle is unavailable:

| SDL call | Bound signature / role |
|---|---|
| `SDL_GetJoystickPathForID` | `(id: u32) -> *const c_char`; obtains the exact path associated with SDL's joystick |
| `SDL_hid_open_path` | `(path: *const c_char) -> HidDevice`; opens a separate output handle |
| `SDL_hid_write` | `(device, data: *const u8, length: usize) -> c_int`; writes one encoded report |
| `SDL_hid_close` | `(device) -> ()`; closes the separate output handle |

The SDL gamepad handle remains responsible for input. The additional HIDAPI handle is used for output only. The SDL polling thread opens, writes and closes it; no other thread owns the native handle.

## 5. Triton output reports emitted by RC

### 5.1 General rumble: SDL rumble API

General GameInput low/high motor values reach the SDL rumble callback. The Steam settings layer independently gates and scales the 16-bit low and high values:

`scaled = round(input × clamp(intensity, 0, 200) / 100)`

The result saturates to 0..65535. If Grip Rumble is disabled, both values become zero. Nonzero requests are sent with a 2000 ms SDL duration and refreshed after one second while held; a zero request sends a stop. These low/high lanes must not be described as verified left/right physical grip motors: their physical mapping has not been established in the current acceptance record.

### 5.2 Trackpad command report `0x82`

The default trackpad report is a four-byte command:

| Byte | Meaning |
|---:|---|
| 0 | Report ID `0x82` |
| 1 | Trackpad selector: `0x00` left, `0x01` right |
| 2 | Command: `0x01` tick, `0x02` click |
| 3 | Signed gain in dB, encoded as its 8-bit representation |

The selector is zero-based and specific to this report family. The mapper's default gains are -3 dB for right-pad movement ticks and -14 dB for left-pad physical click/release. Valid gains are clamped to the Triton command range -23..24 dB.

### 5.3 Optional trackpad report encoders

The runtime can select additional trackpad encoders through internal environment settings. These are alternate encodings of the mapper's discrete trackpad events.

| Report | Encoded effect | Side table in this report |
|---|---|---|
| `0x81` | Finite pulse; on-time depends on tick/click and gain | Right=0, left=1 |
| `0x83` | Finite LFO tone; tick 190 Hz/45 ms, click 135 Hz/90 ms | Left=0, right=1 |
| `0x84` | Finite logarithmic sweep; tick 150→320 Hz, click 110→260 Hz, 80 ms | Left=0, right=1 |
| `0x85` | Script selection (IDs 1..16) with gain | Left=0, right=1 |

Report families have distinct layouts and side tables. Do not copy the `0x81` side mapping into `0x82` or `0x83`. **RC's `0x83` trackpad selector is 0/1**.

The two additional analog input axes are exposed as part of the normal gamepad state.

## 6. Functional status and hardware acceptance

The user confirms that all implemented Steam Controller functions work through both direct USB (VID:PID 28DE:1302) and the Proteus Puck receiver (VID:PID 28DE:1304) on Windows x64. The reported working set for both connections includes standard controls, both touchpads, gyro, rear paddles, general rumble and trackpad haptics. Firmware, exact VODKA build and SDL DLL hash were not supplied, so these are user-reported manual results rather than fully reproducible hardware records. Nereid (28DE:1305) is the receiver built into Steam Machine, which runs Linux. No Steam Machine is available for this project's testing, so Nereid cannot currently be tested; its hardware status remains unverified, not failed. VODKA's Steam Controller implementation is scoped to Windows x64, and Linux support is not claimed. Additional edge-case checks should cover reconnect, sensor availability, haptic stop/failure handling and the exact report response.

The low/high SDL rumble lanes remain general motor channels; this document does not assign them to left/right physical actuators.

## 7. References

- [SDL 3.4.20 release](https://github.com/libsdl-org/SDL/releases/tag/release-3.4.20)
- [SDL Gamepad API](https://wiki.libsdl.org/SDL3/CategoryGamepad)
- [SDL HIDAPI API](https://wiki.libsdl.org/SDL3/CategoryHIDAPI)
- [PadForge: Steam Controller haptics internals](https://padforge.org/docs/reference/steam-controller-haptics-internals/)
- [OpenPuck protocol](https://github.com/safijari/openpuck/blob/main/docs/PROTOCOL.md)
- [SC2 research haptics protocol](https://github.com/CouchTurtle/sc2-research/blob/main/docs/HAPTICS.md)
