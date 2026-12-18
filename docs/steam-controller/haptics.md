# Steam Controller (Triton): haptics and output — RC

**Branch:** `main`  
**Status:** implementation reference for the output paths included in this branch.

This page describes the two Steam Controller output paths currently implemented in VODKA: general game rumble and discrete trackpad effects. Report layouts are based partly on community reverse-engineering material, not an official Valve application specification.

**Manual status:** the user confirms that haptic functionality works through both direct USB (28DE:1302) and the Proteus Puck receiver (28DE:1304) on Windows x64, using a build assembled from a release artifact. This includes general game rumble and discrete trackpad effects. Ordinary GameInput rumble and discrete trackpad effects remain separate paths; Nereid is not covered.

## 1. Output inventory

| Output path | Producer | Transport |
|---|---|---|
| General game rumble | GameInput low/high motor values | SDL `SDL_RumbleGamepad` |
| Left trackpad click/release | Physical left-pad click edges from the Steam mapper | Triton HIDAPI short report |
| Right trackpad movement tick | Right-pad slide detector in the Steam mapper | Triton HIDAPI short report |

## 2. General rumble

The title's ordinary GameInput rumble callback publishes low/high motor levels to the common VODKA rumble worker. When the selected host source is SDL and the connected pad is a Steam Controller, the Steam settings apply:

`scaled = round(channel × clamp(GripRumbleIntensity, 0, 200) / 100)`

Both values are saturated to the unsigned 16-bit range. **Grip Rumble** off forces both channels to zero. The SDL thread calls `SDL_RumbleGamepad(gamepad, low, high, duration_ms)`; a nonzero request is held for 2000 ms and refreshed after one second while still active. A zero request sends a stop.

The physical actuator mapping of the low/high channels has not been established for every supported transport. Treat them as the general rumble channels, not as verified independent left/right grip motors.

The controls are independent of trackpad effects:
- **Grip Rumble**: gate for ordinary low/high SDL rumble.
- **Grip Rumble Intensity**: 0–200% scale, default 100%.

## 3. Discrete trackpad events

The mapper returns finite semantic events. It does not write a report itself.

| Event | Producer | Command | Baseline gain |
|---|---|---:|---:|
| Left pad physical click pressed | Click edge while left contact is down | `0x02` | -14 dB |
| Left pad physical click released | Release edge | `0x02` | -14 dB |
| Right pad moved past threshold and cooldown | Right-pad slide detector | `0x01` | -3 dB |

No event is generated for initial contact, left-pad movement, D-pad sector changes or stationary right-pad contact. Right-pad slide feedback requires at least 0.006 normalized movement from its current anchor and is rate-limited to one event per 16 mapper updates. Events inside the cooldown are dropped, not queued.

The global **Steam Controller Trackpad Haptics** switch is off by default. Internal side gates `LARP_STEAM_LEFT_HAPTICS=0` and `LARP_STEAM_RIGHT_HAPTICS=0` can disable individual event producers.

### Intensity

**Trackpad Haptic Intensity** ranges from -10% to +100% in 10-point steps. +50% is the neutral point. The mapper converts the deviation from +50% to an amplitude multiplier, converts that multiplier to a rounded dB offset, adds the offset to the event's baseline gain, and clamps the result to the encoder's accepted range (-23..24 dB).

This control affects discrete trackpad events only. It does not scale general SDL rumble.

## 4. Triton short-report transport

The SDL adapter opens a second HIDAPI handle using the exact joystick path supplied by SDL. SDL retains the normal input gamepad handle; the additional handle is used for output writes only. It is optional and its absence does not prevent gamepad input.

The default report is `0x82`:

| Byte | Value |
|---:|---|
| 0 | Report ID `0x82` |
| 1 | Trackpad selector: left `0`, right `1` |
| 2 | Command: tick `1`, click `2` |
| 3 | Signed gain in dB encoded in one byte |

The 0x82 selector is zero-based. Other Triton message families use different side tables; do not copy selectors between report types.

For diagnostics, the mapper can also select alternate encoders for discrete trackpad events:

| Report | Behavior | Side selector |
|---|---|---|
| `0x81` | Pulse | Right=0, left=1 |
| `0x83` | LFO tone: tick 190 Hz/45 ms; click 135 Hz/90 ms | Left=0, right=1 |
| `0x84` | Sweep: tick 150→320 Hz, click 110→260 Hz, 80 ms | Left=0, right=1 |
| `0x85` | Script ID 1..16 | Left=0, right=1 |

Every report family has its own layout and side table. The `0x83` encoder documented here is the trackpad effect format, with left/right selectors 0/1.

### Failure handling

If SDL lacks optional HIDAPI exports or cannot open the output handle, trackpad effects are unavailable and an explanatory warning is logged. Ordinary input and SDL rumble continue. A failed report write is logged once until a later write succeeds; a subsequent eligible event retries the output. The SDL polling thread owns all HIDAPI calls and closes the handle on disconnect/teardown.

A positive `SDL_hid_write` result is a host-side transport result only. It is not proof of physical actuator response.

## 5. Verification and release acceptance

The user confirms that haptic functionality is available through both direct USB and the Puck receiver. Focused source tests cover event selection, intensity conversion, report encoding and selected HID write helpers. These are functional reports, not a complete stress/failure matrix or proof for every supported transport.

Remaining acceptance work:

- Exercise general rumble edge cases: low-only, high-only, low+high, stop, feedback mute, Grip Rumble off, and intensity at 0%, 50%, 100% and 200%.
- Exercise trackpad boundaries: initial-contact and stationary-touch silence, movement threshold/cooldown and minimum/maximum intensity.
- Exercise failure handling: missing HIDAPI export, failed open/write, retry/recovery and continued ordinary input when trackpad output is unavailable.
- Exercise lifecycle: unplug/reconnect, application exit, source-target handoff and mute must not leave an actuator running.
- Nereid (28DE:1305) is the receiver built into Steam Machine (Linux); no Steam Machine is available for this project's testing, so that transport cannot currently be physically validated and remains unverified.

Record the exact device/receiver, firmware, transport, VODKA commit, SDL 3.4.20 DLL SHA-256, observed effect and relevant log output. A successful SDL HIDAPI write is not by itself proof of a physical response. Do not infer a left/right physical actuator mapping from the low/high API parameter names.

See [protocol.md](protocol.md) for report layouts and [implementation.md](implementation.md) for the call sequence. The complete release gate is tracked in [todo.md](todo.md).

## References

- [SDL 3.4.20 release](https://github.com/libsdl-org/SDL/releases/tag/release-3.4.20)
- [SDL Gamepad API](https://wiki.libsdl.org/SDL3/CategoryGamepad)
- [SDL HIDAPI](https://wiki.libsdl.org/SDL3/CategoryHIDAPI)
- [PadForge: Steam Controller haptics internals](https://padforge.org/docs/reference/steam-controller-haptics-internals/)
- [OpenPuck protocol](https://github.com/safijari/openpuck/blob/main/docs/PROTOCOL.md)
- [SC2 research haptics protocol](https://github.com/CouchTurtle/sc2-research/blob/main/docs/HAPTICS.md)
