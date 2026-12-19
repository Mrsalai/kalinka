//! Proton installations already on this machine, so the Linux launcher can
//! offer a list of system Proton versions instead of only a typed path.
//! Mirrors `find_proton` in `linux/common.sh`: Steam's `compatibilitytools.d`
//! (GE-Proton and other pieces) and Steam's own Proton folders, across the
//! Steam prefixes a Linux user may have.

use super::Environment;
use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::HashSet,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProtonVersion {
    pub name: String,
    pub path: PathBuf,
}

/// The Steam directories to scan, in the order `find_proton` checks them.
fn steam_roots(env: &Environment) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(home) = env.home() {
        roots.push(home.join(".local/share/Steam"));
        roots.push(home.join(".steam/root"));
        roots.push(home.join(".steam/steam"));
        roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
    }
    if let Some(data) = env.path("XDG_DATA_HOME").filter(|p| p.is_absolute()) {
        roots.push(data.join("Steam"));
    }
    roots.push(PathBuf::from("/usr/share/steam"));
    roots
}

/// `GE-Proton<major>-<minor>`, the only names whose versions are compared.
fn ge_version(name: &str) -> Option<(u32, u32)> {
    let rest = name.strip_prefix("GE-Proton")?;
    let mut parts = rest.split(['-', '.']);
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// A Proton tool folder ships an executable `proton` launcher script; the
/// shell's `find_proton` and the launcher's `check_path` both rely on it.
fn usable(dir: &Path) -> bool {
    match std::fs::metadata(dir.join("proton")) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
}

/// Every usable Proton install under `roots`, one entry per real directory
/// (`PROTONPATH` first, then newest GE-Proton, other compat tools, Proton
/// Experimental, then Steam's remaining Proton folders). Keeps the order
/// `find_proton` prefers so the first entry is the automatic choice.
pub(crate) fn discover_from(roots: &[PathBuf], protonpath: Option<&Path>) -> Vec<ProtonVersion> {
    type Key = (u8, Reverse<u32>, Reverse<u32>, String);
    let mut keyed: Vec<(Key, ProtonVersion)> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut add = |dir: &Path, kind: u8, ge: Option<(u32, u32)>| {
        if !usable(dir) {
            return;
        }
        let path = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
        // `Environment::expand` rejects a colon in a path, so such a directory
        // could be picked from the list and then fail on save.
        if path.to_string_lossy().contains(':') {
            return;
        }
        if !seen.insert(path.clone()) {
            return;
        }
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Proton".to_owned());
        let (major, minor) = ge.unwrap_or((0, 0));
        keyed.push(((kind, Reverse(major), Reverse(minor), name.to_lowercase()), ProtonVersion { name, path }));
    };
    if let Some(dir) = protonpath.filter(|p| p.is_absolute()) {
        add(dir, 0, None);
    }
    for root in roots {
        for dir in subdirs(&root.join("compatibilitytools.d")) {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.starts_with("GE-Proton") {
                match ge_version(&name) {
                    Some(version) => add(&dir, 1, Some(version)),
                    None => add(&dir, 2, None),
                }
            } else {
                add(&dir, 2, None);
            }
        }
        for dir in subdirs(&root.join("steamapps/common")) {
            let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name == "Proton - Experimental" {
                add(&dir, 3, None);
            } else if name.starts_with("Proton") {
                add(&dir, 4, None);
            }
        }
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.into_iter().map(|(_, version)| version).collect()
}

/// Installed Proton versions on this machine, in preferred order.
pub(crate) fn discover(env: &Environment) -> Vec<ProtonVersion> {
    let roots = steam_roots(env);
    discover_from(&roots, env.path("PROTONPATH").as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::ffi::OsString;

    fn tool(root: &Path, group: &str, name: &str, executable: bool) -> PathBuf {
        let dir = root.join(group).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let proton = dir.join("proton");
        std::fs::write(&proton, "#!/bin/sh\n").unwrap();
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(&proton, std::fs::Permissions::from_mode(mode)).unwrap();
        dir
    }

    fn env(home: &Path) -> Environment {
        Environment(BTreeMap::from([
            (OsString::from("HOME"), home.as_os_str().to_owned()),
            (OsString::from("PATH"), OsString::from("/usr/bin")),
        ]))
    }

    #[test]
    fn steam_roots_cover_native_flatpak_and_system_steam() {
        let temp = tempfile::tempdir().unwrap();
        let roots = steam_roots(&env(temp.path()));
        assert!(roots.contains(&temp.path().join(".local/share/Steam")));
        assert!(roots.contains(&temp.path().join(".steam/root")));
        assert!(roots.contains(&temp.path().join(".var/app/com.valvesoftware.Steam/.local/share/Steam")));
        assert!(roots.contains(&PathBuf::from("/usr/share/steam")));
    }

    #[test]
    fn lists_system_proton_newest_ge_then_others_then_experimental() {
        let temp = tempfile::tempdir().unwrap();
        let steam = temp.path().join("Steam");
        let old = tool(&steam, "compatibilitytools.d", "GE-Proton9-20", true);
        let new = tool(&steam, "compatibilitytools.d", "GE-Proton11-16", true);
        let mid = tool(&steam, "compatibilitytools.d", "GE-Proton10-4", true);
        let unversioned = tool(&steam, "compatibilitytools.d", "GE-Proton", true);
        let cachy = tool(&steam, "compatibilitytools.d", "Proton-CachyOS", true);
        let experimental = tool(&steam, "steamapps/common", "Proton - Experimental", true);
        let nine = tool(&steam, "steamapps/common", "Proton 9.0", true);
        let broken = tool(&steam, "compatibilitytools.d", "GE-Proton12-0", false);
        // A symlinked Steam root (`~/.steam/root` → `~/.local/share/Steam`)
        // must not list the same install twice.
        let alias = temp.path().join("root-alias");
        std::os::unix::fs::symlink(&steam, &alias).unwrap();
        let found = discover_from(&[steam.clone(), alias], None);
        let names: Vec<&str> = found.iter().map(|v| v.name.as_str()).collect();
        assert!(
            names.starts_with(&["GE-Proton11-16", "GE-Proton10-4", "GE-Proton9-20"]),
            "{names:?}"
        );
        assert!(!names.contains(&"GE-Proton12-0"), "non-executable proton: {names:?}");
        assert!(found.iter().any(|v| v.name == "GE-Proton" && v.path == std::fs::canonicalize(&unversioned).unwrap()));
        assert!(found.iter().any(|v| v.name == "Proton-CachyOS"));
        assert!(found.iter().any(|v| v.name == "Proton - Experimental"));
        assert!(found.iter().any(|v| v.name == "Proton 9.0"));
        assert_eq!(found.len(), 7, "{names:?}");
        let _ = (old, new, mid, experimental, nine, broken, cachy);
    }

    #[test]
    fn a_tool_path_with_a_colon_is_not_offered() {
        let temp = tempfile::tempdir().unwrap();
        let colon = temp.path().join("a:b");
        let dir = tool(&colon, "compatibilitytools.d", "GE-Proton10-4", true);
        assert!(discover_from(&[colon], None).is_empty());
        // A colon in the tool's own name behaves the same way.
        let temp = tempfile::tempdir().unwrap();
        tool(temp.path(), "compatibilitytools.d", "GE-Proton:10-4", true);
        assert!(discover_from(&[temp.path().to_owned()], None).is_empty());
        let _ = dir;
    }

    #[test]
    fn explicit_protonpath_comes_first_and_missing_tools_are_ignored() {
        let temp = tempfile::tempdir().unwrap();
        let custom = tool(temp.path(), "custom", "My-Proton", true);
        let found = discover_from(&[], Some(&custom));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "My-Proton");
        assert_eq!(found[0].path, std::fs::canonicalize(&custom).unwrap());
        assert!(discover_from(&[], Some(&temp.path().join("absent"))).is_empty());
    }
}
