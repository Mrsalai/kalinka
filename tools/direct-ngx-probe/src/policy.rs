use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug)]
pub struct Config {
    pub ngx_core: PathBuf,
    pub model_dir: PathBuf,
    pub output_dir: PathBuf,
    pub frames: u32,
    pub generated: u32,
}

pub fn parse(args: &[String]) -> Result<Config, String> {
    let mut values = BTreeMap::new();
    let (pairs, remainder) = args.as_chunks::<2>();
    for pair in pairs {
        let key = pair[0].as_str();
        if ![
            "--ngx-core",
            "--model-dir",
            "--output-dir",
            "--frames",
            "--generated",
        ]
        .contains(&key)
        {
            return Err(format!("unknown option {key}"));
        }
        if values.insert(key, pair[1].as_str()).is_some() {
            return Err(format!("duplicate option {key}"));
        }
    }
    if !remainder.is_empty() {
        return Err("each option needs a value".into());
    }
    let required = |key| {
        values
            .get(key)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| format!("missing {key}"))
    };
    let ngx_core = required("--ngx-core")?;
    let model_dir = required("--model-dir")?;
    let output_dir = required("--output-dir")?;
    if !ngx_core.is_absolute() || !model_dir.is_absolute() {
        return Err("NGX core and model directory must be absolute paths".into());
    }
    let number = |key, default: u32, low, high| -> Result<u32, String> {
        let n = match values.get(key) {
            Some(v) => v.parse::<u32>().map_err(|_| format!("invalid {key}"))?,
            None => default,
        };
        if !(low..=high).contains(&n) {
            return Err(format!("{key} must be in {low}..={high}"));
        }
        Ok(n)
    };
    Ok(Config {
        ngx_core,
        model_dir,
        output_dir,
        frames: number("--frames", 3, 2, 8)?,
        generated: number("--generated", 1, 1, HARD_MAX_GENERATED)?,
    })
}

/// Strip GPU row alignment and alpha from a fence-completed RGBA8 readback.
pub fn ppm_rgb(width: usize, height: usize, pitch: usize, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let row = width.checked_mul(4).ok_or("row overflow")?;
    let size = pitch.checked_mul(height).ok_or("image overflow")?;
    if width == 0 || height == 0 || pitch < row || bytes.len() < size {
        return Err("invalid RGBA readback layout".into());
    }
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    for y in 0..height {
        for pixel in bytes[y * pitch..y * pitch + row].as_chunks::<4>().0 {
            out.extend_from_slice(&pixel[..3]);
        }
    }
    Ok(out)
}

pub const HARD_MAX_GENERATED: u32 = 3;

/// Clamp a user request to both the feature's reported maximum and NGX's supported MFG ceiling.
pub fn bounded_count(requested: u32, capability_max: u32) -> u32 {
    requested.min(capability_max).min(HARD_MAX_GENERATED)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_requires_paths_and_rejects_unknown_duplicate_or_unbounded_arguments() {
        let absolute = std::env::temp_dir().to_string_lossy().into_owned();
        let args = [
            "--ngx-core",
            &absolute,
            "--model-dir",
            &absolute,
            "--output-dir",
            &absolute,
        ];
        let cfg = parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        assert_eq!((cfg.frames, cfg.generated), (3, 1));
        assert!(parse(&[]).is_err());
        for extra in [
            vec!["--generated", "0"],
            vec!["--generated", "4"],
            vec!["--frames", "1"],
            vec!["--frames", "9"],
            vec!["--frames", "NaN"],
            vec!["--unknown", "1"],
            vec!["--ngx-core", &absolute],
            vec!["--frames"],
        ] {
            let all: Vec<_> = args
                .iter()
                .chain(extra.iter())
                .map(|s| s.to_string())
                .collect();
            assert!(parse(&all).is_err(), "{extra:?}");
        }
    }

    #[test]
    fn ppm_readback_strips_row_padding_and_alpha_and_checks_lengths() {
        let rgba = [10, 20, 30, 255, 40, 50, 60, 255, 99, 99, 99, 99];
        let ppm = ppm_rgb(2, 1, 12, &rgba).unwrap();
        assert_eq!(ppm, b"P6\n2 1\n255\n\x0a\x14\x1e\x28\x32\x3c");
        assert!(ppm_rgb(2, 1, 7, &rgba).is_err());
        assert!(ppm_rgb(2, 2, 12, &rgba).is_err());
        assert!(ppm_rgb(0, 1, 12, &rgba).is_err());
    }

    #[test]
    fn requested_generation_is_bounded_by_capability_and_hard_maximum() {
        assert_eq!(bounded_count(9, 2), 2);
        assert_eq!(bounded_count(2, 9), 2);
        assert_eq!(bounded_count(0, 3), 0);
        assert_eq!(bounded_count(9, 99), 3);
    }
}
