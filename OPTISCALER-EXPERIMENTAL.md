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

## Setup

1. Build on a separate branch and extract the package in a new directory.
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

The earlier combined experimental build was tested on Radeon RX 9060 XT
with external XeMFG 2x–6x selected at runtime. The marker-based startup
configuration accepts 2x–4x; higher external multipliers are controlled
by the external tool at runtime. The focused upstream change has not
yet been compiled or re-tested on hardware.
