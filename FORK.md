# Fork notes: adaptive sharpening (`LARP_SHARPENING=auto`) + GTA VI helpers

Non-official fork of [skuza-oss/vodka](https://github.com/skuza-oss/vodka), based on **v0.8.1**
(tag `da4549a`, 19 Dec 2026), licensed under **GPL-3.0-or-later** like upstream.

## Branches

- `main` — upstream v0.8.1, untouched.
- `fork/adaptive-sharpening` — one small runtime change, this file and `extras/gta6-optimize/`.

## Runtime change: adaptive sharpening

`LARP_SHARPENING=auto` makes the DLSS sharpening strength follow the upscaler scale instead of a fixed
number. Lower upscaler modes (used on weaker GPUs) get stronger sharpening; native DLAA stays subtle.

`strength = clamp(0.15 + (1 - scale) * 1.05, 0.15, 0.85)`

| Upscaler mode | scale | RCAS strength |
| --- | --- | --- |
| `native` (DLAA) | 1.00 | 0.15 |
| `ultra quality` | 0.77 | 0.39 |
| `quality` | 0.667 | 0.50 |
| `balanced` | 0.58 | 0.59 |
| `performance` | 0.50 | 0.68 |
| `ultra performance` | 0.333 | 0.85 |

Implementation (`crates/larp-hle/src/settings.rs`):

- `SHARP_SCALE` (f32 bits, default 2/3) tracks the last `Target::UpscalerScale` value;
  `AUTO_SHARPEN` records whether `auto` is active.
- `parse_sharpening_env()` accepts `off`, a number 0..1, or `auto` (`-1.0` sentinel);
  `LARP_SHARPENING` is the only way to select `auto` — `settings.ini` choices and the F10 menu are
  unchanged (`upscaler_sharpening` keeps `off`, `0.1`..`1`, default 0.2).
- `Opt::raw_written()` returns the value as given (the `-1` sentinel included) and is used by `load()` when
  applying options; `Opt::written()` reports the derived strength, so logs, overlays and menus show the
  real value at the current scale.
- `ours()` handles `Target::Sharpening` (auto -> derived strength) and recomputes the strength when
  `Target::UpscalerScale` changes live while `auto` is active.
- Unit test `auto_sharpening_follows_upscaler_scale` covers the curve, the parser and `written()`.

No change to defaults, `settings.ini` syntax, shader translation or pipeline cache identity. With
`upscaler_mode=quality` the derived value is 0.50, i.e. identical to the fixed 0.5 used before, so there is
no FPS change at that mode; the gain is sharper output in the lower modes.

## Helper scripts (`extras/gta6-optimize/`)

- `Play-Vodka.ps1` — launch wrapper (runtimes, portable data/cache, `LARP_RESOLUTION=2560x1440`,
  `LARP_DLSS_PRESET=L`, `LARP_SHARPENING=auto`, DirectStorage cache cap, `-skipToIIS`, logs).
- `Set-VodkaProfile.ps1` — writes `Balanced` / `MaxFPS` / `Quality` profiles into `settings.ini`.
- `README.md` — usage.

Recommended profile used on the test machine (2560x1440, 8 GB RTX 3070):

```ini
[picture]
frame_rate = 60
upscaler = dlss
upscaler_mode = quality
frame_generator = dlss
frame_generation = 2x
reflex = on
upscaler_sharpening = 0.5
motion_blur = off
ray_reconstruction = off
depth_of_field = off
heat_haze = off
```

`Play-Vodka.ps1` overrides `upscaler_sharpening` with `LARP_SHARPENING=auto` (0.50 at Quality).

## Verification

Test machine: RTX 3070 8 GB, i7-7800X (6C/12T), 32 GB RAM, Windows 10 19045, NVIDIA 621.47,
2560x1440, DLSS preset L, DLSS FG 2x + Reflex.

- `upscaler_mode=quality` + `LARP_SHARPENING=auto`:
  `sharpen: AMD RCAS on the upscaled picture; ... size=2560x1440 ... strength=0.49999997`;
  `DLSS: feature made render=1712x960 output=2560x1440 perf_quality=2 preset="L" flags=0x4b ray_reconstruction=false`.
- `upscaler_mode=balanced` + `LARP_SHARPENING=auto`:
  `sharpen: ... strength=0.59100002`; `DLSS: feature made render=1488x832 output=2560x1440 ... preset="L"`.
- `settings ... fixed by the environment: ... upscaler_sharpening=auto (LARP_SHARPENING)`.

Observations from the same tuning session (not part of the branch):

- `ray_reconstruction=on` on 8 GB at 1440p DLSS Quality overflowed VRAM (`config_fit=over`,
  `est_gb=7.25 budget_gb=6.85`, "VRAM FULL (6.6/6.8 GB)"), ~24 vs ~30 fps -> kept off.
- `upscaler_mode=ultra quality` (render 1968x1104): avg 28.7 vs 30.2 fps -> kept `quality`.
- `LARP_DLSS_INT8=auto-int8` (dlssg_sm86 package) loaded (`frame_generation=true`) but gave no gain on the
  CPU-bound machine and slightly more VRAM -> left off.
- `LARP_SUBRENDER_WORKERS=8` vs auto (6): no measurable gain -> left auto.
- `depth_of_field=off`, `heat_haze=off`: background stays in focus, no heat shimmer; the passes are skipped
  and their shaders are left out of translation (`shader_cache: screen effects left out ...`), with a
  one-time pipeline cache rebuild (~33k queued, ~45 s) on the first launch after the change.

Not tested: AMD Radeon, Linux/Wine/Proton, other GPUs/drivers, F10 interaction while `LARP_SHARPENING=auto`
is set (the menu and `settings.ini` are unchanged; the environment value wins and is reported by `written()`).

## Build (Windows x64)

Requirements: Rust 1.98.1 (`rust-toolchain.toml`), MSVC Build Tools 2022 + Windows SDK, DXC (Windows Kits).

```bat
call "...\BuildTools\VC\Auxiliary\Build\vcvars64.bat"
cd /d <repo>
set DXC=C:\Program Files (x86)\Windows Kits\10\bin\<ver>\x64\dxc.exe
set RUSTFLAGS=-C target-cpu=x86-64-v3
set CARGO_PROFILE_RELEASE_LTO=fat
set CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
set VODKA_BUILD_ID=<commit12>-<yyyyMMddHHmmss>
cargo build --release --locked -p larp --target x86_64-pc-windows-msvc
```

Test-machine build of this branch: build id `da4549a76632-20261219213000`, 35,995,648 bytes, SHA-256
`DA2DE97056381BB1...` (attachment of the `v0.8.1-adaptive.1` pre-release on this fork).

## License

GPL-3.0-or-later, same as upstream. Upstream copyright and contributors remain; the additions in this
branch are provided under the same license.

## AI Disclosure

- Implementation: DeepSeek V4.1 Flash 1214 via OpenCode
