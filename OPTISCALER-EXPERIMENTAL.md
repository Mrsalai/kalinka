# Experimental OptiScaler XeFG bridge (Windows)

This is an experimental OptiScaler integration for VODKA, not an
official release. Upstream identification and configuration parsing were
adapted from LARP's GPL-3.0 commit
[2b07e5f](https://git.gano.duckdns.org/gano/larp/commit/2b07e5f93bf0af585d4f0e3b13f5239364b95411)
by gamingwithhomie; the method is credited upstream to maraciuca and ProcyonVan.

The bridge feeds the already existing Streamline DLSS-G path to OptiScaler.
VODKA requests one generated frame to each real frame (2x input); OptiScaler
controls the XeFG output separately. The physical adapter's PCI identity is
queried through Windows DXCore using the same LUID, so the engine's Radeon
shader policy is not replaced by a spoofed NVIDIA policy. No tool DLLs are bundled or downloaded.

## Trust boundary

The marker opts the user into executing third-party native code with the
same permissions as VODKA. Version-resource names (ProductName and
OriginalFilename) are self-reported metadata. Any DLL can claim those
names. VODKA does not authenticate the OptiScaler or MFG Unlocker files
with a signature or a pinned hash allowlist. It does not authenticate
their dependencies or sandbox them. Obtain files from trusted upstream
releases and compare publisher-provided checksums when available.

Use a separate, user-owned installation folder that is not shared or
writable by untrusted users or processes. Do not modify its contents
during preparation or play: the check of a file and LoadLibrary of that
path are separate operations. Windows can also import the proxy before
VODKA's checks run. Neither the marker nor the version-name check is a
security boundary.

This opt-in path retains Streamline's interposer signature check and
support/feature handshake. It skips the native Windows NGX registry/cache
path check and adds the executable directory to Streamline's plugin
search path (after the Streamline directory, before an optional DLSS
directory). These are explicit relaxations only for the experiment;
the usual native route is unchanged. Verifying the signed interposer
does not authenticate the other external files.

DXCore's physical-adapter lookup matches the LUID and avoids applying the
proxy's reported GPU vendor to VODKA's shader policy. It is not a DLL
authenticity check or a defense against arbitrary code running in-process.

## Setup

1. Build on a separate branch and extract the package in a new private,
   user-owned directory as described above.
   Keep the earlier launcher, executable, data and caches unchanged.
2. Install trusted upstream OptiScaler files beside the new vodka.exe
   (rename OptiScaler.dll to dxgi.dll as documented upstream). Include
   libxess_fg.dll, libxell.dll and the supplied dependent files.
3. Put genuine, signed NVIDIA Streamline files in the new runtime's
   streamline folder: sl.interposer.dll, sl.common.dll, sl.dlss_g.dll,
   sl.reflex.dll, sl.pcl.dll and nvngx_dlssg.dll. The runtime verifies
   the interposer and requires the support/feature handshake, which may
   fail on AMD.
4. For 3x/4x, install a compatible MFG Unlocker using either its
   OptiScaler ASI plugin (OptiScaler/plugins/MFGUnlocker.asi) or its
   older winmm.dll proxy, not both. Follow its own instructions.
5. Edit the existing keys in OptiScaler.ini, not a second duplicate section:

   [FrameGen]
   Enabled=true
   FGInput=dlssg
   FGOutput=xefg

   [XeFG]
   InterpolationCount=1

   With the ASI installation also set [Plugins] LoadAsiPlugins=true.
   InterpolationCount=1, 2, 3 request 2x, 3x, 4x respectively. Start at 1.
6. Create an empty vodka-optiscaler.txt next to the executable. Launch
   the new GUI and confirm its runtime path actually points to this new
   vodka.exe. Keep data directory unchanged for saves; use a separate
   cache if you need clean A/B measurements. Disable the native MFG
   Unlocker toggle and INT8 mode in VODKA (the external route owns these).
7. Select FSR Quality, Frame generator Auto, Frame generation 2x, Reflex
   on. Do not select VODKA's native XeSS for the external test.
   Load a save. After verifying 2x, exit and change InterpolationCount to
   2 or 3 for the next run.

If the GPU identity query or Streamline handshake fails, the external
bridge does not claim successful generation. The game/F10 status shows
configured output, not proof of actual presentation. Check the OptiScaler
overlay/log and count presented frames independently; F9 may report only
the input or miss external presentations. Raise an issue with logs, not
just the configured multiplier.

The proxy can be loaded by Windows even BEFORE the executable's main
function. To disable the experiment completely, use the separate unmodified
VODKA directory; merely deleting the marker is not a safe way to unload
a local dxgi.dll. No DLLs from the test folder need to be installed in
Windows system directories.

## Preparation and cache verification

The same opt-in checks and proxy loading run before both full shader
preparation and executed gameplay so the physical adapter identity used
for offline preparation matches the live path. Shader preparation does
not initialize Streamline. A failed experiment check intentionally stops
preparation as well as gameplay rather than preparing against the proxy's
potentially wrong adapter identity. For native preparation, use the
clean runtime folder with no external proxy or marker.

No shader sources are changed by this bridge. Adapter/driver identity and
the executable hash can affect driver pipeline blobs and warm manifests;
cache reuse across modes has not been verified. Do not delete the player's
existing cache or assume zero recompilation. To test switching:

1. Use two private portable copies of the **same build**, one clean and
   one with the external files and marker. Choose an isolated test cache
   in the launcher (not the player's original cache), and keep test
   settings, resolution, title, scene, GPU and driver fixed.
2. In the clean copy, run full preparation, start and prime the game,
   exit normally, then restart warm. Record adapter/driver identity,
   shader hits/misses, accepted/refused driver pipeline blobs, warm
   manifest results and any visual or startup errors.
3. Close the clean copy and use the experiment copy with the same test
   cache. Repeat preparation and the warm restart; verify physical AMD
   identity and successful external presentation.
4. Close the experiment and repeat the clean warm restart against that
   same test cache. Compare cache behavior and rendering against step 2.
   Repeat with a separate cold control if needed. Record any invalidation,
   refusals or unexpected rendering, not only successful launches.

See [shader cache verification](docs/development/shader-cache.md).
For the focused parser/classification tests, run from the source checkout:

```powershell
cargo test --locked -p larp --bin vodka fgtools::tests
```

These tests do not exercise DLL loading, DXCore, Streamline or GPU output.

## Verification so far

The focused upstream 0.8.1 build compiled and packaged on Windows with a
local shader-pack hash adjustment kept outside the patch. Native FSR FG
2x and external XeFG 3x/4x presentation were observed on an RX 9060 XT.
The earlier combined experimental build tested external XeMFG 2x–6x,
but higher multipliers are not verified on this focused branch.
The marker-based startup configuration accepts 2x–4x. NVIDIA, Linux,
cache switching, controlled visual/performance comparisons and focused
Rust unit test execution remain to be verified.
