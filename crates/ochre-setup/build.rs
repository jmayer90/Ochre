//! Packs the programs this setup carries.
//!
//! `OCHRE_SETUP_FROM` names the folder with a release build of Ochre
//! (`ochre-app.exe` and `ochre.exe`); `scripts/build-setup.ps1` sets it.
//! Each program is compressed into `payload.bin`: its name's length (u16)
//! and name, its size (u64), its compressed size (u64), then the
//! compressed bytes. Without `OCHRE_SETUP_FROM` the payload is empty, so the
//! workspace still builds and checks; that setup only says how to make a
//! real one.

use std::path::PathBuf;

#[path = "../ochre/build/icon.rs"]
mod icon;

const PROGRAMS: [&str; 2] = ["ochre-app.exe", "ochre.exe"];

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../ochre/build/icon.rs");
    println!("cargo:rerun-if-env-changed=OCHRE_SETUP_FROM");

    let mut payload = Vec::new();
    if let Some(from) = std::env::var_os("OCHRE_SETUP_FROM").map(PathBuf::from) {
        for name in PROGRAMS {
            let path = from.join(name);
            println!("cargo:rerun-if-changed={}", path.display());
            let bytes = std::fs::read(&path)
                .unwrap_or_else(|e| panic!("OCHRE_SETUP_FROM: {}: {e}", path.display()));
            let packed = miniz_oxide::deflate::compress_to_vec(&bytes, 6);
            payload.extend_from_slice(&(name.len() as u16).to_le_bytes());
            payload.extend_from_slice(name.as_bytes());
            payload.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
            payload.extend_from_slice(&(packed.len() as u64).to_le_bytes());
            payload.extend_from_slice(&packed);
        }
    }
    std::fs::write(out.join("payload.bin"), payload).unwrap();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let (pictures, _) = icon::pictures(&manifest.join("../ochre/assets"));
        let res = out.join("ochre-setup.res");
        std::fs::write(
            &res,
            icon::resources(&pictures, "Ochre setup", "ochre-setup"),
        )
        .unwrap();
        println!("cargo:rustc-link-arg-bins={}", res.display());
    }
}
