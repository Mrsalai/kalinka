fn main() {
    println!("cargo:rustc-check-cfg=cfg(spm_native)");
    #[cfg(feature = "spm")]
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-msvc") {
        compile_scheduler();
    }
}

#[cfg(feature = "spm")]
fn compile_scheduler() {
    println!("cargo:rustc-cfg=spm_native");
    println!("cargo:rerun-if-changed=spm.cpp");
    println!("cargo:rerun-if-changed=../../fastflow/ff");
    cc::Build::new()
        .cpp(true)
        .file("spm.cpp")
        .include("../../fastflow")
        .flag("/std:c++20")
        .flag("/Zc:__cplusplus")
        .flag("/EHsc")
        .flag("/openmp")
        .warnings(false)
        .compile("spm");
    println!("cargo:rustc-link-lib=vcomp");
}
