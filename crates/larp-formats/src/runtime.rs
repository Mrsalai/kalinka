//! Optional native scheduling on Windows x64.
pub fn enabled() -> bool {
    #[cfg(spm_native)]
    return matches!(crate::spm::MODE.as_str(), "fastflow" | "openmp");
    #[cfg(not(spm_native))]
    false
}
