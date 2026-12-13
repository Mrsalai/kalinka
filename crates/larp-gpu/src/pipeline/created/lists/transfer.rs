//! Imported archives have no implicit game, driver or local file privileges.
//! Check references inside the incoming set before combining it with our own.
use super::*;
use crate::pipeline::{blobs, cache::TRANSFER_LIMITS};
use std::path::PathBuf;

const MAX_RECORDS: usize = 1_000_000;

fn ordinary(path: &Path, directory: bool) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if !directory && e.kind() == io::ErrorKind::NotFound => return Ok(false),
        result => result?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::pipeline) fn check_paths(dir: &Path) -> io::Result<()> {
    ordinary(dir, true)?;
    for name in FILES.into_iter().chain(["activity.lock"]) {
        ordinary(&dir.join(name), false)?;
    }
    Ok(())
}

fn bounded_read(path: &Path, max: u64) -> io::Result<Vec<u8>> {
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > max {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(invalid());
    }
    Ok(bytes)
}

// DXIL's program kind uses different numbers from the creation list.
// Xbox containers can have a NOBC placeholder in place of LLVM bitcode.
fn shader_stage(body: &[u8]) -> Option<&'static str> {
    let c = larp_shader::Container::parse(body).ok()?;
    if c.size != body.len() {
        return None;
    }
    let mut end = 32 + 4 * c.parts.len();
    let mut stage = None;
    for part in c.parts {
        if part.offset < end {
            return None;
        }
        end = part.offset + 8 + part.data.len();
        if part.fourcc != larp_shader::FourCC::DXIL {
            continue;
        }
        let mut at = Reader(part.data);
        let kind = at.u32()? >> 16;
        if stage.is_some() || at.u32()? as usize * 4 != part.data.len() || at.bytes(4)? != b"DXIL" {
            return None;
        }
        let _version = at.u32()?;
        let offset = at.u32()? as usize;
        let len = at.u32()? as usize;
        let code = part.data.get(8 + offset..8 + offset + len)?;
        if offset < 16 || !(code == b"NOBC" || code.starts_with(b"BC\xc0\xde")) {
            return None;
        }
        stage = Some(match kind {
            0 => "pixel",
            1 => "vertex",
            2 => "geometry",
            3 => "hull",
            4 => "domain",
            5 => "compute",
            13 => "mesh",
            14 => "amplification",
            _ => return None,
        });
    }
    stage
}

type ShadersById = HashMap<String, (&'static str, blake3::Hash)>;

// Limit the same input fields later materialized as native descriptors.
// Check lengths before constructing names, arrays or pointer-bearing state.
fn layout(data: &[u8]) -> Option<()> {
    let mut at = Reader(data);
    let count = at.u32()?;
    if count > 32 {
        return None;
    }
    for _ in 0..count {
        let n = at.u32()? as usize;
        if !(1..=255).contains(&n) || at.bytes(n)?.contains(&0) {
            return None;
        }
        at.bytes(24)?;
    }
    at.0.is_empty().then_some(())
}

fn creation(body: &[u8], ids: &ShadersById) -> Option<()> {
    if !(1..=8).contains(body.first()?) {
        return None;
    }
    let (shaders, stream) = header(body)?;
    let mut stages = HashSet::new();
    for (stage, hash) in &shaders {
        if !stages.insert(*stage) || ids.get(hash)?.0 != *stage {
            return None;
        }
    }
    if stages.contains("compute") && stages.len() != 1 {
        return None;
    }
    let offset = 1 + 9 * shaders.len();
    if body[offset] > 1 || (stream.is_none() && body.len() != offset + 1) {
        return None;
    }
    let mut at = Reader(stream.unwrap_or_default());
    let mut seen = 0u32;
    while !at.0.is_empty() {
        let (kind, data) = at.subobject()?;
        let bit = 1u32.checked_shl(kind)?;
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        // Some producers include trailing padding up to an 8-byte boundary.
        match (kind, data.len()) {
            (INPUT_LAYOUT, _) => layout(data)?,
            (8, 328 | 332) | (9 | 13 | 14 | 16, 4) | (10, 44) | (11, 52) | (17, 8 | 12) | (21, 56 | 60) => {}
            (15, 36) if u32::from_le_bytes(data[32..].try_into().ok()?) <= 8 => {}
            _ => return None,
        }
    }
    Some(())
}

fn inspect<'a>(
    name: &str,
    data: &'a [u8],
    shaders: &mut ShadersById,
    mut visit: impl FnMut(&'a [u8], blake3::Hash),
) -> io::Result<usize> {
    let mut count = 0;
    let mut failed = false;
    let bad = records(name, data, |body| {
        if failed {
            return false;
        }
        failed = true;
        count += 1;
        if count > MAX_RECORDS || body.len() > 16 << 20 {
            return false;
        }
        let key = match name {
            SHADERS_FILE => {
                let Some(stage) = shader_stage(body) else { return false };
                let hash = blake3::hash(body);
                let id = hash.to_hex()[..16].to_owned();
                if shaders.insert(id, (stage, hash)).is_some_and(|old| old.1 != hash) {
                    return false;
                }
                hash
            }
            FILE if creation(body, shaders).is_some() => blake3::hash(body),
            QUADS_FILE => {
                let Some(key) = std::str::from_utf8(body).ok().and_then(blobs::parse_hex::<16>) else {
                    return false;
                };
                blake3::hash(&key)
            }
            _ => return false,
        };
        visit(body, key);
        failed = false;
        true
    });
    if bad != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid record or shader reference in {name}"),
        ));
    }
    Ok(count)
}

pub(in crate::pipeline) fn validate(dir: &Path) -> io::Result<[usize; 3]> {
    check_paths(dir)?;
    let mut shaders = ShadersById::new();
    let mut counts = [0; 3];
    for (i, name) in FILES.into_iter().enumerate() {
        let data = bounded_read(&dir.join(name), TRANSFER_LIMITS[i])?;
        counts[i] = inspect(name, &data, &mut shaders, |_, _| {})?;
        if name != QUADS_FILE && counts[i] == 0 {
            return Err(invalid());
        }
    }
    Ok(counts)
}

// Stage next to the originals so each rename stays on the same volume.
// Roll back prior renames on error. If even rollback fails, keep the
// original backups and report where they can be recovered.
struct Stage {
    folder: PathBuf,
    preserve: bool,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if !self.preserve {
            for (i, name) in FILES.into_iter().enumerate() {
                let _ = fs::remove_file(self.folder.join(name));
                let _ = fs::remove_file(self.folder.join(format!("{i}.bak")));
            }
            let _ = fs::remove_dir(&self.folder);
        }
    }
}

fn publish(dir: &Path, staging: &mut Stage, changes: &[(usize, bool)]) -> io::Result<()> {
    let stage = &staging.folder;
    for (n, &(i, _)) in changes.iter().enumerate() {
        let name = FILES[i];
        if let Err(error) = fs::rename(stage.join(name), dir.join(name)) {
            let mut rollback = Ok(());
            for &(j, existed) in changes[..n].iter().rev() {
                let target = dir.join(FILES[j]);
                let restored = if existed {
                    fs::rename(stage.join(format!("{j}.bak")), target)
                } else {
                    fs::remove_file(target)
                };
                rollback = rollback.and(restored);
            }
            if let Err(e) = rollback {
                staging.preserve = true;
                return Err(io::Error::other(format!(
                    "import failed ({error}), rollback failed ({e}), backups in {}",
                    stage.display()
                )));
            }
            return Err(error);
        }
    }
    Ok(())
}

fn stage_merge(dir: &Path, incoming: &Path, stage: &Path) -> io::Result<([usize; 3], Vec<(usize, bool)>)> {
    let mut local = ShadersById::new();
    let mut imported = ShadersById::new();
    let mut counts = [0; 3];
    let mut changes = Vec::new();
    for (i, name) in FILES.into_iter().enumerate() {
        let path = dir.join(name);
        let limit = TRANSFER_LIMITS[i];
        let exists = ordinary(&path, false)?;
        let old = if exists {
            bounded_read(&path, limit)?
        } else {
            Vec::new()
        };
        let mut keys = HashSet::new();
        let old_count = if exists {
            inspect(name, &old, &mut local, |_, k| {
                keys.insert(k);
            })?
        } else {
            0
        };
        let source = bounded_read(&incoming.join(name), limit)?;
        let mut add = Vec::new();
        let total = inspect(name, &source, &mut imported, |body, k| {
            if keys.insert(k) {
                add.push(body);
            }
        })?;
        if name != QUADS_FILE && total == 0 {
            return Err(invalid());
        }
        if name == SHADERS_FILE
            && imported
                .iter()
                .any(|(id, entry)| local.get(id).is_some_and(|v| v != entry))
        {
            return Err(invalid());
        }
        counts[i] = add.len();
        if add.is_empty() && exists {
            continue;
        }
        let next = stage.join(name);
        write_merged(&next, name, &old, &add)?;
        if fs::metadata(&next)?.len() > limit || old_count + add.len() > MAX_RECORDS {
            return Err(invalid());
        }
        if exists {
            let mut backup = fs::File::create_new(stage.join(format!("{i}.bak")))?;
            backup.write_all(&old)?;
            backup.sync_all()?;
        }
        changes.push((i, exists));
    }
    Ok((counts, changes))
}

pub(in crate::pipeline) fn merge(dir: &Path, incoming: &Path) -> io::Result<[usize; 3]> {
    check_paths(dir)?;
    check_paths(incoming)?;
    let folder = dir.join(format!(".transfer-{}", std::process::id()));
    fs::create_dir(&folder)?;
    let mut stage = Stage {
        folder,
        preserve: false,
    };
    let (counts, changes) = stage_merge(dir, incoming, &stage.folder)?;
    publish(dir, &mut stage, &changes)?;
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> io::Result<PathBuf> {
        let path = std::env::temp_dir().join(format!("vodka-transfer-{label}-{}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(path)
    }

    // Synthetic Xbox DXIL header with a placeholder. This is never executed.
    fn sample(dir: &Path, id: u8) -> io::Result<()> {
        let mut shader = vec![0; 72];
        shader[..4].copy_from_slice(b"DXBC");
        shader[4] = id;
        for (at, word) in [
            (24, 72u32),
            (28, 1),
            (32, 36),
            (40, 28),
            (44, 5 << 16),
            (48, 7),
            (60, 16),
            (64, 4),
        ] {
            shader[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        for at in [36, 52] {
            shader[at..at + 4].copy_from_slice(b"DXIL");
        }
        shader[68..].copy_from_slice(b"NOBC");
        let mut pipeline = vec![1, 5];
        pipeline.extend(blake3::hash(&shader).as_bytes()[..8].iter().rev());
        pipeline.push(0);
        write_merged(&dir.join(SHADERS_FILE), SHADERS_FILE, &[], &[&shader])?;
        write_merged(&dir.join(FILE), FILE, &[], &[&pipeline])?;
        fs::write(dir.join(QUADS_FILE), format!("{id:032x}\n"))
    }

    #[test]
    fn import_is_additive_idempotent_and_preserves_user_metadata() -> io::Result<()> {
        let dir = scratch("merge")?;
        let incoming = scratch("source")?;
        sample(&incoming, 2)?;
        fs::write(dir.join(MARKER), b"local")?;
        assert_eq!(validate(&incoming)?, [1; 3]);
        assert_eq!(merge(&dir, &incoming)?, [1; 3]);
        let old = fs::read(dir.join(FILE))?;
        sample(&incoming, 3)?;
        assert_eq!(merge(&dir, &incoming)?, [1; 3]);
        assert_eq!(merge(&dir, &incoming)?, [0; 3]);
        assert_eq!(validate(&dir)?, [2; 3]);
        assert!(fs::read(dir.join(FILE))?.starts_with(&old));
        assert_eq!(fs::read(dir.join(MARKER))?, b"local");
        fs::remove_dir_all(dir)?;
        fs::remove_dir_all(incoming)
    }

    #[test]
    fn malformed_or_dangling_records_cannot_partially_replace_local_lists() -> io::Result<()> {
        let dir = scratch("bad")?;
        let incoming = scratch("incoming")?;
        sample(&dir, 1)?;
        sample(&incoming, 2)?;
        let original = FILES.map(|name| fs::read(dir.join(name)).unwrap());
        fs::write(incoming.join(QUADS_FILE), b"bad")?;
        assert!(merge(&dir, &incoming).is_err());
        fs::write(incoming.join(QUADS_FILE), b"")?;
        fs::copy(dir.join(FILE), incoming.join(FILE))?;
        // This references an existing *local* shader, but the archive is incomplete.
        assert!(merge(&dir, &incoming).is_err());
        assert_eq!(FILES.map(|name| fs::read(dir.join(name)).unwrap()), original);
        fs::remove_dir_all(dir)?;
        fs::remove_dir_all(incoming)
    }

    #[test]
    fn a_late_publication_error_restores_earlier_files() -> io::Result<()> {
        let dir = scratch("rollback")?;
        let incoming = scratch("rollback-source")?;
        sample(&incoming, 1)?;
        sample(&dir, 2)?;
        let originals = FILES.map(|name| fs::read(dir.join(name)).unwrap());
        let folder = dir.join("stage");
        fs::create_dir(&folder)?;
        let mut stage = Stage {
            folder,
            preserve: false,
        };
        let (_, changes) = stage_merge(&dir, &incoming, &stage.folder)?;
        fs::remove_file(stage.folder.join(QUADS_FILE))?;
        assert!(publish(&dir, &mut stage, &changes).is_err());
        assert_eq!(FILES.map(|name| fs::read(dir.join(name)).unwrap()), originals);
        drop(stage);
        fs::remove_dir_all(dir)?;
        fs::remove_dir_all(incoming)
    }

    #[test]
    fn a_transfer_cannot_share_the_game_lock() -> io::Result<()> {
        let dir = scratch("lock")?;
        let lock = fs::File::create_new(dir.join("activity.lock"))?;
        lock.try_lock_shared().unwrap();
        assert!(crate::pipeline::cache::transfer_lock(&dir).is_err());
        drop(lock);
        let guard = crate::pipeline::cache::transfer_lock(&dir)?;
        assert!(crate::pipeline::cache::transfer_lock(&dir).is_err());
        drop(guard);
        fs::remove_dir_all(dir)
    }
}
