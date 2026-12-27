//! Embeds the icons and builds the `xasrc` DLL that the app carries.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets");
    // Icon 1 is also the exe's icon; icon 2 is the tray icon while nothing is locked.
    winresource::WindowsResource::new()
        .set_icon("assets/winarf.ico")
        .set_icon_with_id("assets/winarf-off.ico", "2")
        .compile()
        .expect("cannot embed the icons");
    let target = env::var("TARGET").unwrap();
    println!("cargo:rerun-if-changed=xasrc/src");
    println!("cargo:rerun-if-changed=xasrc/Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.toml");
    // Its own target directory: the outer build holds the lock on the main one.
    let directory = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("xasrc");
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args(["build", "--package", "xasrc", "--profile", "resampler", "--target", &target, "--target-dir"])
        .arg(&directory)
        .status()
        .expect("cannot start cargo");
    assert!(status.success(), "building xasrc failed");
    let dll = directory.join(&target).join("resampler").join("xasrc.dll");
    println!("cargo:rustc-env=XASRC_DLL={}", dll.display());
}
