//! Packs Ochre's icon from the pictures in `assets/`:
//!
//! - `ochre.ico`, which the installer writes beside the programs for the
//!   Start menu entry, Installed apps and `.ochre` files;
//! - `icon-32.rgba`, the window's own icon, as raw pixels;
//! - on Windows, a resource file per program with the icon and the
//!   program's name and version, linked into it, so Explorer, the taskbar
//!   and Task Manager show Ochre's icon and name.
//!
//! The icon's pictures are stored as 32-bit RGBA PNGs inside the `.ico`,
//! which Windows has read since Vista.

use std::path::PathBuf;

#[path = "build/icon.rs"]
mod icon;

fn main() {
    let assets = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=build.rs");

    println!("cargo:rerun-if-changed=build/icon.rs");
    let (pictures, rgba32) = icon::pictures(&assets);
    std::fs::write(out.join("icon-32.rgba"), rgba32).unwrap();
    std::fs::write(out.join("ochre.ico"), icon::ico(&pictures)).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        for (bin, description) in [("ochre-app", "Ochre"), ("ochre", "Ochre (console)")] {
            let res = out.join(format!("{bin}.res"));
            std::fs::write(&res, icon::resources(&pictures, description, bin)).unwrap();
            println!("cargo:rustc-link-arg-bin={bin}={}", res.display());
        }
    }
}
