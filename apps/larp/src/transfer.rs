//! Exchange only recorded title shader containers and pipeline descriptions.
//! D3D12 cached state, translated programs and startup mappings are host-local.
//! Treat the archive as untrusted: names never become output paths.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{Context, Result, ensure};
use larp_gpu::pipeline::cache::{self, TRANSFER_FILES as FILES, TRANSFER_LIMITS as LIMITS};
use serde::{Deserialize, Serialize};
use tempfile::{NamedTempFile, TempDir};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const FORMAT: &str = "vodka-pipeline-lists";
const VERSION: u32 = 1;
const MANIFEST: &str = "vodka-cache.json";
const MANIFEST_MAX: u64 = 16 * 1024;
const ZIP_MAX: u64 = LIMITS[0] + LIMITS[1] + LIMITS[2] + (8 << 20);
const BUFFER: usize = 256 << 10;

#[derive(Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
struct Game {
    title_id: String,
    executable_blake3: String,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Payload {
    name: String,
    bytes: u64,
    blake3: String,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u32,
    game: Game,
    files: [Payload; 3],
}

fn game_identity(cfg: &larp_core::Config) -> Result<Game> {
    let dir = cfg
        .game_dir
        .as_deref()
        .context("Select the installed game folder first")?;
    let xml = fs::read_to_string(dir.join("MicrosoftGame.config"))
        .context("Cannot read MicrosoftGame.config in the selected game folder")?;
    let id = larp_hle::runtime::Title::from_manifest(&xml).id;
    ensure!(id != 0, "Missing game title ID in MicrosoftGame.config");
    let exe = File::open(dir.join("game_scarlett_master.exe"))
        .context("Select the game folder containing game_scarlett_master.exe")?;
    let hash = blake3::Hasher::new().update_reader(exe)?.finalize();
    Ok(Game {
        title_id: format!("{id:08X}"),
        executable_blake3: hash.to_hex().to_string(),
    })
}

fn regular(path: &Path, max: u64) -> Result<u64> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file(),
        "Expected a regular file at {}",
        path.display()
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Cannot transfer reparse points"
        );
    }
    ensure!(
        meta.len() <= max,
        "File exceeds the transfer limit: {}",
        path.display()
    );
    Ok(meta.len())
}

// The declared length also bounds decompression. Read through EOF (including
// the ZIP reader's CRC check), even for an empty list of quad variants.
fn copy_exact(mut reader: impl Read, mut writer: impl Write, length: u64) -> Result<String> {
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; BUFFER];
    let mut left = length;
    loop {
        let n = reader.read(&mut buffer[..(left + 1).min(BUFFER as u64) as usize])?;
        if n == 0 {
            break;
        }
        ensure!(
            n as u64 <= left,
            "Cache entry expands beyond its declared size"
        );
        writer.write_all(&buffer[..n])?;
        hasher.update(&buffer[..n]);
        left -= n as u64;
    }
    ensure!(left == 0, "Incomplete cache entry");
    writer.flush()?;
    Ok(hasher.finalize().to_hex().to_string())
}

fn snapshot(dir: &Path, stage: &Path) -> Result<[Payload; 3]> {
    let mut payloads = Vec::new();
    for (i, name) in FILES.iter().enumerate() {
        let path = dir.join(name);
        let output = File::create_new(stage.join(name))?;
        // A title may never have drawn a quad-mask variant.
        let (bytes, digest) = if i == 2 && !path.try_exists()? {
            (0, blake3::hash(b"").to_hex().to_string())
        } else {
            let bytes = regular(&path, LIMITS[i]).with_context(|| {
                format!("Cannot export {name}. Play the game to record pipelines first")
            })?;
            (bytes, copy_exact(File::open(&path)?, output, bytes)?)
        };
        payloads.push(Payload {
            name: name.to_string(),
            bytes,
            blake3: digest,
        });
    }
    Ok(payloads.try_into().expect("three cache payloads"))
}

fn write_zip(output: impl Write + Seek, stage: &Path, info: &Manifest) -> Result<()> {
    let mut zip = ZipWriter::new(output);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(3));
    zip.start_file(MANIFEST, options)?;
    serde_json::to_writer_pretty(&mut zip, info)?;
    for (name, file) in FILES.iter().zip(&info.files) {
        zip.start_file(*name, options)?;
        let digest = copy_exact(File::open(stage.join(name))?, &mut zip, file.bytes)?;
        ensure!(
            digest == file.blake3,
            "Cache snapshot changed during export"
        );
    }
    zip.finish()?.flush()?;
    Ok(())
}

fn export(dir: &Path, path: &Path, game: Game) -> Result<([usize; 3], u64)> {
    larp_core::ensure_outside_repo(path)?;
    ensure!(
        !path.try_exists()?,
        "ZIP already exists. Choose a new file name"
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage = TempDir::new_in(dir)?;
    let files = snapshot(dir, stage.path())?;
    let counts = cache::validate_transfer(stage.path())
        .context("Invalid local cache lists. Check and repair the cache before exporting")?;
    let manifest = Manifest {
        format: FORMAT.into(),
        version: VERSION,
        game,
        files,
    };
    let mut temp = NamedTempFile::new_in(parent)?;
    write_zip(
        BufWriter::with_capacity(BUFFER, temp.as_file_mut()),
        stage.path(),
        &manifest,
    )?;
    temp.as_file().sync_all()?;
    let size = temp.as_file().metadata()?.len();
    ensure!(size <= ZIP_MAX, "Cache archive is too large");
    temp.persist_noclobber(path)
        .context("Cannot save ZIP. Choose a new writable file name")?;
    Ok((counts, size))
}

// Version 1 always uses a single volume and four small directory entries.
// Check these bounds before allocating the archive's directory. This also
// rejects duplicate records that a name-indexed ZIP reader might coalesce.
fn directory(reader: &mut (impl Read + Seek), size: u64) -> Result<()> {
    ensure!((22..=ZIP_MAX).contains(&size), "Invalid cache ZIP size");
    let mut end = [0; 22];
    reader.seek(SeekFrom::End(-22))?;
    reader.read_exact(&mut end)?;
    ensure!(
        &end[..4] == b"PK\x05\x06"
            && end[4..8] == [0; 4]
            && end[8..12] == [4, 0, 4, 0]
            && end[20..] == [0; 2],
        "Select an unmodified ZIP exported by VODKA"
    );
    let len = u32::from_le_bytes(end[12..16].try_into().unwrap()) as u64;
    let start = u32::from_le_bytes(end[16..20].try_into().unwrap()) as u64;
    ensure!(
        len <= 65536 && start + len + 22 == size,
        "Invalid cache ZIP directory"
    );
    reader.rewind()?;
    Ok(())
}

fn read_zip(mut input: impl Read + Seek, size: u64, stage: &Path, game: &Game) -> Result<()> {
    directory(&mut input, size)?;
    let mut zip = ZipArchive::new(input).context("Cannot open VODKA cache ZIP")?;
    ensure!(
        zip.len() == 4 && zip.offset() == 0 && !zip.has_overlapping_files()?,
        "Invalid cache ZIP entries"
    );
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let name = std::str::from_utf8(entry.name_raw())?;
        ensure!(
            (name == MANIFEST || FILES.contains(&name))
                && entry.is_file()
                && !entry.encrypted()
                && entry
                    .unix_mode()
                    .is_none_or(|m| matches!(m & 0o170000, 0 | 0o100000))
                && matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                ),
            "Unexpected file or encoding in cache ZIP"
        );
    }
    let info: Manifest = {
        let file = zip
            .by_name(MANIFEST)
            .context("Missing VODKA cache manifest")?;
        let bytes = file.size();
        ensure!(bytes <= MANIFEST_MAX, "Cache manifest too large");
        let mut json = Vec::new();
        copy_exact(file, &mut json, bytes)?;
        serde_json::from_slice(&json).context("Invalid VODKA cache manifest")?
    };
    ensure!(
        info.format == FORMAT && info.version == VERSION,
        "Unsupported VODKA cache format"
    );
    ensure!(
        &info.game == game,
        "This ZIP belongs to a different game or game build"
    );
    for (i, name) in FILES.iter().enumerate() {
        let meta = &info.files[i];
        let entry = zip.by_name(name)?;
        ensure!(
            meta.name == *name && meta.bytes <= LIMITS[i] && entry.size() == meta.bytes,
            "Invalid {name} size or name"
        );
        let digest = copy_exact(entry, File::create_new(stage.join(name))?, meta.bytes)
            .with_context(|| format!("Damaged cache entry {name}"))?;
        ensure!(digest == meta.blake3, "Checksum mismatch for {name}");
    }
    Ok(())
}

fn import(dir: &Path, path: &Path, game: &Game) -> Result<([usize; 3], u64)> {
    let size = regular(path, ZIP_MAX)?;
    let stage = TempDir::new_in(dir)?;
    read_zip(BufReader::new(File::open(path)?), size, stage.path(), game)?;
    let counts = cache::import_transfer(dir, stage.path())
        .context("Could not merge the shader and pipeline lists")?;
    Ok((counts, size))
}

pub(super) fn run(cfg: &larp_core::Config, path: &Path, exporting: bool, json: bool) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("zip")),
        "Select a .zip file"
    );
    ensure!(
        path.file_name()
            .is_some_and(|n| !n.to_string_lossy().contains(':')),
        "Invalid ZIP file name"
    );
    let game = game_identity(cfg)?;
    let dir = cfg.cache_subdir("pipelines")?;
    let _lock = cache::transfer_lock(&dir)?;
    let ([shaders, pipelines, quads], bytes) = if exporting {
        export(&dir, path, game)?
    } else {
        import(&dir, path, &game)?
    };
    if json {
        println!(
            "{}",
            serde_json::json!({"shaders":shaders,"pipelines":pipelines,"quads":quads,"bytes":bytes})
        );
    } else {
        let verb = if exporting { "Exported" } else { "Added" };
        println!(
            "{verb} {shaders} shaders, {pipelines} pipelines and {quads} quad variants ({bytes} bytes in ZIP)"
        );
        if !exporting {
            println!("Run vodka warm to build driver-specific data on this PC.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
