//! Append-only GetCachedBlob storage. Each page begins with a directory,
//! so opening a pack reads only the index pages. Publish a slot after its
//! payload. A killed writer leaves an unreferenced tail for the next write.
//! Writers lock a side file as locking the pack on Windows blocks reads too.
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Mutex, RwLock};

type Key = [u8; 16];
const MAGIC: &[u8; 8] = b"VODKAP01";
const SLOT: usize = 56;
const SLOTS: usize = 4096;
const PAGE: u64 = (SLOTS * SLOT) as u64;
const LIMIT: u64 = 256 << 20;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "bad pipeline pack, run vodka cache check",
    )
}

#[derive(Clone, Copy)]
struct Span {
    at: u64,
    len: u64,
    hash: Key,
}

impl Span {
    fn encode(self, key: Key) -> [u8; SLOT] {
        let mut slot = [0; SLOT];
        slot[..16].copy_from_slice(&key);
        slot[16..24].copy_from_slice(&self.at.to_le_bytes());
        slot[24..32].copy_from_slice(&self.len.to_le_bytes());
        slot[32..48].copy_from_slice(&self.hash);
        let sum = blake3::hash(&slot[..48]);
        slot[48..].copy_from_slice(&sum.as_bytes()[..8]);
        slot
    }

    fn decode(slot: &[u8]) -> io::Result<(Key, Self)> {
        if slot[48..] != blake3::hash(&slot[..48]).as_bytes()[..8] {
            return Err(invalid());
        }
        Ok((
            slot[..16].try_into().unwrap(),
            Self {
                at: u64::from_le_bytes(slot[16..24].try_into().unwrap()),
                len: u64::from_le_bytes(slot[24..32].try_into().unwrap()),
                hash: slot[32..48].try_into().unwrap(),
            },
        ))
    }

    fn read(self, file: &mut File) -> io::Result<Vec<u8>> {
        file.seek(SeekFrom::Start(self.at))?;
        let mut buf = vec![0; self.len as usize];
        file.read_exact(&mut buf)?;
        if blake3::hash(&buf).as_bytes()[..16] != self.hash {
            return Err(invalid());
        }
        Ok(buf)
    }
}

struct Tail {
    page: u64,
    used: usize,
    end: u64,
}

impl Tail {
    fn start() -> Self {
        Self {
            page: 8,
            used: 0,
            end: 8 + PAGE,
        }
    }

    fn slot(&self) -> u64 {
        self.page + (self.used * SLOT) as u64
    }

    // Read pages in bulk on startup. When catching up with another warm
    // worker the common case is a single empty slot.
    fn follow(
        &mut self,
        file: &mut File,
        mut add: impl FnMut(Key, Span),
        bulk: bool,
    ) -> io::Result<()> {
        let size = file.metadata()?.len();
        let mut buf = vec![0; if bulk { PAGE as usize } else { SLOT }];
        loop {
            if self.used == SLOTS {
                if size == self.end {
                    return Ok(());
                }
                if size < self.end + PAGE {
                    return Err(invalid());
                }
                self.page = self.end;
                self.end += PAGE;
                self.used = 0;
            }
            if self.end > size {
                return Err(invalid());
            }
            file.seek(SeekFrom::Start(self.slot()))?;
            let count = buf.len().min((SLOTS - self.used) * SLOT);
            file.read_exact(&mut buf[..count])?;
            for slot in buf[..count].chunks_exact(SLOT) {
                if slot == [0; SLOT] {
                    if bulk && buf[(self.used + 1) * SLOT..count].iter().any(|&b| b != 0) {
                        return Err(invalid());
                    }
                    return Ok(());
                }
                let (key, span) = Span::decode(slot)?;
                if span.at != self.end
                    || !(1..=LIMIT).contains(&span.len)
                    || span.len > size - self.end
                {
                    return Err(invalid());
                }
                self.end += span.len;
                self.used += 1;
                add(key, span);
            }
        }
    }

    fn append(&mut self, file: &mut File, key: Key, blob: &[u8]) -> io::Result<Span> {
        if !(1..=LIMIT).contains(&(blob.len() as u64)) {
            return Err(invalid());
        }
        if self.used == SLOTS {
            file.seek(SeekFrom::Start(self.end))?;
            file.write_all(&vec![0; PAGE as usize])?;
            self.page = self.end;
            self.end += PAGE;
            self.used = 0;
        }
        let span = Span {
            at: self.end,
            len: blob.len() as u64,
            hash: blake3::hash(blob).as_bytes()[..16].try_into().unwrap(),
        };
        file.seek(SeekFrom::Start(span.at))?;
        file.write_all(blob)?;
        file.seek(SeekFrom::Start(self.slot()))?;
        file.write_all(&span.encode(key))?;
        self.used += 1;
        self.end += span.len;
        Ok(span)
    }
}

struct Writer {
    file: File,
    lock: File,
    tail: Tail,
}

pub(super) struct Pack {
    index: RwLock<HashMap<Key, Span>>,
    reader: Mutex<File>,
    writer: Mutex<Writer>,
}

fn scan(file: &mut File, salvage: bool) -> io::Result<(Tail, HashMap<Key, Span>, bool)> {
    let mut magic = [0; 8];
    file.rewind()?;
    file.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(invalid());
    }
    let mut index = HashMap::new();
    let mut tail = Tail::start();
    let result = tail.follow(
        file,
        |k, s| {
            index.insert(k, s);
        },
        true,
    );
    if let Err(e) = result {
        if salvage && e.kind() == io::ErrorKind::InvalidData {
            return Ok((tail, index, true));
        }
        return Err(e);
    }
    let dirty = tail.end != file.metadata()?.len();
    Ok((tail, index, dirty))
}

fn initialize(file: &mut File) -> io::Result<Tail> {
    file.write_all(MAGIC)?;
    file.write_all(&vec![0; PAGE as usize])?;
    Ok(Tail::start())
}

pub(super) fn count(path: &Path) -> io::Result<usize> {
    Ok(scan(&mut File::open(path)?, false)?.1.len())
}

impl Pack {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        let open = |path: &Path| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
        };
        let lock = open(&path.with_extension("lock"))?;
        lock.lock()?;
        let mut file = open(path)?;
        if file.metadata()?.len() == 0 {
            initialize(&mut file)?;
        }
        let (tail, index, _) = scan(&mut file, false)?;
        lock.unlock()?;
        Ok(Self {
            index: RwLock::new(index),
            reader: Mutex::new(File::open(path)?),
            writer: Mutex::new(Writer { file, lock, tail }),
        })
    }

    pub(super) fn contains(&self, key: &Key) -> bool {
        self.index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(key)
    }

    pub(super) fn forget(&self, key: &Key) {
        self.index
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    pub(super) fn read(&self, key: &Key) -> io::Result<Option<Vec<u8>>> {
        let span = self
            .index
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .copied();
        span.map(|s| s.read(&mut self.reader.lock().unwrap_or_else(|e| e.into_inner())))
            .transpose()
    }

    pub(super) fn put(&self, key: Key, blob: &[u8], replace: bool) -> io::Result<()> {
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let Writer { file, lock, tail } = &mut *writer;
        lock.lock()?;
        let result = (|| {
            tail.follow(
                file,
                |k, s| {
                    self.index
                        .write()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(k, s);
                },
                false,
            )?;
            if replace || !self.contains(&key) {
                let span = tail.append(file, key, blob)?;
                self.index
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(key, span);
            }
            Ok(())
        })();
        lock.unlock()?;
        result
    }
}

// Only old VODKA buckets and exact hex filenames are cache entries.
// Ignore unrelated files, subdirectories and reparse points.
pub(super) fn legacy(dir: &Path) -> io::Result<Vec<(Key, std::path::PathBuf)>> {
    use std::os::windows::fs::MetadataExt;
    let mut files = Vec::new();
    if !dir.try_exists()? || dir.symlink_metadata()?.file_attributes() & 0x400 != 0 {
        return Ok(files);
    }
    for bucket in std::fs::read_dir(dir)? {
        let bucket = bucket?;
        let prefix = bucket.file_name();
        let Some([hi]) = super::blobs::parse_hex(prefix.to_str().unwrap_or("")) else {
            continue;
        };
        if !bucket.file_type()?.is_dir() || bucket.metadata()?.file_attributes() & 0x400 != 0 {
            continue;
        }
        for item in std::fs::read_dir(bucket.path())? {
            let item = item?;
            let mut key = [hi; 16];
            let Some(suffix) =
                super::blobs::parse_hex::<15>(item.file_name().to_str().unwrap_or(""))
            else {
                continue;
            };
            if !item.file_type()?.is_file() || item.metadata()?.file_attributes() & 0x400 != 0 {
                continue;
            }
            key[1..].copy_from_slice(&suffix);
            files.push((key, item.path()));
        }
    }
    files.sort_unstable();
    Ok(files)
}

pub(super) fn old_payload(path: &Path) -> io::Result<Option<Vec<u8>>> {
    if path.metadata()?.len() > LIMIT + 32 {
        return Ok(None);
    }
    let bytes = std::fs::read(path)?;
    Ok(super::blobs::validated_payload(&bytes).map(<[u8]>::to_vec))
}

// Do not expose a partial migration to workers. Verify from disk before
// retiring any old file. Unknown and damaged files are left for cache check.
pub(super) fn migrate(dir: &Path, path: &Path) -> io::Result<usize> {
    let files = legacy(dir)?;
    if files.is_empty() {
        return Ok(0);
    }
    let tmp = path.with_extension(format!("{}.part", std::process::id()));
    let mut output = File::create_new(&tmp)?;
    let result = (|| {
        let mut tail = initialize(&mut output)?;
        let mut migrated = Vec::new();
        // Overlap Windows file opens with the sequential pack writer.
        // One small queue bounds the number of outstanding payloads. The
        // receiver is dropped on write failure before we join the readers.
        std::thread::scope(|scope| -> io::Result<()> {
            let readers = std::thread::available_parallelism()
                .map_or(2, usize::from)
                .min(6)
                .min(files.len());
            let (tx, rx) = std::sync::mpsc::sync_channel(readers);
            for chunk in files.chunks(files.len().div_ceil(readers)) {
                let tx = tx.clone();
                std::thread::Builder::new().spawn_scoped(scope, move || {
                    for (key, file) in chunk {
                        if tx.send((*key, file, old_payload(file))).is_err() {
                            break;
                        }
                    }
                })?;
            }
            drop(tx);
            for (n, (key, file, payload)) in rx.into_iter().enumerate() {
                if let Some(bytes) = payload? {
                    tail.append(&mut output, key, &bytes)?;
                    migrated.push((key, file));
                }
                if (n + 1).is_multiple_of(10_000) {
                    tracing::info!(
                        processed = n + 1,
                        total = files.len(),
                        "pipeline pack: importing legacy entries"
                    );
                }
            }
            Ok(())
        })?;
        output.sync_all()?;
        drop(output);
        let mut check = File::open(&tmp)?;
        let (_, index, dirty) = scan(&mut check, false)?;
        if dirty || index.len() != migrated.len() {
            return Err(invalid());
        }
        for (key, _) in &migrated {
            index.get(key).ok_or_else(invalid)?.read(&mut check)?;
        }
        drop(check);
        std::fs::rename(&tmp, path)?;
        let mut buckets = std::collections::HashSet::new();
        for (_, file) in &migrated {
            if std::fs::remove_file(file).is_ok()
                && let Some(bucket) = file.parent()
            {
                buckets.insert(bucket);
            }
        }
        for bucket in buckets {
            use std::os::windows::fs::MetadataExt;
            if bucket
                .symlink_metadata()
                .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
            {
                let _ = std::fs::remove_dir(bucket);
            }
        }
        let _ = std::fs::remove_dir(dir);
        Ok(migrated.len())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}

// Independently checksummed directory slots contain absolute offsets.
// Recover later entries after a corrupt or zeroed slot without trusting
// its length. If the final slot of a full page is lost the next page's
// address is unknown, so stop there and keep the original backup.
fn recover_index(file: &mut File) -> io::Result<HashMap<Key, Span>> {
    let size = file.metadata()?.len();
    let mut index = HashMap::new();
    let mut page = 8;
    let mut buf = vec![0; PAGE as usize];
    while page + PAGE <= size {
        file.seek(SeekFrom::Start(page))?;
        file.read_exact(&mut buf)?;
        let mut end = page + PAGE;
        let mut next = None;
        for (i, slot) in buf.chunks_exact(SLOT).enumerate() {
            let Ok((key, span)) = Span::decode(slot) else {
                continue;
            };
            if span.at < end
                || !(1..=LIMIT).contains(&span.len)
                || span.len > size.saturating_sub(span.at)
            {
                continue;
            }
            index.insert(key, span);
            end = span.at + span.len;
            if i + 1 == SLOTS {
                next = Some(end);
            }
        }
        let Some(n) = next else { break };
        page = n;
    }
    Ok(index)
}

pub(super) fn repair(path: &Path) -> io::Result<(usize, usize)> {
    let mut file = File::open(path)?;
    let (index, dirty) = match scan(&mut file, true) {
        Ok((_, _, true)) => (recover_index(&mut file)?, true),
        Ok((_, index, false)) => (index, false),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
            ) =>
        {
            (HashMap::new(), true)
        }
        Err(e) => return Err(e),
    };
    let mut spans: Vec<_> = index.into_iter().collect();
    spans.sort_unstable_by_key(|(_, s)| s.at);
    let mut valid = Vec::with_capacity(spans.len());
    let mut bad = usize::from(dirty);
    for (key, span) in spans {
        match span.read(&mut file) {
            Ok(_) => valid.push((key, span)),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
                ) =>
            {
                bad += 1
            }
            Err(e) => return Err(e),
        }
    }
    if bad != 0 {
        super::cache::backup(path)?;
        let temp = path.with_extension(format!("{}.part", std::process::id()));
        let mut out = File::create_new(&temp)?;
        let result = (|| {
            let mut tail = initialize(&mut out)?;
            for &(key, span) in &valid {
                tail.append(&mut out, key, &span.read(&mut file)?)?;
            }
            out.sync_all()?;
            drop((out, file));
            std::fs::rename(&temp, path)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        result?;
    }
    Ok((valid.len(), bad))
}

#[cfg(test)]
#[test]
fn damaged_payload_does_not_discard_its_neighbours() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("vodka-bad-pack-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("example.pack");
    let p = Pack::open(&path)?;
    for k in 0..3 {
        p.put([k; 16], &[k; 64], false)?;
    }
    drop(p);
    let mut f = OpenOptions::new().write(true).open(&path)?;
    f.seek(SeekFrom::Start(8 + PAGE + 64))?;
    f.write_all(b"oops")?;
    drop(f);
    assert_eq!(repair(&path)?, (2, 1));
    assert_eq!(repair(&path)?, (2, 0));
    let p = Pack::open(&path)?;
    assert_eq!(p.read(&[2; 16])?, Some(vec![2; 64]));
    assert!(p.read(&[1; 16])?.is_none());
    drop(p);
    let mut f = OpenOptions::new().write(true).open(&path)?;
    f.seek(SeekFrom::Start(8))?;
    f.write_all(&[0; SLOT])?;
    drop(f);
    assert_eq!(repair(&path)?, (1, 1));
    let p = Pack::open(&path)?;
    assert_eq!(p.read(&[2; 16])?, Some(vec![2; 64]));
    drop(p);
    std::fs::remove_dir_all(dir)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_workers_cross_a_page_and_resume_after_a_torn_write() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("vodka-{}.pack", std::process::id()));
        let a = Pack::open(&path)?;
        let b = Pack::open(&path)?;
        for i in 0..SLOTS + 3 {
            let writer = if i % 2 == 0 { &a } else { &b };
            writer.put((i as u128).to_le_bytes(), &i.to_le_bytes(), false)?;
        }
        drop((a, b));
        OpenOptions::new()
            .append(true)
            .open(&path)?
            .write_all(b"partial")?;
        let p = Pack::open(&path)?;
        p.put([0; 16], b"replacement", true)?;
        drop(p);
        let p = Pack::open(&path)?;
        assert_eq!(p.read(&[0; 16])?.unwrap(), b"replacement");
        assert_eq!(
            p.read(&(SLOTS as u128).to_le_bytes())?.unwrap(),
            SLOTS.to_le_bytes()
        );
        assert_eq!(count(&path)?, SLOTS + 3);
        drop(p);
        std::fs::remove_file(path.with_extension("lock"))?;
        std::fs::remove_file(path)
    }
}
