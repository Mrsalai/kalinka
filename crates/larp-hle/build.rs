//! Emits `cfg(vodka_pgo_generate)` when the build is instrumented with
//! `-C profile-generate`, so `lifecycle::end` can flush LLVM's PGO counters
//! before `TerminateProcess` bypasses CRT `atexit` handlers.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(vodka_pgo_generate)");
    println!("cargo::rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");
    let has_pgo_gen = std::env::var("CARGO_ENCODED_RUSTFLAGS")
        .map(|flags| {
            flags
                .split('\x1f')
                .any(|f| f == "profile-generate" || f.starts_with("profile-generate="))
        })
        .unwrap_or(false);
    if has_pgo_gen {
        println!("cargo::rustc-cfg=vodka_pgo_generate");
    }
}
