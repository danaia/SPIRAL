use std::{env, process::Command};

fn main() {
    // Use the system GNU linker when available on native GNU/Linux builds.
    // The host Rust toolchain's lld has crashed linking the embedded web assets.
    if env::var("HOST").ok() == env::var("TARGET").ok()
        && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
        && Command::new("ld.bfd")
            .arg("--version")
            .output()
            .is_ok_and(|output| output.status.success())
    {
        println!("cargo:rustc-link-arg=-fuse-ld=bfd");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let recorder = "src/dictation/macos.m";
        println!("cargo:rerun-if-changed={recorder}");
        println!("cargo:rustc-link-lib=framework=AVFoundation");
        println!("cargo:rustc-link-lib=framework=Foundation");
        cc::Build::new()
            .file(recorder)
            .flag("-fobjc-arc")
            .compile("spiral_microphone");
    }
    tauri_build::build();
}
