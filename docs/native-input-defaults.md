# Native Keyboard & Mouse: Default Settings and Bindings

Native input feeds keys and mouse buttons into the game's **own** control system, as the keyboard and mouse they are, instead of turning them into a pretend controller. It is a port of [Night6767/NativeKeyboardandMouse](https://github.com/Night6767/NativeKeyboardandMouse) build 22p (`GPL-3.0-or-later`).

It is **off by default**. With it off, input works exactly as before in VODKA: the stand-in pad, `bindings.ini`, the `F10 -> Controls` editor, the native actions bridge and the prompts as VODKA draws them.

---

## Turning It On

Set `LARP_NATIVE_INPUT=1` before `vodka.exe` starts (the launcher does not set it; in a shell, or a `.cmd` beside `vodka.exe`, `set LARP_NATIVE_INPUT=1`). It also needs mouse & keyboard on (`Enabled = 1` in `bindings.ini`, the default; `LARP_MNK=0` turns it off). It is the only variable native input has.

The bindings are `native-bindings.ini` beside the title's `settings.ini` (`<data dir>\<title id>
ative-bindings.ini`). If the file is missing at start, native input writes it from the shipped defaults, [`native-bindings.example.ini`](native-bindings.example.ini). Change it in the `F10` Keys page or by hand. `bindings.ini` is not read for keys while native input is on, but its aim settings (`AimSensitivity`, `InvertY`, `VehicleAutoCenter`) still apply.

The mouse always turns the camera directly (1:1) with VODKA's own mouse look (raw-input thread, sensitivity, `[` / `]`): native input has no emulated stick, so `NativeAim = 0` is ignored while it is on. VODKA's menu and map mouse pointer keeps working in the menus and on the map.

**When it does not install.** Native input is one on/off decision: it is on only when asked for (`native::requested()`) **and** installed. On a title build other than the one it was written for, wrong bytes at `0x41c9310` or in the look function, a bindings file that is empty or cannot be written, or a hook failure, the log gets a warning (`native input: ... not placed`, `no bindings; not placed`, `input update not hooked; off`) and regular mouse & keyboard works as without the flag (including the native actions bridge, which native input replaces while it is on). The `F10` Keys page and the native prompt keys and icons appear only when it is installed.

Movement is always analog (`MoveUp` / `MoveDown` / `MoveLeft` / `MoveRight` drive the left stick). All four `Move*` lines must exist in the file at start.

---

## The `F10` Keys Page

With native input installed, `F10` shows a **Keys** page after **Controls** (VODKA's text menu). Its rows are the lines of `native-bindings.ini`, in the classic PC control groups (General, Movement, Combat, Vehicle general, Cars / bikes / boats, Aircraft, Parachute, Cellphone), the group named at the right of each row.

- **Enter** on a row, then press a key or mouse button: the new key replaces the first one shown. **Esc** cancels, **Delete** unbinds, **F10** closes the menu. The wait gives up after 10 seconds.
- **Space** puts that row's default back (what the file said before the menu first changed it, kept as `native-bindings.ini.default`).
- The last row, **Reset all key bindings**, puts every line back (see [Resetting](#resetting-to-the-defaults)).
- **Esc** always pauses. The **Pause** row is the extra key (**P**); Esc is not shown and cannot be removed.
- The camera menu is the **Minimap** row (Z), held.
- Movement keys and both keys of an `Axis` line cannot be unbound (the row says it needs a key).
- After a change the note says which other rows use the same key ("Also used by: ...").
- The **Controls** page lists only the settings that still apply (aim sensitivity, invert Y, auto-center, prompt style).
- The notes and rows are in English only.

**Changes take effect without a restart.** Native input looks at the file every 15 input updates and reads it again when its time stamp or size changed. That covers changes made by the menu and by hand, including `MousePointing`. Left to a restart: a line for a controller button, an action or an `Axis` that had none when the game started, the `@` anchors, and the four `Move*` lines (all four must exist at start).

With native input installed and `LARP_PROMPTS` showing key caps, the game's button prompts show the bound key. Every key has a prompt icon of its own, so an action moved to a key that no controller button uses still gets the right cap. With native input off, prompts are as VODKA draws them. Use `LARP_PROMPTS=keys` with native input: the added icons exist only in the key cap look. A picture of several directions (a TV's volume) shows the first key of each direction, not the arrows.

---

## One Key per Action

The defaults give each action one key (or one mouse button), following the classic PC layout from the previous game in this series:

- **A line for a named action starts with `none,`** (`INPUT_DIVE = none, Ctrl`). `none` takes the controller button's keys off that action, then the listed keys are added. Without it the action would also answer to every key on its controller button, which gives keyboard doubles (dive on both Ctrl and the cover key).
- **Controller button lines carry one key.** Jump is **Space** only (`A = Space`). Crouch is **Ctrl** only (`B = Ctrl`, and `INPUT_DUCK = Ctrl @ INPUT_JUMP` asks for the on-foot duck by name).
- **Menu lines have no `none`.** `INPUT_FRONTEND_ACCEPT` / `INPUT_CURSOR_ACCEPT` are **LMB**, and `INPUT_FRONTEND_CANCEL` / `INPUT_CURSOR_CANCEL` are **RMB**. Without `none`, a controller's buttons and their keys (Space, Ctrl) still work in menus.
- **Rebinding keeps it that way.** In the menu, a new key for a named action (not a menu one) writes `none, <key>`. A new key for a controller button line replaces its first key and keeps the others.

A few default lines have no `none` because the action has no controller mapping to take keys from, or only adds to one: the wheel lines, `INPUT_RELOAD = R`, `INPUT_ACCURATE_AIM = Mouse3`, `INPUT_PHONE = Mouse3`, `INPUT_DUCK`, and the actions the bindings create a mapping for (`INPUT_VEH_PUSHBIKE_PEDAL`, `INPUT_VEH_PUSHBIKE_SPRINT`).

---

## Default Bindings

These are the defaults of [`native-bindings.example.ini`](native-bindings.example.ini), in the tab's order. "Lines in the file" are the lines a row changes together; the key shown is the first line's.

### General

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Pause (Esc always works too) | P | `Menu` |
| First / Third person | V | `CameraView` |
| Cinematic camera (in camera menu) | R | `INPUT_CINEMATIC_CAM` |
| Focus (on animals) | RMB | `INPUT_FOCUS_CAM`, `INPUT_FOCUS_CAM_HOLD`, `INPUT_INTERACT_LOCKON` |
| Special ability | Caps Lock | `INPUT_SPECIAL_ABILITY` |
| Character selector (hold) | Alt | `INPUT_SHOW_SWITCH_CHARACTER` |
| Radio on foot (hold) | Y | `INPUT_PLAYER_MENU` |
| Radio on / off (on foot) | E | `INPUT_ON_FOOT_RADIO_ON_OFF` |
| Radio volume down (in radio menu) | Q | `INPUT_HUD_QUICK_SELECT_AUDIO_VOLUME_DECREASE` |
| Radio volume up (in radio menu) | E | `INPUT_HUD_QUICK_SELECT_AUDIO_VOLUME_INCREASE` |
| Radio tab left (in radio menu) | Wheel up | `INPUT_HUD_QUICK_SELECT_AUDIO_SELECTION_PREV` |
| Radio tab right (in radio menu) | Wheel down | `INPUT_HUD_QUICK_SELECT_AUDIO_SELECTION_NEXT` |
| Next character (in selector) | Middle mouse | `INPUT_SCRIPT_RB`, `INPUT_SWITCH_CHARACTER` |
| Map | M | `View` |
| Minimap (hold for camera menu) | Z, Down arrow | `DpadDown` |
| Context action / Interact | E | `INPUT_CONTEXT`, `INPUT_LOOT`, `INPUT_LOOT2`, `INPUT_CONTEXT_Y`, `INPUT_INTERACT_LOCKON_Y`, `INPUT_INTERACT_LOCKON_ROB`, `INPUT_SHOP_BUY`, `INPUT_MINIGAME_ACTION` (keypads), `INPUT_SCRIPT_RDOWN` (scene prompts) |
| Menu select | LMB | `INPUT_FRONTEND_ACCEPT`, `INPUT_CURSOR_ACCEPT` |
| Menu back | RMB | `INPUT_FRONTEND_CANCEL`, `INPUT_CURSOR_CANCEL`, `INPUT_GAME_MENU_CANCEL` |
| Menu tab left | Q | `INPUT_FRONTEND_LB`, `INPUT_GAME_MENU_TAB_LEFT`, `INPUT_GAME_MENU_TAB_LEFT_ALT` (shops, wardrobe) |
| Menu tab right | E | `INPUT_FRONTEND_RB`, `INPUT_GAME_MENU_TAB_RIGHT`, `INPUT_GAME_MENU_TAB_RIGHT_ALT` (shops, wardrobe) |
| Scroll menu text | Wheel | (built in) |

### Movement

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Move forward | W | `MoveUp` |
| Move back | S | `MoveDown` |
| Move left | A | `MoveLeft` |
| Move right | D | `MoveRight` |
| Sprint | Shift | `LS` |
| Jump | Space | `A` |
| Enter / Exit vehicle | F | `Y` |
| Crouch / Stealth | Ctrl | `B`, `INPUT_DUCK` |
| Look behind | C | `RS` |
| Dive | Ctrl | `INPUT_DIVE` |

### Combat

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Aim | RMB | `LT` |
| Close aim (sights / optic, while aiming) | MMB; `C` too (`RS`) | `INPUT_ACCURATE_AIM` |
| Take cover | Q | `RB` |
| Throw grenade | G | `INPUT_QUICK_THROW_AIM` |
| Detonate | G | `INPUT_DETONATE` |
| Reload | R | `X`, `INPUT_RELOAD` |
| Attack | R | `INPUT_MELEE_ATTACK_LIGHT`, `INPUT_MELEE_ATTACK`, `INPUT_MELEE_ATTACK_COMBO`, `INPUT_MELEE_GRAPPLE_ATTACK_LIGHT`, `INPUT_MELEE_GRAPPLE_ATTACK`, `INPUT_MELEE_ATTACK_HEAVY`, `INPUT_MELEE_GRAPPLE_ATTACK_HEAVY`, `INPUT_MELEE_GRAPPLE_ATTACK_HOLD_ON` |
| Kick door open | R | `INPUT_MELEE_ATTACK_HOLD_ON` |
| Grab | T | `INPUT_MELEE_GRAPPLE`, `INPUT_MELEE_GRAPPLE_HOLD_ON`, `INPUT_MELEE_GRAPPLE_AUTO_GRAB`, `INPUT_MELEE_GRAPPLE_RELEASE` |
| Block / Dodge | Space | `INPUT_MELEE_BLOCK`, `INPUT_MELEE_COUNTER` |
| Fire weapon | LMB | `RT` |
| Weapon wheel | Tab | `LB` |
| Weapon wheel tab (weapons / items) | E | `INPUT_HUD_QUICK_SELECT_NEXT_WHEEL` |
| Swap items in hands (one in each) | Wheel (not while aiming), Left | `INPUT_ITEM_HAND_SWAP` |
| Switch shoulder | X | `INPUT_SWITCH_SHOULDER` |
| Scope zoom in | Wheel up | `INPUT_SNIPER_ZOOM_IN_SECONDARY` |
| Scope zoom out | Wheel down | `INPUT_SNIPER_ZOOM_OUT_SECONDARY` |
| Flashlight (while aiming) | H | `INPUT_WEAPON_SPECIAL` |
| Tag target (binoculars) | LMB | `INPUT_TAG_TARGET` |

At a door to break open, `R` kicks it and the prompt shows `R`.

While the weapon wheel is held, the mouse points at a slice, and the wheel (or LMB / RMB) cycles the items in it.

In a fist fight, tap R for a light attack and hold it for a heavy one, grab with T and block or dodge with Space. R still reloads, and LMB still fires and throws. Attack is not on LMB, because the game keeps its throw and melee actions on at once: throwing a bottle in a bin kicked the bin instead. Grab is not either: a click grabbed passers-by.

### Vehicle general

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Vehicle settings (hold) | Y | `INPUT_VEH_OPEN_VEHICLE_MENU` |
| Headlights | H | `INPUT_VEH_HEADLIGHT_NEXT` |
| Hook / unhook trailer | T | `INPUT_VEH_TOGGLE_HOOK_ATTACH` |
| Arm up | Shift | `Axis INPUT_VEH_ARTICULATED_ARM_MOVE_UD` |
| Arm down | Ctrl | `Axis INPUT_VEH_ARTICULATED_ARM_MOVE_UD` |
| Claw | LMB | `INPUT_VEH_ARTICULATED_ARM_ATTACHMENT` |

### Cars / bikes / boats

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Accelerate | W | `INPUT_VEH_ACCELERATE`, `INPUT_VEH_CAR_ACCELERATE`, `INPUT_VEH_BOAT_ACCELERATE`, `INPUT_VEH_OAR_DRIVEN_BOAT_ACCELERATE`, `INPUT_VEH_UNDOCK_FROM_ACCELERATE` |
| Brake / Reverse | S | `INPUT_VEH_BRAKE`, `INPUT_VEH_CAR_BRAKE`, `INPUT_VEH_BOAT_BRAKE`, `INPUT_VEH_UNDOCK_FROM_REVERSE` |
| Lean forward | Shift | `Axis INPUT_VEH_MOVE_UD` |
| Lean back | Ctrl | `Axis INPUT_VEH_MOVE_UD` |
| Fire drive-by weapon | LMB | `INPUT_VEH_ATTACK`, `INPUT_VEH_CAR_ATTACK`, `INPUT_VEH_BOAT_ATTACK` |
| Handbrake | Space | `INPUT_VEH_HANDBRAKE`, `INPUT_VEH_HANDBRAKE_ALT` |
| Horn | E | `INPUT_VEH_HORN` |
| Bicycle sprint | Shift | `INPUT_VEH_PUSHBIKE_SPRINT`, `INPUT_VEH_PUSHBIKE_SPRINT_ALT` |
| Bicycle brake | S | `INPUT_VEH_PUSHBIKE_FRONT_BRAKE`, `INPUT_VEH_PUSHBIKE_REAR_BRAKE` |
| Bicycle pedal | W | `INPUT_VEH_PUSHBIKE_PEDAL`, `INPUT_VEH_PUSHBIKE_PEDAL_ALT` |
| Bicycle bunny hop | Space | `INPUT_VEH_PUSHBIKE_JUMP` |
| Bicycle bell | E | `INPUT_VEH_PUSHBIKE_BELL` |

### Aircraft

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Throttle up | W | `INPUT_VEH_FLY_THROTTLE_UP`, `INPUT_VEH_PLANE_THROTTLE_UP` |
| Throttle down | S | `INPUT_VEH_FLY_THROTTLE_DOWN`, `INPUT_VEH_PLANE_THROTTLE_DOWN` |
| Yaw left | A | `INPUT_VEH_FLY_YAW_LEFT`, `INPUT_VEH_PLANE_YAW_LEFT` |
| Yaw right | D | `INPUT_VEH_FLY_YAW_RIGHT`, `INPUT_VEH_PLANE_YAW_RIGHT` |
| Roll left | Numpad 4 | `Axis INPUT_VEH_FLY_ROLL_LR` and the other five roll axes (`FLY_`/`PLANE_` × `LR`/`LEFT_ONLY`/`RIGHT_ONLY`) |
| Roll right | Numpad 6 | as above |
| Pitch forward (nose down) | Numpad 8 | `Axis INPUT_VEH_FLY_PITCH_UD` and the other five pitch axes (`FLY_`/`PLANE_` × `UD`/`UP_ONLY`/`DOWN_ONLY`) |
| Pitch back (nose up) | Numpad 5 | as above |
| Fire | LMB | `INPUT_VEH_FLY_ATTACK`, `INPUT_VEH_PLANE_ATTACK` |

The numpad keys need Num Lock on.

### Parachute

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Open parachute | LMB / F | `INPUT_PARACHUTE_DEPLOY` |
| Detach | F | `INPUT_PARACHUTE_DETACH` |
| Brake left | Q | `INPUT_PARACHUTE_BRAKE_LEFT` |
| Brake right | E | `INPUT_PARACHUTE_BRAKE_RIGHT` |
| Smoke | X | `INPUT_PARACHUTE_SMOKE` |

### Cellphone

| Row in the tab | Default | Lines in the file |
|---|---|---|
| Use phone | MMB (`Mouse3`) | `INPUT_PHONE` |
| Hang up / refuse call (not while aiming) | RMB | `INPUT_PHONE_NOTIFICATION_REJECT` |
| Phone up | Up arrow | `DpadUp` |
| Phone down / TV volume down | Down arrow | `INPUT_GAME_MENU_DOWN` |
| Phone left | Left arrow | `DpadLeft` |
| Phone right | Right arrow | `DpadRight` |

With the phone open the mouse wheel steps left / right through it (`INPUT_GAME_MENU_LEFT`, `INPUT_GAME_MENU_RIGHT`; no row in the tab).

Menu back (RMB) closes the phone; Ctrl (a controller's B) still does.

### Minigames (not in the tab)

The `INPUT_0x...` lines (named by hash) have no row in the tab; edit them by hand. See [Minigames](#minigames) below.

```ini
MousePointing = INPUT_0xBD2044F6, INPUT_0x1AAAE62A, INPUT_LOCKPICK_SINGLE_STICK_LR, INPUT_LOCKPICK_SINGLE_STICK_UD
Axis INPUT_0xBD2044F6 = Right, Left
Axis INPUT_0x1AAAE62A = Down, Up
```

The two `Axis` lines put the hotwire's right ring on the arrow keys (the left ring is WASD); the mouse counts when no arrow is held.

---

## Minigames

Actions that read the right stick in a minigame get the mouse through a built-in table, [`apps/larp/src/native_mouse_axes.tsv`](../apps/larp/src/native_mouse_axes.tsv) (the lock pick, script and rotate rows' action list and the position / delta split are from larpcity/larp#2092, by nicolasferreiraxn). While the game has one of them active, the camera does not turn.

| Input | Axis | Mode |
|---|---|---|
| `INPUT_LOCKPICK_RIGHT_LR` / `_UD` | X / Y | position |
| `INPUT_LOCKPICK_SINGLE_STICK_LR` / `_UD` | X / Y | position |
| `INPUT_SCRIPT_RIGHT_AXIS_X` / `_Y` | X / Y | delta |
| `INPUT_MINIGAME_ROTATE_RIGHT_STICK_X` / `_Y` | X / Y | delta |
| `INPUT_MINIGAME_FISHING_RIGHT_AXIS_X` / `_Y` / `_DOWN_ONLY` | X / Y | reel |
| `INPUT_GAME_MENU_RIGHT_AXIS_Y` (a book's text) | Y | scroll |
| `INPUT_SHOP_MENU_STICK_LEFT` (marks a shop's mirror, the barber's) | X / Y | turn |
| `INPUT_MINIGAME_TOPDOWN_AIM_LR` / `_UD` (the arcade shooter) | X / Y | aim |
| The seven `INPUT_MINIGAME_POOL_*` actions | X / Y | pool |

- **Position mode:** the mouse sets the stick's position and it stays there when the mouse stops (accumulated, unit circle). The hotwire ring's two actions (`INPUT_0xBD2044F6` / `INPUT_0x1AAAE62A`) are not in the table; the example ini lists them in its `MousePointing` line.
- **Turn mode:** the barber's mirror. The mouse's speed is the right stick, so moving it turns the head left / right and up / down. Hold the left mouse to zoom in and the right mouse to zoom out (the triggers). The right mouse is not back on this screen; Ctrl (the B button's key) is.
- **Reel mode:** fishing. Position mode, but only while the aim button (right mouse) is held: roll the mouse in circles to wind the line in. The camera stands still meanwhile.
- **Delta mode:** the mouse's motion of each frame is the stick, so it returns to rest when the mouse stops.
- **`MousePointing = INPUT_<name>, ...`** in the ini is an optional, additive override: it adds actions in position mode (a name or `INPUT_0x<hash>`). An action already in the table keeps the table's mode. It reloads live.

### Pool (billiards)

Any of the seven `INPUT_MINIGAME_POOL_*` actions in the table marks the table's game. While it runs and the aim button (right mouse) is held:

- **Aim:** the mouse's X turns the aim, as far as the mouse goes (`AIM_PER_COUNT` in `native_pool.rs`), and up to `AIM_FAST_GAIN` times as far when it goes quickly. The title turns it by rate, so the right stick is held until the turn is made; it stops with the mouse, and a move the other way drops what is left.
- **Cue tip:** hold Space (or the spin key, Y, F by default) and the mouse sets the tip, a held position in the unit disc, on the left stick the placement actions read. Space places the ball outside the aim and sets the tip inside it (only one hears a press).
- **Table camera (from above):** the RS key (C by default, the `RS` line) at the table and for a few seconds after, not right mouse: the camera is the focus action (`INPUT_FOCUS_CAM`), which is on right mouse elsewhere, and right mouse is the aim at the table.
- **Placing the ball:** WASD (the `Move*` keys) move it in straight lines (they do not walk while the ball is placed: the place action's key, Space by default, goes in and out of it); `INPUT_MINIGAME_POOL_REPOSITION_CUE_BALL_LR` / `_UD` and `INPUT_MINIGAME_POOL_SHOOT_UD` each have an axis source of their own (an `Axis` line overrides the keys; the stroke defaults to S back, W forward).
- **Aim lock:** with the left mouse held the mouse's X never turns the aim. With no click the mouse only aims; there is no stroke without a click.
- **Power, hold:** left mouse held: the left stick's Y swings back and to the centre by itself, `SWING_SECS` (1 s) each way, and the power meter follows it; letting go pushes the stick full forward, the shot at that power.
- **Manual stroke:** left mouse held and the mouse moved `MANUAL_BACK` counts (40) up or down: the mouse takes the stick over from where the swing had it, as a held position. Pulling back adds power (`STROKE_RANGE` counts for the full travel), pushing forward takes it off (`STROKE_FORWARD_GAIN` times as fast), and a push through the centre faster than `STROKE_SHOT_RATE` counts a second is the shot. A slower push, or letting go of the left mouse, is no shot.
- The left mouse button is not an accept button during the aim.

### Mini golf

A round is recognised by the actions it turns on (`golf_on` in `native_input.rs`): `INPUT_SPORTS_LEFT_AXIS_X` / `_Y`, `INPUT_GAME_MENU_RS` and `INPUT_MINIGAME_QUIT`, without the right stick's sports action. While the aim button (right mouse) grips the putter:

- **Aim:** the mouse aims as it does in play; with the left mouse held it does not turn the aim.
- **Power:** left mouse held, the power climbs and falls by itself; letting go always strikes at the current value, and so does a fast push of the mouse forward.
- **No manual backswing:** unlike the pool cue, the putter does not follow the stick, on a controller either: the left stick only tells the title when to strike. So pulling the mouse back does nothing useful here.
- **Hole camera:** the RS key (C by default), not right mouse, as the pool table's camera.

### Home gym

The bench press, pull-ups, squats, deadlifts and kettlebell. A controller holds both triggers: pulled all the way the weight rises, let almost off it comes down, in between it stays. With native input, while a set is up:

- **Right mouse** holds the set (both triggers); letting go ends it, as letting go of both triggers does.
- **Where the mouse was when right mouse was pressed is the anchor.** The mouse above it is full force (the weight rises), below it the weight comes down; held still it stays on its side. The game decides what up and down do for each piece (the bench unracks on the first lift).
- **Below the anchor is a trigger's travel.** The first half of the way down lowers the weight under control; further down the triggers ease off, and at the bottom (120 counts) they are let go: the weight drops on the player and costs stamina, as when a controller lets both triggers go. A slammed mouse drops it; a slow, short move lowers it.
- The mouse counts past the anchor stop at 120 either way (`Tuning::reach` in `native_gym.rs`), so crossing back is always a short move.
- An upright pink meter right of the player, in the style of the game's own meters, shows the mouse's place: the thin line across its middle is the anchor, the fill goes up from it while lifting and down while lowering.
- **Left mouse is the tap** (a controller's A, E on the keyboard): spammed on the bike and treadmill to keep the meter in its zone, and the push harder on the weights, so a set plays one-handed on the mouse. E still works. It is pressed as the virtual pad's A only while a set is up, not bound to the action: the game uses the same action for every scene's A button, and a binding put the left mouse on all of their prompts. During a set the left mouse reaches nothing else. The depth reaches the game as the virtual pad's analog triggers, since the game reads native input's mouse-button sources as all or nothing.

---

## Camera View Key, Minimap and the Camera Menu

`CameraView = V` is read by native input itself, not by a game action:

- **A short press** of V in play switches between third and first person, on foot and in vehicles, returning to the third-person view that was left. If the `F10` first-person option is on, the press turns it off, back to a third-person view. When the view leaves first person, the camera keeps facing the way the player looked.
- **Z** is the controller's D-pad down (`DpadDown = Z, Down`): a tap shows the minimap, holding it opens the game's own camera menu, as on a controller. The Down arrow does the same. The phone's down and a TV's volume down have their own line (`INPUT_GAME_MENU_DOWN = none, Down`), so they show the arrow, not Z.

---

## Menus

- **Menu tabs on Q / E.** While a menu is up, every control on the LB / RB buttons follows the keys of `INPUT_FRONTEND_LB` / `INPUT_FRONTEND_RB` (Q / E), not the buttons' play keys (Tab / Q). So a menu never hears one key as both tabs. A controller keeps LB / RB. The tabs of a shop's menus and of the wardrobe change only at a controller's own buttons, so there the keys of `INPUT_GAME_MENU_TAB_LEFT` / `_RIGHT` are sent as LB / RB presses. The radio menu is the exception: its tabs are on the mouse wheel, and Q / E are its volume.
- **Close aim.** While aiming on foot, the keys of `INPUT_ACCURATE_AIM` (middle mouse) and of `RS` (`C`) are sent as a controller's right stick click: a press zooms to the sights or optic and it stays. From a key the zoom started and dropped at once. Middle mouse is the phone only when not aiming.
- **The horn.** In a vehicle, the keys of `INPUT_VEH_HORN` (`E`) are sent as a controller's left stick click, so the horn sounds for as long as the key is held. From a key it gave only a short honk.
- **Scissor lifts.** A lift's raise / lower is the bike lean (`INPUT_VEH_MOVE_UD`), which the game reads from a controller's left stick only. While the lean is on with no throttle (a lift, not a bike or a car), `W` / `S` raise and lower it, as its prompt says, besides the lean keys. `Ctrl` is a controller's `B` there, which gets off the lift.
- **Mouse buttons click.** While one of the game's menus is up, the mouse buttons stop pressing the controller buttons they are bound to (`RT = Mouse1`, `LT = Mouse2`) on the game's plain mappings; LMB / RMB act as menu select / back through their own lines.
- **Wheel.** In the game's menus the wheel is the right stick up / down, so it scrolls what a controller's right stick scrolls there (a brief's transcript, for one); menu lists do not step with the wheel. On the world map it zooms, as without native input.

---

## Resetting to the Defaults

The first time the menu changes `native-bindings.ini`, it saves the file as it was beside it as **`native-bindings.ini.default`**. That copy is what resets go back to:

- **Space** on a row rewrites that row's lines with their values from `.default`.
- **Reset all** (then **Yes**) replaces `native-bindings.ini` with `.default`.

The menu never changes `.default` once it exists. If no `.default` exists yet, there is nothing to reset to. Hand edits made before the menu's first change become part of `.default`. To make the current file the new defaults, delete `.default`; the next menu change saves a new one.

---

## Editing `native-bindings.ini` by Hand

The file can be edited while the game runs; it is read again within a moment (see the restart exceptions above). `#` or `;` starts a comment (the menu keeps a line's comment when it rewrites the line). Names are not case-sensitive.

| Line | Meaning |
|---|---|
| `<button> = <key>, <key>, …` | Controller button lines: `A`, `B`, `X`, `Y`, `LB`, `RB`, `LT`, `RT`, `LS`, `RS`, `Menu`, `View`, `DpadUp`, `DpadDown`, `DpadLeft`, `DpadRight`. Every action on that button answers to these keys. |
| `MoveUp` / `MoveDown` / `MoveLeft` / `MoveRight` `= <key>` | The left stick, analog (first key of each; all four must exist at start). |
| `INPUT_<NAME> = none, <key>, …` | Keys for one action by its name. `none` takes the button's keys off it first. `INPUT_0x<hash>` names an action by hash. |
| `INPUT_<NAME> = <key> @ INPUT_<OTHER>` | Creates a mapping for an action the game has none for, owned by `INPUT_<OTHER>`'s context. |
| `Axis INPUT_<NAME> = <plus key>, <minus key>` | Gives that action's stick axis its own keys (plus = right / down). |
| `CameraView = <key>` | The camera view key (above). |
| `MousePointing = INPUT_<NAME>, …` | Extra actions where the mouse holds a stick position (see [Minigames](#minigames)). |

**Key names:** letters `A`–`Z`, digits `0`–`9`, `Space`, `Shift`, `Ctrl`, `Alt`, `Tab`, `Enter`, `Esc`, `Backspace`, `Up`, `Down`, `Left`, `Right`, `Numpad0`–`Numpad9`, `Mouse1` (left), `Mouse2` (right), `Mouse3` (middle), `Mouse4`, `Mouse5`, `WheelUp`, `WheelDown`, or any virtual-key code as `0x..` (for example `0x14` Caps Lock, `0xBE` period). `Shift`, `Ctrl` and `Alt` mean either side, on button, `Axis`, `Move*` and `CameraView` lines alike.

The game's `play.log` lists each action name it found and bound. While native input is on, the keyboard's stand-in pad (`bindings.ini`'s key-to-button mapping) is off, so a key never presses both itself and a pad button.
