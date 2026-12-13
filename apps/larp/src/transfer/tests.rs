use super::*;
use std::io::Cursor;

fn game() -> Game {
    Game {
        title_id: "12345678".into(),
        executable_blake3: "a".repeat(64),
    }
}

fn source(dir: &Path) -> Result<Manifest> {
    fs::write(dir.join(FILES[0]), b"containers")?;
    fs::write(dir.join(FILES[1]), b"pipelines")?;
    fs::write(dir.join("settings.ini"), b"private")?;
    fs::write(dir.join("pipelines-local.pack"), b"machine-specific")?;
    let staged = TempDir::new()?;
    let files = snapshot(dir, staged.path())?;
    assert_eq!(fs::read_dir(staged.path())?.count(), 3);
    fs::write(dir.join(FILES[2]), b"")?;
    Ok(Manifest {
        format: FORMAT.into(),
        version: VERSION,
        game: game(),
        files,
    })
}

fn bytes(dir: &Path, manifest: &Manifest) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    write_zip(&mut out, dir, manifest)?;
    Ok(out.into_inner())
}

fn unpack(data: &[u8], dir: &Path, game: &Game) -> Result<()> {
    read_zip(Cursor::new(data), data.len() as u64, dir, game)
}

#[test]
fn round_trip_writes_only_portable_inputs_even_when_no_quads_were_recorded() -> Result<()> {
    let dir = TempDir::new()?;
    let m = source(dir.path())?;
    let zip = bytes(dir.path(), &m)?;
    let dest = TempDir::new()?;
    unpack(&zip, dest.path(), &game())?;
    assert_eq!(fs::read_dir(dest.path())?.count(), 3);
    for name in FILES {
        assert_eq!(
            fs::read(dest.path().join(name))?,
            fs::read(dir.path().join(name))?
        );
    }
    Ok(())
}

#[test]
fn wrong_title_or_executable_unsupported_version_and_truncation_are_rejected() -> Result<()> {
    let dir = TempDir::new()?;
    let mut m = source(dir.path())?;
    let zip = bytes(dir.path(), &m)?;
    let dest = TempDir::new()?;
    for other in [
        Game {
            title_id: "87654321".into(),
            ..game()
        },
        Game {
            executable_blake3: "b".repeat(64),
            ..game()
        },
    ] {
        assert!(unpack(&zip, dest.path(), &other).is_err());
    }
    m.version += 1;
    assert!(unpack(&bytes(dir.path(), &m)?, dest.path(), &game()).is_err());
    assert!(unpack(&zip[..zip.len() - 1], dest.path(), &game()).is_err());
    assert_eq!(fs::read_dir(dest.path())?.count(), 0);
    Ok(())
}

// Produce a structurally valid ZIP with deliberately mismatched metadata.
// An import checks the payload even if the ZIP's own CRC is valid.
fn altered(info: &Manifest, filenames: [&str; 3]) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    writer.start_file(MANIFEST, opt)?;
    serde_json::to_writer(&mut writer, info)?;
    for (name, body) in filenames.into_iter().zip(["containers", "pipelines", ""]) {
        writer.start_file(name, opt)?;
        writer.write_all(body.as_bytes())?;
    }
    Ok(writer.finish()?.into_inner())
}

#[test]
fn foreign_names_fake_sizes_and_bad_digests_never_touch_local_files() -> Result<()> {
    let tmp = TempDir::new()?;
    let dir = tmp.path();
    let mut m = source(dir)?;
    let dest = TempDir::new_in(dir)?;
    for other in [
        "../settings.ini",
        "/absolute",
        "run.cmd",
        "blobs/data",
        "quad-pipelines.txt:extra",
    ] {
        let invalid = altered(&m, [FILES[0], FILES[1], other])?;
        assert!(unpack(&invalid, dest.path(), &game()).is_err());
    }
    assert_eq!(fs::read_dir(dest.path())?.count(), 0);
    m.files[0].bytes = LIMITS[0] + 1;
    assert!(unpack(&altered(&m, FILES)?, dest.path(), &game()).is_err());
    m.files[0].bytes = 10;
    m.files[0].blake3 = "0".repeat(64);
    assert!(unpack(&altered(&m, FILES)?, dest.path(), &game()).is_err());
    assert_eq!(fs::read(dir.join("settings.ini"))?, b"private");
    assert_eq!(fs::read(dir.join(FILES[0]))?, b"containers");
    Ok(())
}

#[test]
fn a_preexisting_destination_is_not_replaced() -> Result<()> {
    let tmp = TempDir::new()?;
    let path = tmp.path().join("existing.zip");
    fs::write(&path, b"my file")?;
    assert!(export(tmp.path(), &path, game()).is_err());
    assert_eq!(fs::read(&path)?, b"my file");
    Ok(())
}

#[test]
fn length_is_checked_while_streaming_in_both_directions() {
    assert!(copy_exact(&b"123"[..], Vec::new(), 2).is_err());
    assert!(copy_exact(&b"1"[..], Vec::new(), 2).is_err());
    assert!(copy_exact(&b"x"[..], Vec::new(), 0).is_err());
    assert!(copy_exact(&b""[..], Vec::new(), 0).is_ok());
}
