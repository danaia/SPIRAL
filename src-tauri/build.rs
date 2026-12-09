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
    tauri_build::build();
}
