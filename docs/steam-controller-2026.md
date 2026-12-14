# Steam Controller (2026)

VODKA reads the Steam Controller (2026) through SDL3's HIDAPI driver. It does
not use Steamworks, Steam Input, or a running Steam client.

## Requirements and connection

- Use the launcher-installed SDL3 3.4.22 x64 runtime. The Steam Triton HIDAPI driver was added in SDL 3.4.10; VODKA pins the official 3.4.22 x64 release and verifies both the archive and extracted files by SHA-256.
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
- A pressure transition on either trackpad sends a short, side-specific Triton
  HID output report (report ID 0x81). VODKA obtains the HID path from SDL, opens
  a second Windows HID handle with read/write sharing, and writes the padded
  output report directly. This avoids the short-output-report limitation in
  the stable SDL 3.4.x Steam Triton effect handler; it does not replace SDL's
  discovery, input, or grip-rumble path.
- Trackpad haptics are pulse-level control, not arbitrary waveform/PCM
  streaming or a full tactile-effects authoring API. No Steam Input or
  Steamworks dependency is required.

## Configuration

The launcher stores the Steam Controller profile in `steam-controller.ini`
beside `vodka.exe`. The game process reads it at startup; restart the game
after changing settings.

- Left trackpad: optional virtual left stick, four-way D-pad, or disabled.
- Right trackpad: camera stick with sensitivity from 0.1 to 10, or disabled.
- Four rear paddles: each can be assigned independently to an XInput-compatible
  gamepad button, or set to Unassigned.
- Gyroscope: camera input can be enabled or disabled, with sensitivity from
  0.1 to 10. When supported, grip touch gates gyro camera input.
- Trackpad haptics: enables or disables the short independent tactile pulse
  sent when either trackpad is pressed.

The right trackpad takes precedence over gyro camera input while touched.
The legacy environment variables `LARP_STEAM_GYRO` and
`LARP_STEAM_GYRO_SENSITIVITY` can still override the gyro settings for a
process.

## Launcher configuration

Open **Settings → Steam Controller**. The simplified page contains only the
front trackpad modes, rear paddle assignments, gyro camera settings, the
trackpad haptics toggle, and the verified SDL3 runtime installer. Ordinary
front buttons and unrelated controller remapping are intentionally not
exposed in this editor; keyboard and mouse bindings remain in
**Settings → Controls**.

### Install SDL3 from the launcher

The Steam Controller page includes an **Install SDL3** action. It uses the
launcher’s verified SDL runtime installer to download the official 64-bit SDL3
archive, verify the extracted `SDL3.dll` and license file by SHA-256, and install them beside
`vodka.exe`. This is the location searched automatically by VODKA; no
environment variable or manual DLL copy is needed. Restart VODKA after
installation so SDL3 can be loaded. The launcher and the command-line runtime
installer both track the official SDL 3.4.22 Windows x64 archive. They pin the
archive SHA-256 and separately verify the SDL3.dll and license file before
installing them beside vodka.exe.
