use std::{env, fs, path::Path, path::PathBuf};

use sha2::{Digest, Sha256};

include!("../../crates/larp-gpu/src/retired_shaders.rs");

const RELEASE_SHADER_PACK_SHA256: &str =
    "0fa6e8f72eff21e413135767c7817a0e5c7a4218c5299b8c17e45dd4eca0fbd5";
const SHADOW_OD: &str = "nvidia-od/191ecaed66eea3b1.compute.dxil";
const MAX_SHADER_BYTES: u64 = 16 * 1024 * 1024;

fn shipped_names(shaders_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(entries) = fs::read_dir(shaders_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let shipped = match ext.to_ascii_lowercase().as_str() {
                "hlsl" => path.with_extension("dxil"),
                "views" | "interface" | "cbvs" | "srvs" | "tsrvs" | "tuavs" => path,
                _ => continue,
            };
            if let Some(name) = shipped.file_name().and_then(|n| n.to_str()) {
                names.push(name.to_ascii_lowercase());
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn release_names(shipped: &[String]) -> Vec<String> {
    let mut names: Vec<String> = shipped
        .iter()
        .filter(|name| {
            name.rsplit_once('.')
                .is_some_and(|(stem, _)| !RETIRED.contains(&stem))
        })
        .cloned()
        .collect();
    names.push(SHADOW_OD.to_owned());
    names.sort_unstable();
    names
}

fn pack_fingerprint(dir: &Path, names: &[String]) -> Result<String, String> {
    let mut pack = Sha256::new();
    for name in names {
        let file = dir.join(name);
        let metadata = fs::metadata(&file).map_err(|e| format!("{name}: {e}"))?;
        if !(1..=MAX_SHADER_BYTES).contains(&metadata.len()) {
            return Err(format!("{name}: invalid size"));
        }
        let bytes = fs::read(&file).map_err(|e| format!("{name}: {e}"))?;
        pack.update(name.as_bytes());
        pack.update([0]);
        pack.update(Sha256::digest(&bytes));
    }
    Ok(format!("{:x}", pack.finalize()))
}

fn launch_shader_pack_fingerprint(manifest_dir: &Path, names: &[String]) -> String {
    println!("cargo:rerun-if-env-changed=VODKA_SHADER_PACK_DIR");
    let explicit = env::var_os("VODKA_SHADER_PACK_DIR").filter(|v| !v.is_empty());
    let dir = explicit
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../target/shader-replace"));
    println!("cargo:rerun-if-changed={}", dir.display());
    match pack_fingerprint(&dir, names) {
        Ok(hash) => hash,
        Err(error) if explicit.is_some() => {
            panic!("VODKA_SHADER_PACK_DIR {}: {error}", dir.display())
        }
        Err(_) => RELEASE_SHADER_PACK_SHA256.to_owned(),
    }
}

fn emit_shipped_shaders(names: &[String]) {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut code = String::from("pub(crate) const SHIPPED_SHADERS: &[&str] = &[\n");
    for name in names {
        code.push_str(&format!("    {name:?},\n"));
    }
    code.push_str("];\n");
    code.push_str("pub(crate) const RELEASE_SHADERS: &[&str] = &[\n");
    for name in names {
        if let Some((stem, _)) = name.rsplit_once('.')
            && !RETIRED.contains(&stem)
        {
            code.push_str(&format!("    {name:?},\n"));
        }
    }
    code.push_str("];\n");
    fs::write(out_dir.join("shipped_shaders.rs"), code).unwrap();
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let shaders_dir = manifest_dir.join("../../shaders/replace");
    println!("cargo:rerun-if-changed=../../crates/larp-gpu/src/retired_shaders.rs");
    println!("cargo:rerun-if-changed={}", shaders_dir.display());
    let shipped = shipped_names(&shaders_dir);
    emit_shipped_shaders(&shipped);
    let release = release_names(&shipped);
    let fingerprint = launch_shader_pack_fingerprint(&manifest_dir, &release);
    println!("cargo:rustc-env=VODKA_SHADER_PACK_SHA256={fingerprint}");
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    // Release identity checked by scripts/build-release.ps1 (see apps/larp/build.rs).
    println!("cargo:rerun-if-env-changed=VODKA_BUILD_ID");
    let id = env::var("VODKA_BUILD_ID").ok().filter(|v| !v.is_empty());
    println!(
        "cargo:rustc-env=VODKA_BUILD_ID={}",
        id.as_deref().unwrap_or("dev")
    );
    println!("cargo:rerun-if-env-changed=VODKA_SOURCE_COMMIT");
    let commit = env::var("VODKA_SOURCE_COMMIT").unwrap_or_else(|_| "dev".into());
    println!("cargo:rustc-env=VODKA_SOURCE_COMMIT={commit}");
    tauri_build::build();
}
