# Steam Controller (2026 / Triton): mapper and input — RC

**Branch:** `main`  
**Runtime:** Windows x64, exactly SDL 3.4.20  
**Implementation:** `crates/larp-hle/src/modules/gameinput/steam.rs` and `gameinput/sdl.rs`.

The Steam mapper is a translator inside VODKA's existing SDL gamepad source. It converts the supported controller's SDL buttons, axes, touchpads and sensors into the existing GameInput pad state, camera-look deltas and optional discrete trackpad haptic events. It does not create a second gamepad-input backend.

**Manual status:** the user confirms that all implemented controller functions work through both direct USB (28DE:1302) and the Proteus Puck receiver (28DE:1304), including ordinary controls, both touchpads, gyro, all configured rear-paddle actions, general rumble and trackpad haptics. These are separate user-reported Windows x64 functional passes. Nereid (28DE:1305) is the receiver built into Steam Machine (Linux); no Steam Machine is available for this project's testing, so that path cannot currently be tested and remains unverified. Firmware, SDL DLL hash and exact build identity were not supplied.

## 1. Compatibility and requirements

VODKA matches hardware identifiers, not a controller display name:

| VID | PID | Device / transport |
|---|---|---|
| `0x28DE` | `0x1302` | USB controller |
| `0x28DE` | `0x1304` | Proteus Puck receiver |
| `0x28DE` | `0x1305` | Nereid receiver (Steam Machine; Linux) |

Native Steam Controller Bluetooth PID `0x1303` is not enabled. Linux support is not claimed. Ordinary Bluetooth XInput-compatible pads are unaffected.

The runtime accepts exactly SDL 3.4.20. The loader reads the reported version from `SDL_GetVersion` and rejects any other value before starting the gamepad service. `LARP_SDL_PATH`, when used, names a directory containing `SDL3.dll`, not a DLL filename. See [runtime.md](runtime.md) and [protocol.md](protocol.md).

## 2. Enable and configure

Open **Settings → Controller → Steam Controller (2026)**.

| Setting | Role | Default |
|---|---|---:|
| Steam Controller 2026 | Global mapper enable | Off |
| Left touchpad mapper | Enables left-pad D-pad/analog mapping | On when mapper enabled |
| Left mode | `dpad` or `analog` | D-pad |
| Left analog algorithm | `hybrid` or `absolute` | Hybrid |
| Left sensitivity | Analog vector scaling | 1.0 |
| Left dead zone | Analog dead zone / D-pad center threshold | 0.10 |
| Right touchpad | Relative camera input gate | On |
| Right sensitivity | Camera delta scale | 1400 |
| Gyroscope Camera | Global gyro feature | On |
| Gyro sensitivity / dead zone | Integrated camera response | 5.0 / 0.025 |
| Gyro activation gates | Right pad, right stick, left stick, left/right grip touch | Right pad and right stick on; others off |
| Rear paddles | Four independent button/gyro actions | None |
| Accelerometer Shake Action | Shake-to-button or shake-to-gyro | Off |
| Steam Controller Trackpad Haptics | Discrete left click/right movement output | Off |
| Trackpad Haptic Intensity | Event amplitude adjustment | +50% (neutral) |
| Grip Rumble | Ordinary SDL low/high rumble gate | On |
| Grip Rumble Intensity | Ordinary low/high scale | 100% |

Trackpad haptics default off. Grip Rumble is separate; it only becomes effective through the Steam mapper's SDL rumble branch.

Configuration is projected to `LARP_*` environment variables by the launcher before process startup. The SDL thread parses its `steam::Settings` once during startup; newly changed values take effect on the next game launch.

## 3. End-to-end input path

1. The existing SDL polling thread initializes the pinned SDL runtime and enumerates gamepads.
2. It reads VID/PID using SDL and matches the Steam device predicate.
3. For each matching device, it creates a per-pad Steam processor and enables only the requested, available sensors.
4. Every polling tick reads the raw button/axis state and touchpad contacts. Sensor events are drained separately when required.
5. The adapter builds a normalized `steam::Input` and calls `Processor::update(input, pad_state, settings)`.
6. The returned `PadState` is published through the existing common source snapshot. Mouse-look deltas go to VODKA's camera accumulator. Optional haptic events are encoded/written by the SDL owner thread.
7. General rumble requests are handled by the same SDL owner thread through `SDL_RumbleGamepad`.

The SDL loop polls at approximately 1 ms. The shared GameInput wrapper continues to consume source snapshots on its own existing poll schedule. The mapper does not feed OS cursor movement.

## 4. SDL button, axis and contact mapping

### Axes

The mapper reads six standard axes in this order:

| Axis | Signal | Converted value |
|---:|---|---|
| 0 | Left stick X | -1..1 |
| 1 | Left stick Y | -1..1; Y inverted so up is positive |
| 2 | Right stick X | -1..1 |
| 3 | Right stick Y | -1..1; Y inverted so up is positive |
| 4 | Additional analog input A | 0..1 |
| 5 | Additional analog input B | 0..1 |

Conversion is `raw / 32767`, clamped to the relevant range. The two additional analog axes remain part of the ordinary gamepad state.

### Physical buttons and capacitive contacts

| SDL input | Meaning |
|---|---|
| Button 16 | Right upper paddle |
| Button 17 | Left upper paddle |
| Button 18 | Right lower paddle |
| Button 19 | Left lower paddle |
| Button 20 | Physical left touchpad click; maps to View when the mapper does not own it |
| MISC3 (22) | Left-stick touch |
| MISC4 (23) | Right-stick touch |
| MISC5 (24) | Left-grip touch |
| MISC6 (25) | Right-grip touch |

The left-pad mapper consumes the physical click as a distinct click signal only while enabled. The ordinary View mapping remains when the mapper is disabled. Paddle buttons are kept out of the ordinary title button set and are interpreted by the mapper's four independent action slots.

### Touchpads

SDL touchpad index 0 is treated as the left touchpad and index 1 as the right. VODKA reads finger zero's contact flag and normalized x/y position. Pressure is sampled by SDL but is not used by the current mapping rules.

## 5. Left touchpad modes

### 5.1 Eight-way D-pad

The left pad acts as an eight-way D-pad only while the physical pad click is held. Touching or moving without clicking does not press a direction. The normalized coordinate is divided into directional sectors with a center dead zone and hysteresis; the current sector is retained near sector boundaries to avoid flicker.

While clicked, a sector change changes the mapped direction button. A release clears the virtual direction. Direction-sector movement is not a haptic event; only the physical click/release transition can create a trackpad click effect when haptics are enabled.

### 5.2 Analog mode

Analog mode turns the touch coordinate into a virtual left-stick vector.

- **Hybrid:** the first touch point becomes a temporary center. Moving away from the contact point moves the virtual stick; lifting the finger resets it.
- **Absolute:** the center is the normalized pad center, `(0.5, 0.5)`. Position relative to that center becomes the stick vector.

The vertical axis is inverted to preserve the standard up-positive convention. Sensitivity and dead-zone are applied before clamping. The real left stick is never disabled: VODKA compares squared magnitudes of physical and virtual stick vectors and retains whichever is stronger.

The physical pad click remains independent and can emit a click/release haptic event even in analog mode.

## 6. Right touchpad camera

The first contact establishes a baseline and produces no camera jump. Each subsequent sample subtracts the previous normalized coordinate. Per-update movement is capped to ±0.25 per axis, multiplied by right-pad sensitivity and passed to `mouselook::add_controller_delta`.

The signal is relative camera input, not a Windows mouse event. Lifting the finger clears the baseline; the next contact begins a fresh baseline.

## 7. Gyroscope camera

The gyro is activated only when the global Gyroscope Camera option is enabled and at least one configured gate is active:

- right touchpad contact;
- right-stick capacitive touch;
- left-stick capacitive touch;
- left-grip capacitive touch;
- right-grip capacitive touch;
- a rear paddle assigned to **Gyro while held**;
- an accelerometer shake action configured as **Gyro while shaking**.

The sensor reports radians per second in controller axes. The processor uses sample timestamps rather than assuming a fixed frame interval. It skips very short intervals below 3.5 ms and re-baselines on gaps over 35 ms. This avoids applying noisy or stale sample deltas and prevents a large catch-up camera jump after a missed interval. X/Y inversion is independent. Sensitivity and dead zone shape the integrated response before it is quantized to camera counts.

Sensor enablement is best-effort: if SDL reports that a sensor is absent or refuses to enable it, VODKA logs a warning while ordinary touchpad and button input continues.

## 8. Accelerometer shake action

Accelerometer sampling is requested only if a non-`none` shake action is configured. The processor tracks a slowly changing gravity estimate and examines the high-pass acceleration component for a deliberate shake. A cooldown prevents a single shake from generating repeated actions.

Supported actions follow the same action parser as paddles: no action, a supported gamepad button, or gyro activation. This does not create haptic feedback; it is an input action.

## 9. Rear paddles

The four independent slots are ordered left upper, left lower, right upper and right lower. Each may be configured as:

- `none`;
- one of the supported gamepad buttons (A/B/X/Y, LB/RB, View/Menu, LS/RS);
- `gyro` to activate gyro while the paddle is held.

Multiple paddles are processed in one mapper update. Button assignments are merged into the virtual pad state; gyro assignments OR into the gyro activation gate. Device removal discards per-device mapper state.

## 10. Interaction with output features

The mapper can generate two classes of trackpad event: physical left-pad click/release, and sparse right-pad movement tick. It does not vibrate on left-pad movement or D-pad sector changes. See [haptics.md](haptics.md) for report encoding and intensity.

The ordinary GameInput rumble path remains separate from discrete trackpad haptics. It supplies low/high channels to SDL, gated and scaled by Grip Rumble.

## 11. Troubleshooting

- **No Steam mapper activation:** verify the VID/PID is one of the three matched pairs and check the log; the display name is not the match key. Nereid (28DE:1305) belongs to Steam Machine (Linux), which is not available for hardware testing in this project.
- **SDL startup fails:** verify `SDL3.dll` is in the executable directory or the directory named by `LARP_SDL_PATH`, and that its reported version is exactly 3.4.20.
- **No touchpad/sensor input:** confirm the transport and SDL runtime; check logs for sensor availability. Sensor failure should not disable ordinary buttons/axes.
- **No trackpad effects:** enable both the mapper and Trackpad Haptics, reconnect/relaunch, and inspect raw-HID handle/write warnings.
- **No general rumble:** check Grip Rumble and its intensity separately from Trackpad Haptics; the host/transport may refuse SDL rumble.
- **Duplicate or remapped input:** disable Steam Input for VODKA in Steam's per-game settings and reconnect the controller.

## 12. Verification and release acceptance

The user-reported Puck test confirms the complete implemented feature set is available in an actual running setup. The source also contains focused tests for D-pad sectors/click gating, analog-stick math, camera deltas, gyro gates/timestamps, paddle/shake mapping, haptic event selection and bounded sensor-event handling; the existence of those tests is not itself a passing CI result.

The USB and Puck results cover the user's reported working configuration, and the hardware tests are performed on a build assembled from a release artifact. Remaining work is not a repeat of the baseline feature test: record the exact artifact, firmware and SDL DLL hash, and cover untested edge cases such as sensor loss/recovery, simultaneous paddle actions and View fallback when the mapper is disabled. Nereid is the Steam Machine Linux receiver; because no Steam Machine is available for testing, that transport cannot currently be hardware-validated and must remain unverified. The full software and packaging gate is in [todo.md](todo.md).

For the full source trace see [implementation.md](implementation.md); for device and API call details see [protocol.md](protocol.md).
