//! `Ochre-setup-<version>.exe`: one file to download and run that installs
//! Ochre.
//!
//! It carries Ochre's programs compressed inside it (see `build.rs`),
//! unpacks them into a temporary folder, and runs `ochre-app install` from
//! there: Ochre installs itself, asking and reporting in message boxes.
//! Then the temporary folder goes. Arguments, such as `--quiet`, are passed
//! on to `ochre-app install`.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use rfd::{MessageButtons, MessageDialog, MessageLevel};

const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.bin"));
/// How many programs the payload holds: `ochre-app.exe` and `ochre.exe`.
const PROGRAMS: usize = 2;

fn main() -> ExitCode {
    let quiet = std::env::args().any(|a| a == "--quiet");
    match setup() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("Ochre setup: {message}");
            if !quiet {
                MessageDialog::new()
                    .set_title("Ochre setup")
                    .set_description(format!("Ochre could not be installed:\n\n{message}"))
                    .set_buttons(MessageButtons::Ok)
                    .set_level(MessageLevel::Error)
                    .show();
            }
            ExitCode::FAILURE
        }
    }
}

fn setup() -> Result<ExitCode, String> {
    if PAYLOAD.is_empty() {
        return Err("this setup was built without Ochre inside it. \
             Build it with scripts/build-setup.ps1."
            .into());
    }
    let folder = std::env::temp_dir().join(format!("ochre-setup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("could not make {}: {e}", folder.display()))?;
    let ran = unpack(&folder).and_then(|()| {
        Command::new(folder.join("ochre-app.exe"))
            .arg("install")
            .args(std::env::args_os().skip(1))
            .status()
            .map_err(|e| format!("could not start the installer: {e}"))
    });
    remove(&folder);
    let status = ran?;
    Ok(match status.code() {
        Some(0) => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    })
}

/// Writes each program in the payload into `folder`.
fn unpack(folder: &Path) -> Result<(), String> {
    const DAMAGED: &str = "this setup is damaged; download it again";
    let mut rest = PAYLOAD;
    let mut take = |n: usize| -> Result<&[u8], String> {
        if rest.len() < n {
            return Err(DAMAGED.into());
        }
        let (head, tail) = rest.split_at(n);
        rest = tail;
        Ok(head)
    };
    let mut written = 0;
    while written < PROGRAMS {
        let name_len = u16::from_le_bytes(take(2)?.try_into().unwrap()) as usize;
        let name = String::from_utf8_lossy(take(name_len)?).into_owned();
        let size = u64::from_le_bytes(take(8)?.try_into().unwrap());
        let packed_len = u64::from_le_bytes(take(8)?.try_into().unwrap()) as usize;
        let bytes = miniz_oxide::inflate::decompress_to_vec(take(packed_len)?)
            .map_err(|_| DAMAGED.to_owned())?;
        if bytes.len() as u64 != size || name.contains(['/', '\\']) {
            return Err(DAMAGED.into());
        }
        let path: PathBuf = folder.join(&name);
        std::fs::write(&path, bytes)
            .map_err(|e| format!("could not write {}: {e}", path.display()))?;
        written += 1;
    }
    Ok(())
}

/// Removes the temporary folder; the installer may take a moment to let go
/// of its files after it ends.
fn remove(folder: &Path) {
    for _ in 0..20 {
        if std::fs::remove_dir_all(folder).is_ok() || !folder.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
