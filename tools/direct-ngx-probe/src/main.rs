#![deny(unsafe_op_in_unsafe_fn)]
#[cfg_attr(not(windows), allow(dead_code))]
mod policy;
#[cfg(windows)]
mod windows_probe;
use std::{env, process};

fn usage() {
    println!("direct-ngx-probe — isolated direct NVIDIA NGX DLSS-FG diagnostic\n\nUsage: direct-ngx-probe --ngx-core <absolute-path> --model-dir <absolute-dir> --output-dir <new-dir> [--frames 2..8] [--generated 1..3]\n\nRequires the trusted NVIDIA driver core (_nvngx.dll) and signed nvngx_dlssg.dll in the model directory. This diagnostic uses synthetic inputs, not gameplay. Output is written only after actual NGX evaluation, GPU completion and readback. It does not present or modify VODKA.");
}
fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args == ["--help"] || args == ["-h"] {
        usage();
        return;
    }
    #[cfg(not(windows))]
    {
        eprintln!("unsupported: direct NGX DLSS-FG probe requires Windows and D3D12");
        process::exit(2);
    }
    #[cfg(windows)]
    {
        let result = policy::parse(&args).and_then(windows_probe::run);
        if let Err(error) = result {
            eprintln!("direct NGX probe failed: {error}");
            process::exit(1);
        }
    }
}
