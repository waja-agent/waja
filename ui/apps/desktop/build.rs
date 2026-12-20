//! Link the native browser loader into the macOS executable only.
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
    process::Command,
};
fn main() -> io::Result<()> {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return Ok(());
    }
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("Browser.o");
    let status = Command::new("xcrun")
        .args([
            "clang",
            "-fobjc-arc",
            "-fmodules",
            "-Wall",
            "-Werror",
            "-mmacosx-version-min=15.0",
            "-c",
            "Loader.m",
            "-o",
        ])
        .arg(&object)
        .status()?;
    assert!(status.success(), "could not build Chromium loader");
    let mut out = io::stdout().lock();
    writeln!(out, "cargo:rerun-if-changed=Loader.m")?;
    writeln!(out, "cargo:rustc-link-arg-bin=Waja={}", object.display())?;
    writeln!(out, "cargo:rustc-link-arg-bin=Waja=-Wl,-framework,AppKit")?;
    Ok(())
}
