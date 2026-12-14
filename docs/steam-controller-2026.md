# Steam Controller (2026)

VODKA reads the Steam Controller (2026) through SDL3's HIDAPI driver. It does
not use Steamworks, Steam Input, or a running Steam client.

## Requirements and connection

- Use an SDL3 runtime with the Steam Triton HIDAPI driver (SDL 3.4.10 or newer).
- USB-C and the Steam Controller Puck are handled by SDL's HIDAPI driver.
- Bluetooth support is enabled by the `SDL_JOYSTICK_HIDAPI_STEAM=1` hint set
  by VODKA before SDL initialization.
- SDL 3.6 or newer additionally exposes grip and thumbstick capacitive sensors;
  VODKA loads those APIs optionally, so older SDL3 runtimes still work. Grip
  sensing gates gyro activation; thumbstick-touch state is read but has no
  equivalent in the title's XInput input ABI.

## Input mapping

- ABXY, D-pad, bumpers, triggers, View, Menu and Steam/Guide map to the
  existing XInput-compatible layout.
- Both trackpads are read independently, including normalized position and
  pressure. While touched, the left and right pads act as virtual left and
  right sticks. When released, the physical thumbsticks are used.
- Four rear paddles are exposed through the available XInput buttons as aliases:
  right/left paddle 1 -> right/left bumper; right/left paddle 2 -> right/left
  stick click. The QAM and both trackpad clicks map to View.
- Gyroscope data is available as an opt-in right-stick camera input. On SDL 3.6+
  it activates while either grip sensor is touched; on older SDL3 versions
  (which do not expose grip state) it is continuously available when enabled.

## Haptics

- The game's ordinary low/high-frequency rumble is sent to the two grip LRAs
  through SDL's gamepad rumble API.
- A pressure click on either trackpad sends a short, side-specific Triton
  haptic pulse through SDL's gamepad effect API. This is separate from grip
  rumble and does not require Steam Input.
- This is pulse-level control, not arbitrary waveform/PCM streaming or a full
  tactile-effects authoring API.

## Configuration

Set these variables before starting VODKA:

- Gyro-to-camera mapping is enabled by default when the controller exposes an SDL gyro sensor. Set `LARP_STEAM_GYRO=0` to disable it; `1`, `on`, `true` or `yes` explicitly enable it.
- Gyro sensitivity defaults to `1.5`. `LARP_STEAM_GYRO_SENSITIVITY` can override the multiplier (accepted range greater than 0 and up to 20).

Trackpads take precedence over the corresponding physical stick while touched.
The right trackpad takes precedence over gyro camera input.
