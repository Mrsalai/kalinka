# GTA VI helpers for VODKA (extras)

Companion scripts for the `fork/adaptive-sharpening` branch. They are not part of the runtime or launcher;
they are the launch and profile helpers used to tune a GTA VI setup (8 GB RTX card, 2560x1440).

Place them in `<vodka>\optimize\` beside the VODKA layout (`vodka.exe` in the parent folder):

```text
<vodka>\
  vodka.exe
  optimize\
    Play-Vodka.ps1
    Set-VodkaProfile.ps1
```

## Play-Vodka.ps1

Launch wrapper. Wires the runtimes (`dlss\`, `streamline\`, `mfg\`, optional `fsr\`) and the portable
`data\`/`cache\` folders, then starts `vodka.exe run` with:

- `LARP_RESOLUTION=2560x1440` (the title's saved output size is not used; VODKA takes resolution at launch)
- `LARP_FRAME_RATE=60` (the title's own cap is 30)
- `LARP_DLSS_PRESET=L` (DLSS 4.5; `''` leaves VODKA's default `K`)
- `LARP_SHARPENING=auto` (this fork; `off` or a number 0..1 also accepted)
- `LARP_DSTORAGE_CACHE_GB=16` (caps the DirectStorage decoded cache)
- `-- -skipToIIS` unless `-ShowIntro`

Logs go to `<vodka>\logs\play.log` and `play.err.log`.

```powershell
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe'
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -Prewarm
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -PrepareOnly
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -Sharpening 0.5
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -Sharpener nis
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -DlssInt8 auto-int8   # needs dlss-int8\
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -SubrenderWorkers 8
.\Play-Vodka.ps1 -GameExe 'D:\Games\GTA6\game_scarlett_master.exe' -DryRun
```

`-GameExe` may be omitted when `LARP_GAME_DIR` points at the folder with `game_scarlett_master.exe`.
`-Console series-x` switches the console profile (Series S is the default).

## Set-VodkaProfile.ps1

Writes a profile into `<data>\7952987A\settings.ini` (`[picture]`), backing up the previous file first.
Unknown lines and other keys are preserved; missing keys are appended to `[picture]`.

| Profile | `upscaler_mode` | Notes |
| --- | --- | --- |
| `Balanced` (default) | `quality` (~1712x960 -> 2560x1440) | best balance on 8 GB |
| `MaxFPS` | `balanced` (~1488x832 -> 2560x1440) | more FPS |
| `Quality` | `ultra quality` (~1968x1104 -> 2560x1440) | sharper, costs ~7-10% FPS on the test machine |

Common keys: `frame_rate=60`, `frame_generator=dlss`, `frame_generation=2x`, `reflex=on`,
`upscaler_sharpening=0.5` (overridden at launch by `LARP_SHARPENING=auto`), `motion_blur=off`,
`depth_of_field=off`, `heat_haze=off`, `ray_reconstruction=off`.

```powershell
.\Set-VodkaProfile.ps1 -Profile Balanced
.\Set-VodkaProfile.ps1 -Profile MaxFPS
.\Set-VodkaProfile.ps1 -Profile Quality
.\Set-VodkaProfile.ps1 -Profile Balanced -KeepMotionBlur -KeepDepthOfField -KeepHeatHaze
.\Set-VodkaProfile.ps1 -Profile Balanced -EnableRayReconstruction   # 8 GB @ 1440p: overflows VRAM in test
.\Set-VodkaProfile.ps1 -Profile Balanced -Show
```

## Notes

- Environment variables win over `settings.ini`; pass `-Sharpening ''` to use the file value.
- `resolution` is not a `settings.ini` key in VODKA 0.8.x: it is given at launch (`LARP_RESOLUTION`).
- `depth_of_field=off` and `heat_haze=off` skip their passes and leave their shaders out of translation
  (a one-time pipeline cache rebuild on first launch after the change).
- Requires Windows PowerShell 5.1+.
