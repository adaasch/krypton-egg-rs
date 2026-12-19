fn main() {
    println!("cargo:rerun-if-changed=native/ke_audio.c");
    println!("cargo:rerun-if-changed=native/miniaudio.h");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let mut build = cc::Build::new();
    build
        .file("native/ke_audio.c")
        .include("native")
        .flag_if_supported("-Wno-unused-function")
        .flag_if_supported("-Wno-unused-parameter");
    build.compile("ke_audio");

    if target_os == "linux" || target_os == "android" || target_os == "freebsd" || target_os == "openbsd" || target_os == "netbsd" || target_os == "dragonfly" {
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=m");
    } else if target_os == "macos" || target_os == "ios" {
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=m");
    }
}
