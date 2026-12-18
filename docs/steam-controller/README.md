# Steam Controller (2026 / Triton) — RC implementation reference

**Branch:** main  
**Status:** end-to-end Steam Controller functionality is user-confirmed working through both direct USB and the Proteus Puck receiver on Windows x64.

This documentation covers the Steam Controller input mapper and output paths implemented in this RC branch. The user has confirmed that the controller starts and all implemented functions work through both direct USB (28DE:1302) and the Proteus Puck receiver (28DE:1304) on Windows x64. The reported working set for both connections includes ordinary controls, both touchpads, gyro, rear paddles, general rumble and trackpad haptics. These are separate user-reported manual results; they do not establish Nereid-receiver acceptance. Nereid (28DE:1305) is the receiver built into Steam Machine, which runs Linux. No Steam Machine is available for this project's testing, so Nereid cannot currently be tested and remains unverified. Firmware, SDL DLL hash and exact VODKA build identity were not supplied.

The supported software envelope is Windows x64, the Triton USB controller / receiver IDs below, and exactly SDL 3.4.20. Native Bluetooth PID 28DE:1303 is not matched.

## Documentation map

1. [Mapper and input behavior](mapper.md) — device identification, settings, input sampling, touchpads, gyro, accelerometer and paddles.
2. [Haptics and output transport](haptics.md) — general rumble, discrete trackpad effects, report layouts and acceptance checks.
3. [Device and protocol specification](protocol.md) — hardware IDs, exposed signals, SDL/HIDAPI calls and the subset of Triton reports used here.
4. [Code walkthrough](implementation.md) — source ownership, call flow, state transitions and common GameInput integration.
5. [SDL runtime compatibility](runtime.md) — runtime loading, ABI/API inventory, sensor-event handling and thread constraints.
6. [Shared controller wrapper](shared-haptics-architecture.md) — how host pads, native PlayStation pads and rumble requests are joined and routed.
7. [Release validation](todo.md) — confirmed functionality and remaining release checks.

## Implemented functionality

| Area | RC implementation | Release note |
|---|---|---|
| Device discovery | VID/PID match for 28DE:1302, 28DE:1304 and 28DE:1305 | Native Bluetooth PID 28DE:1303 is excluded |
| Input | SDL buttons, six axes, two touchpads, capacitive contacts, gyro, accelerometer and four paddles | Requires SDL 3.4.20 |
| Left touchpad | Click-gated 8-way D-pad or analog-stick emulation (hybrid/absolute) | Pad movement itself does not emit haptics |
| Right touchpad | Relative camera input accumulated by VODKA | Does not move the OS cursor |
| Motion | Gyro camera gates; optional accelerometer shake action | Sensor availability is device/runtime dependent |
| Rear paddles | Four independent button or gyro actions | Each slot can be configured independently |
| General rumble | GameInput low/high → common rumble path → SDL rumble API | Physical actuator mapping of low/high is not specified as left/right |
| Trackpad haptics | Left click/release and right movement ticks through Triton HIDAPI reports | Separate from general rumble; opt-in |
| Native PlayStation effects | Kept in their own HID/PadHaptics implementation | Not merged with the Steam transport |

## Device and runtime support

| VID | PID | Device / transport |
|---|---|---|
| 0x28DE | 0x1302 | Steam Controller over USB |
| 0x28DE | 0x1304 | Proteus Puck receiver |
| 0x28DE | 0x1305 | Nereid receiver (Steam Machine; Linux) |

Bluetooth PID 0x1303 is not matched. Linux support is not claimed. SDL is loaded from LARP_SDL_PATH (a directory containing SDL3.dll) or beside the executable and is rejected unless SDL_GetVersion reports exactly 3.4.20. See [runtime.md](runtime.md).

## Output model at a glance

There are two independent Steam output paths:

- **General rumble:** the title's GameInput low/high motor values flow through the common VODKA rumble worker to the SDL source. For a Steam pad, the mapper gates and scales the values before the SDL rumble call.
- **Trackpad effects:** the mapper emits finite semantic events (left physical click/release and right-pad movement tick). The SDL polling thread encodes a supported Triton report and writes it through a separate HIDAPI output handle.

User-reported USB and Puck checks confirm that both haptic paths are available through each tested transport. Keep the two paths distinct in diagnostics: ordinary GameInput rumble and discrete trackpad effects use separate output paths. The low/high channel names do not establish which physical actuator responds.

## Verification status

- **Manual functional check:** all implemented Steam Controller functions are user-confirmed working through direct USB (VID:PID 28DE:1302) and the Proteus Puck receiver (VID:PID 28DE:1304) on Windows x64. This includes ordinary controls, both touchpads, gyro, rear paddles, general rumble and discrete trackpad haptics.
- **Hardware matrix:** direct USB and Proteus Puck are manually confirmed. Nereid (28DE:1305) is the Steam Machine receiver (Linux); no Steam Machine is available for this project's testing, so its hardware path cannot currently be validated. Firmware, SDL DLL hash and exact VODKA build identity were not supplied.
- **Automated checks:** tests exist for mapper math, event selection, gain conversion, report layouts and transport helpers; see the release checklist for outstanding CI evidence.
- **Packaging:** the user reports that hardware testing is performed on a build assembled from a release artifact. Do not schedule a duplicate development-build-versus-artifact smoke test; record the exact artifact provenance and SDL runtime hash in todo.md when available.

Use [todo.md](todo.md) as the release gate. For the report field reference and code-level call sequence, start with [protocol.md](protocol.md) and [implementation.md](implementation.md).
