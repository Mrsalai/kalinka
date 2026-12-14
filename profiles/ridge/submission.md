# Ridge 6 submission experiment

The launcher files in the installed build select the experiment without changing the game, shader cache keys, resolution, RT, DLSS or Mesh32. The prior Mesh32 executable and scripts are retained in target/ridge6/integration with the pre-nolar- prefix. The control32 wrapper uses the new executable, disables the optional features below and retains the corrected epoch wakeup and report interval.

| Variable | Experiment | Effect |
|---|---:|---|
| LARP_OBJECT_DIRECT | 1 | Existing mapped buffer-object path. Hazard checks can still queue a copy. |
| LARP_COPY_SPARES | 1 | Only recycle committed mapped copies after the last Shadow reference. Budget 64 MiB total, maximum 32 free resources per 64 KiB size class, up to 8 MiB each. |
| LARP_SUBMIT_AHEAD | 1 | Existing FIFO for detached command lists, signals and waits. The title still finishes thin translation before enqueue. Present drains. GPU_TIMING disables this mode. |
| LARP_FEED_ASYNC_KB | 4096 | Snapshot eligible large direct writes. Only one transfer up to 16 MiB may be outstanding. Smaller disjoint ranges remain inline. A later overlapping range waits for the earlier write. Zero disables. |
| LARP_RIDGE_REPLAY | 1 | Sample one presentation interval every 120 frames. Disabled in clean and Nsight launchers. |

The schedule replay uses measured per-chunk translation durations, release timestamps and list dependencies. It models 3, 4, 6 and 8 workers. Longest remaining work first assumes future costs are known. It does not rerun title calls, execute GPU commands, model CPU contention or estimate game FPS. Lists not completed by collection four frames later are excluded. Compare only similar game segments with the same settings. The default worker count is unchanged.

Read the last launcher session with node profiles/ridge/tools/schedule-report.cjs PATH_TO_LAUNCHER_LOG. Optional arguments select the session number counted backwards, first window and last window. Compare timing windows with and without GPU probes separately. The pool counters and async copy counters are interval totals. The submit-ahead counters now reset over the same one-second interval as the frame count.

The original Nolar design is documented at https://github.com/Nolar-Hack/Nolar-7900xtx/blob/196a6d68068b3f068e5c18fbffa4276eb9d8be24/docs/nolar-optimisation-log.md . This implementation retains the local submission and object-direct safety checks and owns the source bytes before a background transfer. The cost of the snapshot can exceed the benefit when a cut immediately follows.

Isolated ignored tests in larp-gpu include ridge_mapped_pool_hw, ridge_feed_epoch and ridge_upload_hw. Run them in separate test processes with LARP_COPY_SPARES=1 and LARP_FEED_ASYNC_KB=4096. Use the same hardware adapter for comparison. The allocation microbenchmark excludes data upload and GPU use. The transfer microbenchmark models immediate waiting, which is deliberately unfavorable for overlap.
