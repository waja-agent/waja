//! Link the native browser loader and the native part of the keeper into the macOS executable only.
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
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut out = io::stdout().lock();
    for name in ["Keeper", "Loader"] {
        let (source, object) = (format!("{name}.m"), out_dir.join(format!("{name}.o")));
        let status = Command::new("xcrun")
            .args([
                "clang",
                "-fobjc-arc",
                "-fmodules",
                "-Wall",
                "-Werror",
                "-mmacosx-version-min=15.0",
                "-c",
                &source,
                "-o",
            ])
            .arg(&object)
            .status()?;
        assert!(status.success(), "could not build {source}");
        writeln!(out, "cargo:rerun-if-changed={source}")?;
        writeln!(out, "cargo:rustc-link-arg-bin=Waja={}", object.display())?;
    }
    for framework in ["AppKit", "Security", "ServiceManagement", "UserNotifications"] {
        writeln!(out, "cargo:rustc-link-arg-bin=Waja=-Wl,-framework,{framework}")?;
    }
    Ok(())
}
