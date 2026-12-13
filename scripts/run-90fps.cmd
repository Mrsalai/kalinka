@echo off
setlocal DisableDelayedExpansion
if "%~3"=="" goto usage
if not "%~8"=="" goto usage
if not "%~5"=="" if /i not "%~5"=="on" if /i not "%~5"=="boost" goto usage
set "compare="
if /i "%~1"=="4k-control" set "compare=control"
if /i "%~1"=="4k-test" set "compare=test"
set "switches=RT_PARALLEL RT_BATCH_COPIES DLSS_TRANSPARENCY RR_SYNC THIN_LARGEST_FIRST MIP_HEAP_INDEX DLSS_MOTION_GUARD"
set "only=all"
if not "%~7"=="" (
    if not "%compare%"=="test" goto usage
    set "only="
    for %%K in (%switches% MIP_BIAS PRESENT_LIMIT) do if /i "%~7"=="%%K" set "only=%%K"
    if not defined only goto usage
)
set "LARP_FRAME_RATE=90"
if defined compare (
    if "%~4"=="" goto usage
    set "LARP_FRAME_RATE="
    for %%R in (60 90 120 144) do if "%~6"=="%%R" set "LARP_FRAME_RATE=%%R"
    if "%~6"=="" set "LARP_FRAME_RATE=120"
    if not defined LARP_FRAME_RATE goto usage
) else (
    if /i not "%~1"=="baseline" if /i not "%~1"=="tuned" goto usage
    if not "%~6"=="" if /i not "%~6"=="drs" goto usage
)
set "fg=default"
if not "%~4"=="" (
    set "fg="
    for %%M in (off 2x 3x 4x dynamic) do if /i "%~4"=="%%M" set "fg=%%M"
    if not defined fg goto usage
)
if "%only%"=="PRESENT_LIMIT" if not "%fg%"=="off" (
    echo PRESENT_LIMIT needs standalone Reflex. Select off for frame generation.
    exit /b 2
)
if exist "%~2\" goto usage
if exist "%~3\" goto usage
if not exist "%~2" goto usage
if not exist "%~3" goto usage
set "LARP_DLSS_CAMERA_CUTS=0"
set "LARP_RT=hardware"
set "LARP_FRAME_GENERATION=0"
if not "%~4"=="" (
    set "LARP_FRAME_GENERATOR=dlss"
    set "LARP_UPSCALER=dlss"
    set "LARP_UPSCALER_SCALE=0.666666667"
    set "LARP_FRAME_WARP=off"
    set "LARP_FRAME_WARP_WITH_FG=0"
)
for %%K in (OPTIMIZE UI DYNAMIC TARGET_FPS DRS_FPS) do set "LARP_DLSSG_%%K="
if not "%fg%"=="off" if not "%fg%"=="default" set "LARP_FRAME_GENERATION=%fg%"
if /i "%~6"=="drs" (
    if "%fg%"=="off" goto usage
    if "%fg%"=="default" goto usage
    set "LARP_DLSSG_DRS_FPS=90"
)
if "%fg%"=="dynamic" (
    set "LARP_FRAME_GENERATION=2x"
    set "LARP_DLSSG_DYNAMIC=1"
)
set "LARP_XESS_FG=0"
set "LARP_DLSS_INT8_FG=0"
set "LARP_MFG_UNLOCKER="
set "LARP_ONE_QUEUE="
set "LARP_COALESCE_SENDS="
set "LARP_KEPT_MIPS_MB="
set "LARP_VSYNC=0"
set "LARP_REFLEX=on"
if /i "%~5"=="boost" set "LARP_REFLEX=boost"
set "LARP_GPU_TIMING="
set "LARP_FRAME_BENCH=1"
set "LARP_LOG=info"
set "LARP_DEFER_LISTS=1"
set "LARP_SEND_AS_PREPARED=1"
for %%K in (THIN_THREADS SMOOTH_FRAME_PACING REFLEX_PACING PRESENT_LIMIT KEEP_GRAPHICS_PIPELINES DSTORAGE_PREFETCH KEPT_MIPS_AUTO_GB EARLY_SENDS_SIGNAL SUBMIT_AHEAD SUBMIT_AHEAD_SEND_AS_PREPARED) do set "LARP_%%K="
if /i not "%~1"=="baseline" (
    set "LARP_DLSS_CAMERA_CUTS=1"
    if not "%fg%"=="off" if not "%fg%"=="default" (
        set "LARP_DLSSG_OPTIMIZE=1"
        set "LARP_DLSSG_UI=1"
    )
    set "LARP_SMOOTH_FRAME_PACING=1"
    set "LARP_REFLEX_PACING=1"
    set "LARP_PRESENT_LIMIT=auto"
    set "LARP_DSTORAGE_PREFETCH=1"
    set "LARP_KEPT_MIPS_AUTO_GB=2"
)
if defined compare (
    set "LARP_RESOLUTION=3840x2160"
    set "LARP_RR=on"
    for %%K in (NO_TEARING RT_FAST_TRACE RR_PRESET RR_GBUFFER RR_HIT RR_CAMERA RR_TRANSLATION DLSS_PRESET DLSS_JITTER DLSS_INT8 THIN_CORES) do set "LARP_%%K="
    set "DARNER_RR_GBUFFER="
    set "DARNER_RR_HIT="
    set "LARP_THIN_THREADS=6"
    set "LARP_MIP_BIAS="
    if "%fg%"=="dynamic" set "LARP_DLSSG_TARGET_FPS=120"
    for %%K in (%switches%) do set "LARP_%%K="
    if "%compare%"=="test" (
        echo Requested experiments: %only%
        echo RT batching, recording priority and heap indexing require the corresponding build support.
        for %%K in (%switches% MIP_BIAS PRESENT_LIMIT) do (
            if "%only%"=="all" (set "LARP_%%K=1") else if "%only%"=="%%K" set "LARP_%%K=1"
        )
    )
    echo Requesting 3840x2160 output, DLSS Quality, hardware RT and Ray Reconstruction.
    echo For the optional Ray Reconstruction runtime, run .\scripts\get-runtimes.ps1 -Components DLSSRR in PowerShell.
    echo Verify resolution, render ratio and Ray Reconstruction in the log. Check game speed.
)
if "%compare%"=="test" (
    if "%LARP_MIP_BIAS%"=="1" set "LARP_MIP_BIAS=stable"
    if "%LARP_PRESENT_LIMIT%"=="1" if "%fg%"=="off" (
        set "LARP_PRESENT_LIMIT=reflex"
    ) else (
        set "LARP_PRESENT_LIMIT=auto"
    )
)
echo Experimental %LARP_FRAME_RATE% rendered FPS %~1, DLSS-G %fg%. Check the active mode and frame interval in the log.
if "%fg%"=="dynamic" if not defined compare echo Streamline selects the output target automatically.
if "%fg%"=="dynamic" if defined compare echo Requesting 120 display FPS with dynamic frame generation.
if /i "%~1"=="baseline" echo Legacy comparison with DLSS camera cut detection disabled.
set "log=%TEMP%\vodka-%LARP_FRAME_RATE%fps-%~1-%only%-%fg%-%LARP_REFLEX%-%LARP_DLSSG_DRS_FPS%-%RANDOM%-%RANDOM%.log"
echo Press F11 during gameplay. Allow 15 seconds to warm up, then play for 120 seconds.
set "display=%LARP_FRAME_RATE%"
for %%N in (2 3 4) do if "%fg%"=="%%Nx" set /a "display=LARP_FRAME_RATE*%%N" >nul
if "%fg%"=="dynamic" set "display=%LARP_DLSSG_TARGET_FPS%"
if defined display echo For the same 120 seconds, run measure-display.ps1 capture.csv -TargetFps %display% on the PresentMon CSV.
if not defined display echo For dynamic output, pass your display target to measure-display.ps1 capture.csv -TargetFps FPS.
echo Log: "%log%"
"%~f2" run "%~f3" --execute >"%log%" 2>&1
set "result=%errorlevel%"
if not "%result%"=="0" (
    type "%log%"
    exit /b %result%
)
findstr /c:"frame budget" /c:"asked_us" /c:"resolution     " /c:"fixed by the environment" /c:"switched denoiser" /c:"Ray Reconstruction:" /c:"DLSS-G configuration" /c:"DLSS-G recovery" /c:"DLSS frame generation paused" /c:"DLSS-G render scale" /c:"DLSS-G VRAM" /c:"DLSS-G status" "%log%"
exit /b %result%

:usage
echo Usage: run-90fps.cmd baseline^|tuned "path\vodka.exe" "path\game.exe" [off^|2x^|3x^|4x^|dynamic] [on^|boost] [drs]
echo Usage: run-90fps.cmd 4k-control^|4k-test "path\vodka.exe" "path\game.exe" off^|2x^|3x^|4x^|dynamic [on^|boost] [60^|90^|120^|144] [experiment]
echo For one experiment use 4k-test with a frame cap and one of the following names.
echo RT_PARALLEL RT_BATCH_COPIES DLSS_TRANSPARENCY RR_SYNC THIN_LARGEST_FIRST MIP_HEAP_INDEX DLSS_MOTION_GUARD MIP_BIAS PRESENT_LIMIT
echo The 4K comparison defaults to 120 rendered FPS. Use off for throughput, then 2x on 60 for 120 display FPS.
echo Specify off for a matched DLSS Quality control. Omit the mode to keep your usual upscaler with generation off.
exit /b 2
