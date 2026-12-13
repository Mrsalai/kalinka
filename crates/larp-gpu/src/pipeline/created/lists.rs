//! Optional personal pipeline lists. Shader records contain actual title
//! bytecode, so the source and public builds never include a seed.
use super::*;
use std::fs;

pub(in crate::pipeline) mod transfer;

pub(in crate::pipeline) const FILES: [&str; 3] = [SHADERS_FILE, FILE, QUADS_FILE];
const MARKER: &str = "seed-v1.txt";

pub(in crate::pipeline) fn present(dir: &Path) -> bool {
    FILES.iter().all(|name| dir.join(name).is_file())
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "incomplete or invalid pipeline lists",
    )
}

fn tag(name: &str) -> &'static [u8] {
    match name {
        FILE => TAG,
        SHADERS_FILE => SHADERS_TAG,
        _ => b"",
    }
}

fn read(path: &Path) -> io::Result<Vec<u8>> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        result => result,
    }
}

fn records<'a>(name: &str, bytes: &'a [u8], mut take: impl FnMut(&'a [u8]) -> bool) -> usize {
    if tag(name).is_empty() {
        return bytes
            .split(|&b| b == b'\n')
            .filter(|b| {
                let line = b.strip_suffix(b"\r").unwrap_or(b);
                !line.is_empty() && !take(line)
            })
            .count();
    }
    let Some(mut data) = bytes.strip_prefix(tag(name)) else {
        return 1;
    };
    let mut broken = 0;
    while !data.is_empty() {
        let Some((len, rest)) = data.split_first_chunk::<4>() else {
            return broken + 1;
        };
        let Some((body, rest)) = rest.split_at_checked(u32::from_le_bytes(*len) as usize) else {
            return broken + 1;
        };
        if !take(body) {
            broken += 1;
        }
        data = rest;
    }
    broken
}

fn key(name: &str, body: &[u8]) -> Option<String> {
    match name {
        FILE => {
            let (shaders, stream) = header(body)?;
            if shaders.is_empty() || shaders.len() > 8 {
                return None;
            }
            let flag = *body.get(1 + 9 * shaders.len())?;
            if flag > 1 || (flag == 0 && body.len() != 2 + 9 * shaders.len()) {
                return None;
            }
            let mut at = Reader(stream.unwrap_or_default());
            while !at.0.is_empty() {
                let (kind, data) = at.subobject()?;
                if kind == INPUT_LAYOUT {
                    input_layout(data)?;
                }
                if kind == 15 && u32::from_le_bytes(data.get(32..36)?.try_into().ok()?) > 8 {
                    return None;
                }
            }
            // Listed::key reconstructs host formats and may start D3D12
            // and Streamline before the game's mods or settings load.
            // Merge exact records here, leaving host-specific coalescing
            // to the normal creation path.
            Some(blake3::hash(body).to_hex()[..32].to_owned())
        }
        SHADERS_FILE => {
            larp_shader::Container::parse(body).ok()?;
            Some(blake3::hash(body).to_hex()[..16].to_owned())
        }
        _ => {
            let line = std::str::from_utf8(body).ok()?;
            super::super::blobs::parse_hex::<16>(line)?;
            Some(line.to_ascii_lowercase())
        }
    }
}

pub(in crate::pipeline) fn count(dir: &Path) -> io::Result<usize> {
    let file = match fs::File::open(dir.join(FILE)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    count_records(BufReader::with_capacity(IO_BUFFER, file))
}

/// Status needs only the number of complete, nonempty records. Skip each
/// body in the read buffer so even a torn length never sizes an allocation.
fn count_records(mut input: impl BufRead) -> io::Result<usize> {
    let mut header = [0; TAG.len()];
    if !read_field(&mut input, &mut header)? || &header != TAG {
        return Ok(0);
    }
    let mut n = 0;
    let mut len = [0; 4];
    while read_field(&mut input, &mut len)? {
        let mut left = u32::from_le_bytes(len) as usize;
        if left == 0 {
            continue;
        }
        while left != 0 {
            let used = match input.fill_buf() {
                Ok([]) => return Ok(n),
                Ok(bytes) => left.min(bytes.len()),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            input.consume(used);
            left -= used;
        }
        n += 1;
    }
    Ok(n)
}

fn write_records(file: &mut impl Write, name: &str, bodies: &[&[u8]]) -> io::Result<()> {
    for body in bodies {
        if !tag(name).is_empty() {
            file.write_all(&(body.len() as u32).to_le_bytes())?;
        }
        file.write_all(body)?;
        if tag(name).is_empty() {
            file.write_all(b"\n")?;
        }
    }
    Ok(())
}

fn replace(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<fs::File>) -> io::Result<()>,
) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.part", std::process::id()));
    let mut out = BufWriter::with_capacity(IO_BUFFER, fs::File::create_new(&temp)?);
    let result = (|| {
        write(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn merge_one(dir: &Path, seed: &Path, name: &str) -> io::Result<usize> {
    let source = fs::read(seed.join(name))?;
    let path = dir.join(name);
    let old = read(&path)?;
    let mut keys = HashSet::new();
    if !old.is_empty()
        && records(name, &old, |b| {
            key(name, b).is_some_and(|k| {
                keys.insert(k);
                true
            })
        }) != 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "repair the local lists with vodka cache check first",
        ));
    }
    let mut new = Vec::new();
    if records(name, &source, |b| {
        key(name, b).is_some_and(|k| {
            if keys.insert(k) {
                new.push(b);
            }
            true
        })
    }) != 0
    {
        return Err(invalid());
    }
    if !new.is_empty() || !path.try_exists()? {
        write_merged(&path, name, &old, &new)?;
    }
    Ok(new.len())
}

fn write_merged(path: &Path, name: &str, old: &[u8], new: &[&[u8]]) -> io::Result<()> {
    replace(path, |out| {
        if old.is_empty() {
            out.write_all(tag(name))?;
        } else {
            out.write_all(old)?;
            if tag(name).is_empty() && !old.ends_with(b"\n") {
                out.write_all(b"\n")?;
            }
        }
        write_records(out, name, new)
    })
}

pub(in crate::pipeline) fn merge(dir: &Path, seed: &Path) -> io::Result<()> {
    if !present(seed) {
        return Ok(());
    }
    let marker = dir.join(MARKER);
    let mut stamp = String::new();
    for name in FILES {
        let meta = fs::metadata(seed.join(name))?;
        let time = meta
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        stamp.push_str(&format!("{}:{}\n", meta.len(), time.as_nanos()));
    }
    if present(dir) && fs::read_to_string(&marker).is_ok_and(|s| s == stamp) {
        return Ok(());
    }
    // Publish containers before the pipelines that need them. Retrying
    // after interruption leaves existing bytes and capture order intact.
    for name in FILES {
        let added = merge_one(dir, seed, name)?;
        tracing::info!(name, added, "imported local pipeline list");
    }
    replace(&marker, |out| out.write_all(stamp.as_bytes()))
}

pub(in crate::pipeline) fn repair(dir: &Path) -> io::Result<usize> {
    let mut repaired = 0;
    for name in [SHADERS_FILE, FILE, QUADS_FILE, DRAWN_FILE] {
        let path = dir.join(name);
        if !path.try_exists()? {
            continue;
        }
        let bytes = fs::read(&path)?;
        let mut valid = Vec::new();
        let bad = records(name, &bytes, |b| {
            if key(name, b).is_none() {
                return false;
            }
            valid.push(b);
            true
        });
        println!("{name}: {} valid records, {bad} damaged", valid.len());
        if bad != 0 {
            super::super::cache::backup(&path)?;
            let marker = dir.join(MARKER);
            if marker.try_exists()? {
                fs::remove_file(marker)?;
            }
            replace(&path, |out| {
                out.write_all(tag(name))?;
                write_records(out, name, &valid)
            })?;
            repaired += bad;
        }
    }
    Ok(repaired)
}

#[cfg(test)]
#[test]
fn repair_keeps_good_records_after_a_bad_one_and_backs_up_the_original() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("vodka-repair-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join(FILE);
    let mut body = vec![1, 5];
    body.extend_from_slice(&42u64.to_le_bytes());
    body.push(0);
    let mut data = TAG.to_vec();
    write_records(&mut data, FILE, &[&body, b"bad", &body])?;
    data.extend_from_slice(&[8, 0]);
    fs::write(&path, &data)?;
    assert_eq!(repair(&dir)?, 2);
    let copy = fs::read_dir(dir.join("repair-backups"))?
        .next()
        .unwrap()?
        .path();
    assert_eq!(fs::read(copy)?, data);
    assert_eq!(repair(&dir)?, 0);
    assert_eq!(count(&dir)?, 2);
    fs::remove_dir_all(dir)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_counts_complete_records_across_buffer_boundaries() -> io::Result<()> {
        let mut bytes = TAG.to_vec();
        write_records(&mut bytes, FILE, &[b"first", b"", b"", b"another record", b"first"])?;
        bytes.extend_from_slice(&u32::MAX.to_le_bytes());
        bytes.extend_from_slice(b"torn");
        for end in 0..=bytes.len() {
            let data = &bytes[..end];
            let mut expected = 0;
            records(FILE, data, |body| {
                expected += usize::from(!body.is_empty());
                true
            });
            for capacity in [1, 3, 11, 128] {
                let reader = BufReader::with_capacity(capacity, data);
                assert_eq!(count_records(reader)?, expected, "end={end}, capacity={capacity}");
            }
        }
        assert_eq!(count_records(bytes.as_slice())?, 3);
        bytes[0] ^= 1;
        assert_eq!(count_records(bytes.as_slice())?, 0);
        Ok(())
    }

    #[test]
    fn status_does_not_create_a_missing_list() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("vodka-status-{}", std::process::id()));
        fs::create_dir(&dir)?;
        assert_eq!(count(&dir)?, 0);
        fs::remove_dir(dir)
    }

    #[test]
    fn local_order_survives_duplicates_and_repeated_imports() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("vodka-seed-{}", std::process::id()));
        let seed = root.join("seed");
        fs::create_dir_all(&seed)?;
        let local = root.join(QUADS_FILE);
        let a = "a".repeat(32);
        let b = "b".repeat(32);
        fs::write(&local, &a)?;
        fs::write(seed.join(QUADS_FILE), format!("{b}\r\n{a}\n{b}"))?;
        assert_eq!(merge_one(&root, &seed, QUADS_FILE)?, 1);
        assert_eq!(merge_one(&root, &seed, QUADS_FILE)?, 0);
        assert_eq!(fs::read_to_string(&local)?, format!("{a}\n{b}\n"));
        fs::write(seed.join(QUADS_FILE), "invalid")?;
        assert!(merge_one(&root, &seed, QUADS_FILE).is_err());
        assert_eq!(fs::read_to_string(&local)?, format!("{a}\n{b}\n"));
        fs::remove_dir_all(root)
    }
}
