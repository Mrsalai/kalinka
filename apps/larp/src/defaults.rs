//! The native platform layer is on by default for the build it was made for.
//!
//! Every part of it reads its own variable where it starts. What is said here
//! is put there for those that are not set, before anything of the title or
//! the layer runs, so a variable the player sets always wins. `LARP_NATIVE=0`
//! leaves all of it out.

/// What each part is set to: each was compared in the running title with no
/// difference left, or proven against the title's own code.
const ON: [(&str, &str); 19] = [
    ("LARP_NATIVE", "3"),
    ("LARP_NATIVE_BUFFERS", "1"),
    ("LARP_NATIVE_BIND", "all"),
    ("LARP_NATIVE_GRAPHICS", "packet"),
    ("LARP_NATIVE_COMPUTE", "packet"),
    ("LARP_NATIVE_ARGS", "1"),
    ("LARP_NATIVE_VIEWS", "1"),
    ("LARP_NATIVE_TEXTURES", "1"),
    ("LARP_NATIVE_RT", "1"),
    ("LARP_NATIVE_WHOLE", "1"),
    ("LARP_NATIVE_SUBMIT", "1"),
    ("LARP_NATIVE_FRAME_VIEWS", "1"),
    ("LARP_NATIVE_SEAM", "1"),
    ("LARP_NATIVE_EARLY", "1"),
    ("LARP_NATIVE_WRITES", "1"),
    ("LARP_NATIVE_COMPLETE", "1"),
    ("LARP_NATIVE_BUNDLES", "1"),
    ("LARP_NATIVE_STORAGE", "1"),
    ("LARP_LIST_SPLIT", "96"),
];

/// Those to be set, as `set` says what the environment has.
fn missing(build: &str, set: impl Fn(&str) -> Option<String>) -> Vec<(&'static str, &'static str)> {
    if !build.eq_ignore_ascii_case(crate::flush::BUILD) || set("LARP_NATIVE").is_some_and(|v| v.trim() == "0") {
        return Vec::new();
    }
    ON.into_iter().filter(|(name, _)| set(name).is_none_or(|v| v.trim().is_empty())).collect()
}

/// Before any part asks: at the start, once the title's build is known.
pub fn set(build: &str) {
    let missing = missing(build, |name| std::env::var(name).ok());
    for (name, value) in &missing {
        // SAFETY: Windows guards its environment with a lock of its own.
        unsafe { std::env::set_var(name, value) };
    }
    tracing::info!(set = missing.len(), of = ON.len(), "native platform layer: on by default (LARP_NATIVE=0 turns it off)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_player_sets_wins_and_zero_turns_all_off() {
        let build = crate::flush::BUILD;
        assert_eq!(missing(build, |_| None).len(), ON.len());
        assert_eq!(missing(build, |_| Some(" ".into())).len(), ON.len());
        let some = missing(build, |n| (n == "LARP_NATIVE_RT").then(|| "check".into()));
        assert!(some.len() == ON.len() - 1 && some.iter().all(|s| s.0 != "LARP_NATIVE_RT"));
        assert!(missing(build, |n| (n == "LARP_NATIVE").then(|| "0".into())).is_empty());
        assert!(missing("another", |_| None).is_empty());
    }

    #[test]
    fn each_is_named_once() {
        let names: std::collections::BTreeSet<_> = ON.iter().map(|s| s.0).collect();
        assert_eq!(names.len(), ON.len());
    }
}
