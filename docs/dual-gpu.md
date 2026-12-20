# Dual GPU on Windows

This experimental branch builds on [skuza's VODKA v0.8.1](https://github.com/skuza-oss/VODKA/tree/v0.8.1). One NVIDIA GPU renders the game. D3D12 shared buffers and fences transfer the image and, when needed, depth and motion vectors to the GPU driving the monitor. That GPU handles presentation, optional openNR and supported frame generation. The cards keep separate VRAM budgets.

## Build a portable copy

Use the [Windows build prerequisites](../README.md#build-from-source). In PowerShell, run these commands from the branch root in a clean checkout.

```powershell
.\scripts\build-release.ps1 -SkipInstaller
```

Extract the portable ZIP from `dist` into a separate writable folder. Before opening the launcher, create an empty `vodka-portable.txt` next to `vodka-launcher.exe` to keep the profile separate. Use the launcher and runtime from the same build. Install the optional runtimes for the features you enable. Supply your own game files.

**Skip the launcher's upstream updates in this copy.** They can replace the custom executables. To update the fork, rebuild the branch in a separate folder.

## Assign the cards

Open **Settings** and find **Dual GPU (Experimental)** under **Graphics → Experimental**.

| Mode | Behavior |
| --- | --- |
| Off (default) | Use the standard single-GPU path. |
| Auto | With exactly two NVIDIA GPUs and only one driving desktop displays, render on the other card. If detection is ambiguous the launcher warns and uses one GPU. |
| Manual | Select two distinct PCI addresses. The display GPU must have an active desktop output. The launcher blocks an invalid pair. |

Start with frame generation and neural rendering off. In the log, check for two distinct adapters and `dual GPU: submitted frame to display`. Confirm that the image looks correct before enabling optional features one at a time.

- **Neural rendering** requires an upscaler and the compatible runtime. Start at 25% model resolution. In gameplay, look for `the first frame was evaluated` followed by `guides=true neural=true`. Menus may lack depth and motion vectors.
- **DLSS INT8 frame generation** requires the INT8 and Streamline runtimes. Choose an INT8 mode, DLSS as frame generator and a multiplier. Check `presented_each` over several samples. Press F9 to compare displayed FPS with rendered FPS. F10 lists the frame generator available for this session. Switching between the DLSS INT8 and FSR paths requires changing the INT8 setting and restarting. MFG Unlocker, XeSS frame generation and Frame Warp are disabled on this path.

If the log says `Previous NR session was interrupted`, VODKA skips neural rendering for that run. Exit normally and retry on the next launch with the setting enabled. If GPU hangs recur, disable the optional features and compare with single-GPU mode. Keep the crash guard enabled.

## Command line and tests

The launcher sets the environment for its child process. For direct CLI use, set these variables in the same PowerShell window as the runtime. Replace the example addresses with your own, render GPU first.

```powershell
$env:VODKA_DUAL_GPU = '1'
$env:VODKA_GPU_PCI = '02:00.0,01:00.0'
```

With the build prerequisites installed, run the selection tests from the repository root. The second command also requires two compatible NVIDIA adapters and a desktop display. It checks pixel transfers without launching the game.

```powershell
cargo test --locked -p larp-gpu --lib host::dual
cargo test --locked -p larp-gpu --lib dual_gpu_pixels -- --ignored --nocapture
```

## Validation and limits

Two RTX 3090 cards connected over PCIe without NVLink passed the transfer test at 3440 × 1440 and three smaller sizes. During earlier 0.7.7 tests, openNR processed frames and INT8 frame generation reported up to three generated frames per rendered frame. A GPU hang occurred during a run with both features enabled. The cause remains unknown. Mixed models and other drivers remain unverified. Transfer overhead can reduce the base frame rate.
