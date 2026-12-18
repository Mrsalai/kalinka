//! The title's textures, untiled and packed once for DirectStorage
//! (`larp_formats::texpack`), as part of the startup or by `vodka
//! prepare-textures`. `LARP_TEXTURE_PACKS=<folder>` turns it on.
//!
//! An archive has one pack. A finished pack made from the same archive is
//! left as it is; one a run was stopped in is made again. Each unit is
//! unpacked again and compared before it is kept: the card reports nothing
//! for damaged data. A texture that cannot be packed is left out, and the
//! archive serves it.

use std::fs::File;
use std::os::windows::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use larp_formats::texpack::{FORMAT, HEADER, Pack, Source, Texture, Unit, untile};
use larp_formats::ttpf::{Archive, Block};
use larp_gpu::dstor::{Codec, packing};

/// Packed bytes a worker reads at once.
const JOB: u64 = 4 << 20;
/// Free space the packs leave on their drive.
const KEEP_FREE: u64 = 10 << 30;

/// The folder the packs are kept in; none: they are off.
pub fn folder() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| std::env::var_os("LARP_TEXTURE_PACKS").filter(|v| !v.is_empty() && v != "0").map(Into::into))
        .clone()
}

fn crc(bytes: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(0, bytes)
}

fn read_at(file: &File, out: &mut [u8], at: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < out.len() {
        match file.seek_read(&mut out[done..], at + done as u64)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => done += n,
        }
    }
    Ok(())
}

fn write_at(file: &File, bytes: &[u8], at: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < bytes.len() {
        match file.seek_write(&bytes[done..], at + done as u64)? {
            0 => return Err(std::io::ErrorKind::WriteZero.into()),
            n => done += n,
        }
    }
    Ok(())
}

fn archives(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            archives(&path, out);
        } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttpf")) {
            out.push(path);
        }
    }
}

/// The pack's path for an archive of the title's folder.
pub fn pack_path(dir: &Path, game: &Path, archive: &Path) -> PathBuf {
    dir.join(larp_gpu::texload::name_of(&archive.strip_prefix(game).unwrap_or(archive).to_string_lossy()))
}

/// What a pack of the archive is made from now, and its table.
fn source_of(file: &File) -> std::io::Result<(Source, Archive)> {
    let meta = file.metadata()?;
    let mut hash = blake3::Hasher::new();
    let archive = Archive::read(meta.file_size(), |at, out| {
        read_at(file, out, at)?;
        hash.update(&at.to_le_bytes());
        hash.update(out);
        Ok(())
    })?;
    let source = Source { len: meta.file_size(), time: meta.last_write_time(), hash: *hash.finalize().as_bytes() };
    Ok((source, archive))
}

/// Whether the pack at `path` is whole and made from `source`.
fn made(path: &Path, source: &Source) -> bool {
    let Ok(file) = File::open(path) else { return false };
    let mut head = [0u8; HEADER];
    read_at(&file, &mut head, 0).is_ok()
        && file.metadata().is_ok_and(|m| Pack::source_of(&head, m.file_size(), crc) == Some(*source))
}

/// Makes the file at `path` anew, and no other program may write it
/// meanwhile: a second run on the same folder leaves the pack to the first.
fn create_alone(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    let file = File::options().write(true).create(true).truncate(false).share_mode(FILE_SHARE_READ).open(path)?;
    file.set_len(0)?;
    Ok(file)
}

/// An archive being packed.
struct Work {
    name: String,
    file: File,
    archive: Archive,
    source: Source,
    /// Its textures by position, and where each one's bytes end.
    order: Vec<(u32, u64)>,
    path: PathBuf,
    out: OnceLock<Option<File>>,
    end: AtomicU64,
    left: AtomicUsize,
    failed: AtomicBool,
    made: Mutex<Vec<(usize, Vec<Unit>)>>,
}

impl Work {
    fn part(&self) -> PathBuf {
        self.path.with_extension("part")
    }
    fn out(&self) -> Option<&File> {
        self.out
            .get_or_init(|| match create_alone(&self.part()) {
                Ok(f) => Some(f),
                Err(error) => {
                    tracing::warn!(%error, path = %self.part().display(), "texture packs: a pack could not be made");
                    None
                }
            })
            .as_ref()
    }
    fn blocks(&self, texture: usize) -> &[Block] {
        let (index, end) = self.order[texture];
        self.archive.blocks_in(self.archive.records[index as usize].position(), end)
    }

    /// Writes the index, then the header: a pack without one is not whole.
    fn finish(&self) -> std::io::Result<()> {
        let Some(out) = self.out() else { return Err(std::io::ErrorKind::NotFound.into()) };
        let mut made = std::mem::take(&mut *self.made.lock().unwrap_or_else(|e| e.into_inner()));
        made.sort_unstable_by_key(|m| m.0);
        let mut pack = Pack { source: self.source, ..Default::default() };
        for (texture, units) in made {
            let record = self.archive.records[self.order[texture].0 as usize];
            pack.textures.push(Texture { record, first: pack.units.len() as u32, units: units.len() as u32 });
            pack.units.extend(units);
        }
        let end = self.end.load(Relaxed);
        let (index, head) = pack.encode(end, crc);
        write_at(out, &index, end)?;
        out.sync_data()?;
        write_at(out, &head, 0)?;
        out.sync_all()?;
        Ok(())
    }
}

/// What a pass did.
#[derive(Default)]
pub struct Summary {
    pub archives: usize,
    /// Packs found whole.
    pub kept: usize,
    pub textures: u64,
    /// Textures left to the archive.
    pub left_out: u64,
    pub source_bytes: u64,
    pub packed_bytes: u64,
    /// Why it stopped early.
    pub stopped: Option<String>,
}

#[derive(Default)]
struct Buffers {
    packed: Vec<u8>,
    texture: Vec<u8>,
    linear: Vec<u8>,
    check: Vec<u8>,
    out: Vec<u8>,
}

/// Packs one texture into `b.out`: its units, placed from its start.
fn pack_texture(work: &Work, texture: usize, from: u64, codec: &Codec, b: &mut Buffers) -> Result<Vec<Unit>, String> {
    let (index, end) = work.order[texture];
    let record = &work.archive.records[index as usize];
    let start = record.position();
    let placed = record.parts().ok_or("a form with no places")?;
    b.texture.clear();
    b.texture.resize((end - start) as usize, 0);
    for block in work.blocks(texture) {
        let source = &b.packed[(block.at - from) as usize..][..block.packed as usize];
        let to = &mut b.texture[(block.position - start) as usize..][..block.size as usize];
        crate::modules::dstorage::unpack_block(block.options, source, to)?;
    }
    let mut units = Vec::with_capacity(placed.parts.len());
    for part in &placed.parts {
        untile(record, &placed, part, &b.texture, &mut b.linear).map_err(|e| format!("not untiled: {e:?}"))?;
        let at = b.out.len();
        let packed = codec.compress(&b.linear, &mut b.out).map_err(|hr| format!("not packed: {hr:#010x}"))?;
        b.check.clear();
        b.check.resize(b.linear.len(), 0xA5);
        let n = codec.decompress(&b.out[at..], &mut b.check).map_err(|hr| format!("not unpacked again: {hr:#010x}"))?;
        if n != b.linear.len() || b.check != b.linear {
            return Err("unpacked to other bytes".into());
        }
        units.push(Unit {
            at: at as u64,
            packed: packed as u32,
            size: b.linear.len() as u32,
            crc: crc(&b.linear),
            entry: part.entry as u8,
            slice: part.slice as u16,
        });
    }
    Ok(units)
}

/// Packs every archive under `game` whose path holds `only` into `dir`.
/// `startup`: below the title's threads, with the pipelines' progress.
pub fn run(game: &Path, dir: &Path, only: &str, threads: Option<usize>, startup: bool) -> Result<Summary, String> {
    let began = std::time::Instant::now();
    let mut paths = Vec::new();
    archives(game, &mut paths);
    paths.retain(|p| only.is_empty() || p.to_string_lossy().to_lowercase().contains(&only.to_lowercase()));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut summary = Summary { archives: paths.len(), ..Default::default() };
    let mut works = Vec::new();
    let mut jobs: Vec<(usize, std::ops::Range<usize>)> = Vec::new();
    for path in paths {
        let name = path.strip_prefix(game).unwrap_or(&path).display().to_string();
        let opened = File::open(&path).and_then(|f| source_of(&f).map(|(s, a)| (f, s, a)));
        let (file, source, archive) = match opened {
            Ok(o) => o,
            Err(error) => {
                tracing::warn!(%error, archive = name, "texture packs: an archive was not read");
                continue;
            }
        };
        let pack = pack_path(dir, game, &path);
        if made(&pack, &source) {
            summary.kept += 1;
            continue;
        }
        let mut order: Vec<(u32, u64)> = (0..archive.records.len() as u32).map(|i| (i, 0)).collect();
        order.sort_by_key(|&(i, _)| archive.records[i as usize].position());
        let mut end = archive.size;
        for (i, e) in order.iter_mut().rev() {
            *e = end;
            end = archive.records[*i as usize].position();
        }
        let work = Work {
            name,
            file,
            archive,
            source,
            order,
            path: pack,
            out: OnceLock::new(),
            end: AtomicU64::new(HEADER as u64),
            left: AtomicUsize::new(0),
            failed: AtomicBool::new(false),
            made: Mutex::new(Vec::new()),
        };
        let (mut from, mut bytes, before) = (0, 0, jobs.len());
        for t in 0..work.order.len() {
            bytes += work.blocks(t).iter().map(|b| u64::from(b.packed)).sum::<u64>();
            if bytes >= JOB || t + 1 == work.order.len() {
                jobs.push((works.len(), from..t + 1));
                (from, bytes) = (t + 1, 0);
            }
        }
        work.left.store(jobs.len() - before, Relaxed);
        works.push(work);
    }
    if works.is_empty() {
        tracing::info!(packs = summary.kept, ms = began.elapsed().as_millis() as u64, "texture packs: all made before");
        return Ok(summary);
    }
    let asked = larp_gpu::dstor::check_places(works.iter().flat_map(|w| w.archive.records.iter().copied()))?;
    drop(Codec::new()?);
    let todo: u64 = works.iter().map(|w| w.source.len).sum();
    let free = crate::modules::storage::disk_free(dir);
    // (A tenth more than the archives, measured; with room to be wrong.)
    let need = todo + todo / 5 + KEEP_FREE;
    if free < need {
        return Err(format!(
            "{} GB are free in {}, and the packs need {} GB with {} GB left over",
            free >> 30,
            dir.display(),
            need >> 30,
            KEEP_FREE >> 30
        ));
    }
    let workers = threads.unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get())).max(1);
    tracing::info!(
        archives = works.len(),
        made_before = summary.kept,
        gb = todo >> 30,
        descriptions = asked,
        workers,
        "texture packs: being made, once"
    );
    if startup {
        packing::begin(todo);
    }
    struct End(bool);
    impl Drop for End {
        fn drop(&mut self) {
            if self.0 {
                packing::end();
            }
        }
    }
    let _end = End(startup);
    let next = AtomicUsize::new(0);
    let (textures, left_out, packed) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let stopped: Mutex<Option<String>> = Mutex::new(None);
    let stop = |why: String| {
        stopped.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(why);
        next.store(usize::MAX / 2, Relaxed);
    };
    let worker = || {
        if startup {
            use windows_sys::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
            };
            // SAFETY: this thread's own handle.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
        }
        let codec = match Codec::new() {
            Ok(c) => c,
            Err(why) => return stop(why),
        };
        let mut b = Buffers::default();
        while let Some((w, range)) = jobs.get(next.fetch_add(1, Relaxed)) {
            let work = &works[*w];
            if crate::modules::storage::disk_free(dir) < KEEP_FREE {
                return stop(format!("less than {} GB are free", KEEP_FREE >> 30));
            }
            let (first, last) = (work.blocks(range.start).first(), work.blocks(range.end - 1).last());
            let (Some(first), Some(last)) = (first, last) else {
                return stop(format!("{}: a texture without blocks", work.name));
            };
            let (from, to) = (first.at, last.at + u64::from(last.packed));
            b.packed.clear();
            b.packed.resize((to - from) as usize, 0);
            if let Err(e) = read_at(&work.file, &mut b.packed, from) {
                return stop(format!("{}: {e}", work.name));
            }
            b.out.clear();
            let mut made = Vec::with_capacity(range.len());
            for t in range.clone() {
                let at = b.out.len();
                let units = pack_texture(work, t, from, &codec, &mut b).unwrap_or_else(|why| {
                    b.out.truncate(at);
                    left_out.fetch_add(1, Relaxed);
                    let record = work.archive.records[work.order[t].0 as usize];
                    tracing::warn!(archive = work.name, ?record, "texture packs: a texture is left to the archive: {why}");
                    Vec::new()
                });
                made.push((t, units));
            }
            let Some(out) = work.out() else { return stop(format!("{} could not be made", work.part().display())) };
            let at = work.end.fetch_add(b.out.len() as u64, Relaxed);
            if let Err(e) = write_at(out, &b.out, at) {
                return stop(format!("{}: {e}", work.part().display()));
            }
            made.iter_mut().flat_map(|m| &mut m.1).for_each(|u| u.at += at);
            work.made.lock().unwrap_or_else(|e| e.into_inner()).append(&mut made);
            textures.fetch_add(range.len() as u64, Relaxed);
            packed.fetch_add(b.out.len() as u64, Relaxed);
            packing::add(to - from);
            if work.left.fetch_sub(1, std::sync::atomic::Ordering::AcqRel) == 1
                && let Err(e) = work.finish()
            {
                work.failed.store(true, Relaxed);
                return stop(format!("{}: {e}", work.path.display()));
            }
        }
    };
    std::thread::scope(|s| {
        for n in 0..workers {
            let spawned = std::thread::Builder::new().name("larp-texture-packs".into()).spawn_scoped(s, worker);
            if let Err(error) = spawned {
                tracing::warn!(%error, n, "texture packs: a worker did not start");
                break;
            }
        }
    });
    // Renamed once their files are closed.
    for mut work in works {
        let whole = *work.left.get_mut() == 0 && !*work.failed.get_mut();
        let part = work.part();
        drop(work.out.take());
        if whole {
            if let Err(error) = std::fs::rename(&part, &work.path) {
                tracing::warn!(%error, path = %part.display(), "texture packs: a pack was not named");
            }
        } else if part.exists() {
            let _ = std::fs::remove_file(&part);
        }
    }
    summary.textures = textures.into_inner();
    summary.left_out = left_out.into_inner();
    summary.packed_bytes = packed.into_inner();
    summary.source_bytes = todo;
    summary.stopped = stopped.into_inner().unwrap_or_else(|e| e.into_inner());
    tracing::info!(
        textures = summary.textures,
        left_out = summary.left_out,
        archives_mb = summary.source_bytes / 1_000_000,
        packs_mb = summary.packed_bytes / 1_000_000,
        seconds = began.elapsed().as_secs(),
        format = FORMAT,
        stopped = summary.stopped.as_deref().unwrap_or("no"),
        "texture packs: done"
    );
    Ok(summary)
}

/// Starts the pass beside the title's start; [`packing`] says when it is
/// over. The packs being off, or failing, changes nothing for the title.
pub fn start(game: PathBuf) {
    let Some(dir) = folder() else { return };
    // Said before the thread runs: the menu must not pass it by.
    packing::begin(0);
    let spawned = std::thread::Builder::new().name("larp-texture-packs".into()).spawn(move || {
        if let Err(why) = run(&game, &dir, "", None, true) {
            tracing::warn!("texture packs: not made, the archives are read as before: {why}");
        }
        // (Those that are whole.)
        larp_gpu::texload::open(&dir);
        packing::end();
    });
    if let Err(error) = spawned {
        packing::end();
        tracing::warn!(%error, "texture packs: no thread to make them");
    }
}
