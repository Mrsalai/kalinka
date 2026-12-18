# VODKA Manual-6 Gearbox, Gauge & DualSense/G29 MVP

This contribution adds an optional, in-memory **Manual-6 gearbox**, a lightweight **Vice City Pink & Sand tachometer/speedometer overlay**, live **F10 → Controls** tuning, and **Logitech G29 + DualSense (SDL)** support for simultaneous wheel-and-controller play.

> **Important note on VODKA's `mods/` folder:**  
> VODKA's `mods` directory loads standalone `.dll`/`.asi` plugins. Because this feature integrates directly with `larp-hle` (gearbox hook, GameInput/SDL, F10 settings menu) and `larp-gpu`/`apps/larp`, it is delivered as:
> 1. A **Git source contribution / `.patch` file** (`vodka-manual-gearbox-mvp.patch`) for upstream integration.
> 2. A **ready-to-use G29 companion package** (`g29-shifter-bridge.py`, exact working `manual-gearbox.ini`, `x360ce.PadSettings.xml`, and `install-g29-setup.bat`).

---

## What Changed

### 1. Manual-6 Gearbox & Driving Logic (`crates/larp-hle/src/manual_gearbox/`)
- **Three live-cyclable modes** (via G29 Red Enter button `24` → `Numpad 9` / `0x69`, or F10 → Controls):
  - **Manual H-Pattern** (`1`–`6` + dedicated `R` gate)
  - **Manual Sequential** (paddle shifts with `R ↔ N ↔ 1 ↔ … ↔ top`)
  - **Automatic** (with optional `D`/`R` selector via paddles or gates 3/4)
- **Per-car gear cap (`Box_::top()`) & true engaged-gear display (`traced_display_gear()`):**
  - Respects each vehicle's real gear count and active `highest` limit `(gears - 1).min(highest.max(first))`.
  - Traces GTA's actual engaged gear index on the gauge; only shows `N` (`0`) during intentional Neutral.
- **Over-rev ("money shift") protection:** Refuses downshifts that would land above `1.15×` redline.
- **Neutral & Stop-and-Go logic:**
  - **Neutral (`neutral_behavior = true`):** In Manual H-pattern with no gate held (or Manual Sequential between `R` and `1`), disconnects wheel torque (`DRIVE_STATE = 3`, `DRIVE_NONE`) at the end of the gearbox update and restores the vehicle's own saved drive state on the next update entry.
  - **Stop-and-Go (`stop_and_go = false` by default):** Enforces dedicated Reverse (`R`). When off, pressing `LT` in `D` or `1`–`6` only brakes (never auto-reverses from a stop); in `R`, `RT` drives backward and `LT` brakes. When toggled `on`, restores stock GTA brake-to-reverse behavior.
- **Instant startup lock-on (`FINDER::see()` fix):**
  - Lowered latch threshold (`NEEDED` `20` → `8`), increased matching throttle scores (`+4` part/full throttle, `+2` idle), prevented score resets while the game's smoothed throttle ramps up during launch, and cleared `FINDER` inside `reset_vehicle_session`. Both **Neutral** and **Stop-and-Go** now engage immediately upon entering a car instead of waiting 1–2 seconds.
- **Multi-car re-entry stuck-torque fix (`DRIVE_SAVED`):**
  - Converted `DRIVE_SAVED` from a single `Option<(u64, i32)>` to a capped `Vec<(u64, i32)>` (up to 16 vehicles), never saving `DRIVE_NONE` (`3`), and resetting session state on vehicle exit so re-entering the same car never permanently loses torque.

### 2. Minimalist Tachometer & Speedometer (`gauge.rs`)
- Transparent, borderless Win32 layered overlay (no box fill) aligned in the bottom-right corner above the game window.
- **Vice City Pink & Sand palette:**
  - Speed & unit (`km/h` / `mph`): warm **Sand** (`#EAC280` / `[234, 194, 128]`), flush-left to the RPM bar (`bar_x0`), unit tucked `+2px` beside speed on the same baseline.
  - Gear indicator: **Vice City Pink** (`#FF6EC7` / `[255, 110, 199]`), flush-right to the RPM bar (`bar_x1`); **Amber** in `R`; **Coral** near redline or on refused shift.
  - RPM bar: **Ocean Blue** (`#48CAE4`) into **Amber** / **Coral**.
- Exact glyph-ink alignment via `mask_ink_bounds()` with 2× supersampling.
- Live **km/h ↔ mph** toggle saved as `gauge_mph` in `manual-gearbox.ini`.

### 3. F10 Menu Changes (`crates/larp-hle/src/settings/menu.rs`, `settings.rs`)
Added live controls under **F10 → Controls**:
- **Manual gearbox** enable/disable toggle
- **Mode** (`H-pattern` / `Sequential`)
- **Stop & go** (`on` / `off`)
- **Neutral behavior** (`on` / `off`)
- **Gauge** (`on` / `off`) and **Speed unit** (`km/h` / `mph`)
- **Steering & deadzone tuning** (`ps_deadzone`, `wheel_anti_deadzone`, `wheel_curve`)
- **Interactive key/button binding capture** (`Delete` clears a binding)

### 4. DualSense (SDL + HID) & Logitech G29 Controller Remaps
- **Why SDL is required:** To use both a **DualSense** and a **Logitech G29 (via x360ce)** simultaneously, the PlayStation controller must be set to **SDL** in the VODKA launcher.
- **`sdl.rs` + `gameinput.rs`:**
  - Removed SDL button `20` (touchpad click) from `VIEW` so clicking the touchpad no longer opens the map.
  - Added PlayStation-only `PS_GUIDE_HELD` (button `5`, PS button) → `menu::TOGGLE` (`F10` menu).
  - Added PlayStation-only `PS_TOUCHPAD_HELD` (button `20`, touchpad click) → `menu::FIRST_PERSON` (`F7` first-person toggle).
- **`playstation.rs` (native HID parity):** Mirrors the same PS button (`F10`) and touchpad click (`F7`) mappings for users on native HID.
- **`g29-shifter-bridge.py`:** Reads the Logitech G29 in shared HID mode (does not conflict with G HUB or x360ce) and sends exact keyboard inputs:
  - Shifter gates `1`–`6` (HID buttons `13`–`18`) → `Numpad 1`–`6` (`0x61`–`0x66`)
  - Reverse gate (HID button `19`) → `Numpad 0` (`0x60`)
  - Right / Left paddles (HID buttons `5` / `6`) → `Numpad 7` / `8` (`0x67` / `0x68`)
  - Clutch pedal (`Y` axis `0x31`, hysteresis `170`/`195`) → `Numpad .` (`0x6e`)
  - Red Dial Enter (HID button `24`) → `Numpad 9` (`0x69`) — cycles H-pattern → Sequential → Auto
  - **Share button (HID button `9`) → `F7` (`0x76`)** — first-person toggle (unbound from x360ce)

---

## Performance Impact (CPU & RAM)
There is **no meaningful CPU or RAM cost**:
- **Gearbox hook:** Runs in-place inside the title's existing gearbox update using lock-free atomics and a tiny stack/vector guard (up to 16 cached `DRIVE_SAVED` entries, ~256 bytes). No allocations or per-frame polling threads.
- **Gauge overlay:** A single tiny `124×32` (`248×64` 2×-supersampled) GDI layered window (~64 KB pixel buffer) that **only redraws when state changes** and is capped at ~30 Hz (`33 ms`). Sleeps when hidden or unfocused.
- **G29 bridge:** Pure Win32 overlapped HID `ReadFile` (blocks in the kernel while idle, ~0% CPU) and sends `SendInput` only on button/pedal edge transitions.

---

## Personal Tuning & Working Settings (`config/`)
These settings are tuned specifically for a **Logitech G29 + G HUB** paired with a **DualSense on SDL** and **x360ce** emulating the G29 as Xbox 360 Controller 1:

- **`config/manual-gearbox.ini`:** `enabled = true`, `start_manual = true`, `stop_and_go = false`, `neutral_behavior = true`, `gauge_enabled = true`, `mode = h-pattern`, `ps_deadzone = 0.40`, `wheel_anti_deadzone = 0.08`, `wheel_curve = 0.58`, plus the Numpad key bindings listed above.
- **`config/x360ce.PadSettings.xml`:** G29 button `9` (Share) is unbound so it cleanly drives `F7` via the bridge; `<ButtonBack>` is moved to button `25` (PS) and `<ButtonGuide>` is removed. Steering wheel range `540°`, spring strength `70`, centre `60`, damping `20`.

*(Personal choice note: If you don't use a G29 or prefer different bindings, everything in `manual-gearbox.ini` can be rebound live in **F10 → Controls**.)*

---

## Quick Installation (G29 + DualSense)
1. Install **Logitech G HUB** and **Python 3** (if running the G29 shifter bridge).
2. Download and extract **x360ce** separately (not bundled here).
3. Run **`install-g29-setup.bat`** to copy `g29-shifter-bridge.py`, `start-g29-bridge.bat`, `config/manual-gearbox.ini`, and optionally `config/x360ce.PadSettings.xml`.
4. In **VODKA Launcher → Settings → Controls → PlayStation input**, select **SDL** (required for G29 + DualSense together) and restart VODKA.
5. Keep **Num Lock ON** while driving, start **x360ce**, and launch **`start-g29-bridge.bat`**.

## Applying the Source Patch
From a clean checkout of VODKA at the base commit:
```bash
git apply vodka-manual-gearbox-mvp.patch
cargo build --release -p larp --bin vodka
```
