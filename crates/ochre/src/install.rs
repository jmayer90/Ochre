//! Installing Ochre for the person signed in to Windows, and removing it
//! again. No installer tool: Ochre does it itself.
//!
//! `ochre install` copies the two programs (`ochre-app.exe` and its console
//! front `ochre.exe`) from its own folder to `%LOCALAPPDATA%\Programs\Ochre`,
//! writes the icon and the third-party notices there, puts an Ochre entry in the Start menu, makes
//! `.ochre` files open in Ochre, offers Ochre under Open with for PNG
//! files, and lists Ochre in Settings > Apps > Installed apps.
//! `ochre uninstall` takes all of that away, asks whether to delete Ochre's
//! settings folder too, and never touches documents.
//!
//! Everything goes under `HKEY_CURRENT_USER`, so no administrator prompt.
//! The registry is written with Windows' own `reg.exe` (one `reg import`),
//! and the Start menu shortcut by Windows' own shortcut maker, so no crates
//! and no `unsafe` are needed.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};

/// The icon, packed by `build.rs` from `assets/`.
pub const ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ochre.ico"));
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The programs installed, by file name.
pub const APP: &str = "ochre-app.exe";
pub const FRONT: &str = "ochre.exe";
const ICON_FILE: &str = "ochre.ico";
/// The licences of the libraries in the programs, which must travel with
/// them. Written by `scripts/build-notices.ps1`.
const NOTICES: &str = include_str!("../../../THIRD-PARTY-NOTICES.txt");
const NOTICES_FILE: &str = "THIRD-PARTY-NOTICES.txt";
/// The names Windows knows Ochre's two kinds of file by (ProgIDs).
const DOCUMENT: &str = "Ochre.Document";
const IMAGE: &str = "Ochre.Image";

/// Where an installation goes. [`Places::for_user`] is the real one; tests
/// use folders and registry keys of their own.
#[derive(Clone, Debug)]
pub struct Places {
    /// The programs and the icon.
    pub folder: PathBuf,
    /// The Start menu shortcut file.
    pub shortcut: PathBuf,
    /// Ochre's settings folder, which uninstalling may delete.
    pub settings: Option<PathBuf>,
    pub registry: Registry,
    /// The file an open Ochre window announces itself in.
    pub window_file: PathBuf,
    /// Tell Explorer to show the new icons (not in tests).
    pub refresh_explorer: bool,
}

/// The registry keys Ochre writes under, in `reg.exe`'s spelling.
#[derive(Clone, Debug)]
pub struct Registry {
    /// File types and the programs that open them.
    pub classes: String,
    /// Ochre's own key, which holds what Default apps shows.
    pub software: String,
    /// The Installed apps entry.
    pub uninstall: String,
    /// The list of programs Default apps offers.
    pub registered: String,
    /// What Explorer remembers about each file type, such as the program
    /// chosen with Open with > Always.
    pub file_exts: String,
}

const USER: &str = "HKEY_CURRENT_USER";

impl Places {
    pub fn for_user() -> Result<Self, String> {
        let folder = |name: &str| {
            std::env::var_os(name).map(PathBuf::from).ok_or(format!(
                "%{name}% is not set, so Ochre cannot tell where to go"
            ))
        };
        Ok(Self {
            folder: folder("LOCALAPPDATA")?.join("Programs").join("Ochre"),
            shortcut: folder("APPDATA")?
                .join(r"Microsoft\Windows\Start Menu\Programs")
                .join("Ochre.lnk"),
            settings: crate::files::settings_dir(),
            registry: Registry {
                classes: format!(r"{USER}\Software\Classes"),
                software: format!(r"{USER}\Software\Ochre"),
                uninstall: format!(
                    r"{USER}\Software\Microsoft\Windows\CurrentVersion\Uninstall\Ochre"
                ),
                registered: format!(r"{USER}\Software\RegisteredApplications"),
                file_exts: format!(
                    r"{USER}\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts"
                ),
            },
            window_file: crate::link::window_file(),
            refresh_explorer: true,
        })
    }
}

/// The registry entries for an installation in `folder` taking `size_kb`.
pub fn registry_file(r: &Registry, folder: &Path, size_kb: u64) -> String {
    let app = folder.join(APP).display().to_string();
    let icon = folder.join(ICON_FILE).display().to_string();
    let open = format!("\"{app}\" \"%1\"");
    let classes = &r.classes;
    let software = &r.software;
    let capabilities = format!(
        r"{}\Capabilities",
        software
            .strip_prefix(&format!(r"{USER}\"))
            .unwrap_or(software)
    );
    let mut keys: Vec<(String, Vec<(&str, Data)>)> = vec![
        // .ochre files are Ochre documents, with Ochre's icon.
        (
            format!(r"{classes}\.ochre"),
            vec![("", Data::Text(DOCUMENT.into()))],
        ),
        (
            format!(r"{classes}\.ochre\OpenWithProgids"),
            vec![(DOCUMENT, Data::Text(String::new()))],
        ),
    ];
    for (id, name) in [(DOCUMENT, "Ochre document"), (IMAGE, "PNG image")] {
        keys.push((
            format!(r"{classes}\{id}"),
            vec![("", Data::Text(name.into()))],
        ));
        keys.push((
            format!(r"{classes}\{id}\DefaultIcon"),
            vec![("", Data::Text(icon.clone()))],
        ));
        keys.push((
            format!(r"{classes}\{id}\shell\open"),
            vec![("FriendlyAppName", Data::Text("Ochre".into()))],
        ));
        keys.push((
            format!(r"{classes}\{id}\shell\open\command"),
            vec![("", Data::Text(open.clone()))],
        ));
    }
    keys.extend([
        // Ochre is offered for PNG files; Windows lets the person choose it.
        (
            format!(r"{classes}\.png\OpenWithProgids"),
            vec![(IMAGE, Data::Text(String::new()))],
        ),
        // How Open with names the program, and what it opens.
        (
            format!(r"{classes}\Applications\{APP}"),
            vec![("FriendlyAppName", Data::Text("Ochre".into()))],
        ),
        (
            format!(r"{classes}\Applications\{APP}\SupportedTypes"),
            vec![
                (".ochre", Data::Text(String::new())),
                (".png", Data::Text(String::new())),
            ],
        ),
        (
            format!(r"{classes}\Applications\{APP}\shell\open\command"),
            vec![("", Data::Text(open.clone()))],
        ),
        // Settings > Apps > Default apps lists Ochre and what it opens.
        (
            format!(r"{software}\Capabilities"),
            vec![
                ("ApplicationName", Data::Text("Ochre".into())),
                (
                    "ApplicationDescription",
                    Data::Text("A pixel-art and tile editor".into()),
                ),
                ("ApplicationIcon", Data::Text(format!("{icon},0"))),
            ],
        ),
        (
            format!(r"{software}\Capabilities\FileAssociations"),
            vec![
                (".ochre", Data::Text(DOCUMENT.into())),
                (".png", Data::Text(IMAGE.into())),
            ],
        ),
        (
            r.registered.clone(),
            vec![("Ochre", Data::Text(capabilities))],
        ),
        // Settings > Apps > Installed apps.
        (
            r.uninstall.clone(),
            vec![
                ("DisplayName", Data::Text("Ochre".into())),
                ("DisplayVersion", Data::Text(VERSION.into())),
                ("DisplayIcon", Data::Text(icon.clone())),
                ("InstallLocation", Data::Text(folder.display().to_string())),
                (
                    "UninstallString",
                    Data::Text(format!("\"{app}\" uninstall")),
                ),
                (
                    "QuietUninstallString",
                    Data::Text(format!("\"{app}\" uninstall --quiet")),
                ),
                ("NoModify", Data::Number(1)),
                ("NoRepair", Data::Number(1)),
                (
                    "EstimatedSize",
                    Data::Number(u32::try_from(size_kb).unwrap_or(u32::MAX)),
                ),
            ],
        ),
    ]);
    let mut text = String::from("Windows Registry Editor Version 5.00\r\n");
    for (key, values) in keys {
        text.push_str(&format!("\r\n[{key}]\r\n"));
        for (name, data) in values {
            let name = if name.is_empty() {
                "@".to_owned()
            } else {
                format!("\"{}\"", escape(name))
            };
            match data {
                Data::Text(value) => text.push_str(&format!("{name}=\"{}\"\r\n", escape(&value))),
                Data::Number(value) => text.push_str(&format!("{name}=dword:{value:08x}\r\n")),
            }
        }
    }
    text
}

enum Data {
    Text(String),
    Number(u32),
}

/// A `.reg` file's string: backslashes and quotes escaped.
fn escape(text: &str) -> String {
    text.replace('\\', r"\\").replace('"', "\\\"")
}

/// What uninstalling removes from the registry: keys whole, and single
/// values from keys other programs share.
fn registry_removals(r: &Registry) -> (Vec<String>, Vec<(String, &'static str)>) {
    let classes = &r.classes;
    let keys = vec![
        format!(r"{classes}\.ochre"),
        format!(r"{classes}\{DOCUMENT}"),
        format!(r"{classes}\{IMAGE}"),
        format!(r"{classes}\Applications\{APP}"),
        r.software.clone(),
        r.uninstall.clone(),
        format!(r"{}\.ochre", r.file_exts),
    ];
    let values = vec![
        (format!(r"{classes}\.png\OpenWithProgids"), IMAGE),
        (r.registered.clone(), "Ochre"),
        (format!(r"{}\.png\OpenWithProgids", r.file_exts), IMAGE),
    ];
    (keys, values)
}

/// Installs the programs in `from` (normally this program's own folder).
/// Returns what was done, one line each.
pub fn install(places: &Places, from: &Path) -> Result<Vec<String>, String> {
    ochre_closed(places)?;
    let folder = &places.folder;
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("could not make {}: {e}", folder.display()))?;
    let same = std::fs::canonicalize(from).ok() == std::fs::canonicalize(folder).ok();
    let mut size = (ICON.len() + NOTICES.len()) as u64;
    for name in [APP, FRONT] {
        let source = from.join(name);
        let target = folder.join(name);
        size += std::fs::metadata(&source)
            .map_err(|e| format!("could not find {}: {e}", source.display()))?
            .len();
        if !same {
            replace(&source, &target)?;
        }
    }
    let icon = folder.join(ICON_FILE);
    std::fs::write(&icon, ICON).map_err(|e| format!("could not write {}: {e}", icon.display()))?;
    let notices = folder.join(NOTICES_FILE);
    std::fs::write(&notices, NOTICES)
        .map_err(|e| format!("could not write {}: {e}", notices.display()))?;

    if let Some(menu) = places.shortcut.parent() {
        std::fs::create_dir_all(menu)
            .map_err(|e| format!("could not make {}: {e}", menu.display()))?;
    }
    make_shortcut(
        &places.shortcut,
        &folder.join(APP),
        &icon,
        "Ochre: a pixel-art and tile editor",
    )?;

    import_registry(&registry_file(
        &places.registry,
        folder,
        size.div_ceil(1024),
    ))?;
    if places.refresh_explorer {
        refresh_explorer();
    }
    Ok(vec![
        format!("Installed Ochre {VERSION} in {}", folder.display()),
        format!("Start menu entry: {}", places.shortcut.display()),
        "Ochre opens .ochre files and is offered under Open with for PNG files".into(),
    ])
}

/// Copies a program into place. One that is running (an agent's `ochre
/// mcp`, say) cannot be overwritten or deleted, but it can be renamed, so
/// it is moved aside and removed next time.
fn replace(source: &Path, target: &Path) -> Result<(), String> {
    let aside = target.with_extension("exe.old");
    let _ = std::fs::remove_file(&aside);
    if target.exists() && std::fs::remove_file(target).is_err() {
        std::fs::rename(target, &aside).map_err(|e| {
            format!(
                "could not replace {}, which is in use: {e}. Close Ochre and any agent using it, then try again",
                target.display()
            )
        })?;
    }
    std::fs::copy(source, target)
        .map(|_| ())
        .map_err(|e| format!("could not copy {}: {e}", target.display()))
}

/// Removes the installation. `remove_settings` deletes Ochre's settings
/// folder too. Returns what was done, and anything left behind.
pub fn uninstall(places: &Places, remove_settings: bool) -> Result<Vec<String>, String> {
    ochre_closed(places)?;
    let mut report = Vec::new();
    let mut left = Vec::new();

    // A default the person chose for .png or .ochre (Open with > Always)
    // that names Ochre would point at nothing: forget it, so Windows asks.
    for ext in [".png", ".ochre"] {
        let choice = format!(r"{}\{ext}\UserChoice", places.registry.file_exts);
        if reg(&["query", &choice, "/v", "ProgId"])
            .is_ok_and(|out| [DOCUMENT, IMAGE, APP].iter().any(|id| out.contains(id)))
            && reg(&["delete", &choice, "/f"]).is_err()
        {
            left.push(format!(
                "{ext} files still name Ochre as their program; choose another with Open with"
            ));
        }
    }
    let (keys, values) = registry_removals(&places.registry);
    // A delete fails when there is nothing to delete, too; only then is it
    // worth asking whether something is left.
    for key in keys {
        if reg(&["delete", &key, "/f"]).is_err() && reg(&["query", &key]).is_ok() {
            left.push(format!("registry key {key}"));
        }
    }
    for (key, value) in values {
        if reg(&["delete", &key, "/v", value, "/f"]).is_err()
            && reg(&["query", &key, "/v", value]).is_ok()
        {
            left.push(format!("registry value {value} in {key}"));
        }
    }
    report.push("Removed Ochre's registry entries".into());

    match std::fs::remove_file(&places.shortcut) {
        Ok(()) => report.push("Removed the Start menu entry".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => left.push(format!("{} ({e})", places.shortcut.display())),
    }
    if remove_settings && let Some(settings) = &places.settings {
        match std::fs::remove_dir_all(settings) {
            Ok(()) => report.push(format!(
                "Deleted Ochre's settings in {}",
                settings.display()
            )),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => left.push(format!("{} ({e})", settings.display())),
        }
    }

    // The folder. This program may be running from it, and Windows will
    // not delete a running program, so a hidden command prompt keeps trying
    // to remove the folder, once a second for half a minute, until this
    // program has ended (it may still be showing its last message).
    let folder = &places.folder;
    let running_here = std::env::current_exe()
        .ok()
        .and_then(|exe| std::fs::canonicalize(exe).ok())
        .zip(std::fs::canonicalize(folder).ok())
        .is_some_and(|(exe, folder)| exe.starts_with(folder));
    if running_here {
        remove_folder_after_exit(folder)?;
        report.push(format!("Removing {}", folder.display()));
    } else {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => report.push(format!("Removed {}", folder.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => left.push(format!("{} ({e})", folder.display())),
        }
    }
    if places.refresh_explorer {
        refresh_explorer();
    }
    report.extend(left.into_iter().map(|l| format!("Left behind: {l}")));
    Ok(report)
}

/// The version installed now, if any, from its Installed apps entry.
pub fn installed_version(r: &Registry) -> Option<String> {
    let out = reg(&["query", &r.uninstall, "/v", "DisplayVersion"]).ok()?;
    out.lines()
        .find_map(|line| line.trim().strip_prefix("DisplayVersion"))
        .and_then(|rest| rest.split_whitespace().nth(1))
        .map(str::to_owned)
}

/// Installing or removing over an open Ochre would fail halfway, or pull
/// the program out from under the person's work.
fn ochre_closed(places: &Places) -> Result<(), String> {
    if crate::link::Link::find(&places.window_file).is_some() {
        return Err("Ochre is open. Close its window, then try again.".into());
    }
    Ok(())
}

fn system_program(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

/// Runs `reg.exe`; its output when it succeeds, its message when not.
fn reg(args: &[&str]) -> Result<String, String> {
    let out = hidden(&mut Command::new(system_program("reg.exe")))
        .args(args)
        .output()
        .map_err(|e| format!("could not run reg.exe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

/// Writes registry entries through `reg import`, from a `.reg` file in
/// UTF-16 so any folder name survives.
fn import_registry(text: &str) -> Result<(), String> {
    let file = std::env::temp_dir().join(format!("ochre-install-{}.reg", std::process::id()));
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    std::fs::write(&file, bytes).map_err(|e| format!("could not write {}: {e}", file.display()))?;
    let done = reg(&["import", &file.display().to_string()]);
    let _ = std::fs::remove_file(&file);
    done.map(|_| ())
        .map_err(|e| format!("could not register Ochre with Windows: {e}"))
}

/// Explorer reads file types and icons again (Windows' own `ie4uinit`).
fn refresh_explorer() {
    let _ = hidden(&mut Command::new(system_program("ie4uinit.exe")))
        .arg("-show")
        .status();
}

fn remove_folder_after_exit(folder: &Path) -> Result<(), String> {
    let folder = folder.display();
    let line = format!(
        "/d /s /c \"for /l %i in (1,1,30) do @if exist \"{folder}\" \
         (ping -n 2 127.0.0.1 >nul & rmdir /s /q \"{folder}\" 2>nul)\""
    );
    let mut command = Command::new(system_program("cmd.exe"));
    #[cfg(windows)]
    std::os::windows::process::CommandExt::raw_arg(&mut command, line);
    hidden(&mut command)
        .current_dir(std::env::temp_dir())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not remove {folder}: {e}"))
}

/// No console window for the helper programs.
fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(command, CREATE_NO_WINDOW);
    }
    command
}

/// Makes the Start menu shortcut with Windows' own shortcut maker
/// (`WScript.Shell`, through PowerShell), which records the target the way
/// the Start menu and taskbar expect. The paths go in environment
/// variables, so no quoting can go wrong.
fn make_shortcut(file: &Path, target: &Path, icon: &Path, description: &str) -> Result<(), String> {
    const SCRIPT: &str = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:OCHRE_LINK); \
        $s.TargetPath = $env:OCHRE_TARGET; \
        $s.WorkingDirectory = $env:OCHRE_FOLDER; \
        $s.IconLocation = $env:OCHRE_ICON + ',0'; \
        $s.Description = $env:OCHRE_DESCRIPTION; \
        $s.Save()";
    let folder = target.parent().unwrap_or(target);
    let out = hidden(&mut Command::new(system_program(
        r"WindowsPowerShell\v1.0\powershell.exe",
    )))
    .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
    .env("OCHRE_LINK", file)
    .env("OCHRE_TARGET", target)
    .env("OCHRE_FOLDER", folder)
    .env("OCHRE_ICON", icon)
    .env("OCHRE_DESCRIPTION", description)
    .output()
    .map_err(|e| format!("could not run PowerShell to make the Start menu entry: {e}"))?;
    if out.status.success() && file.exists() {
        Ok(())
    } else {
        Err(format!(
            "could not make the Start menu entry: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// `ochre install [--quiet]`: asks first and reports in message boxes, or
/// with `--quiet` only prints.
pub fn main_install(args: &[String]) -> ExitCode {
    let quiet = match quiet_flag(args, &[]) {
        Ok((quiet, _)) => quiet,
        Err(message) => return usage(&message),
    };
    let places = match Places::for_user() {
        Ok(places) => places,
        Err(message) => return failed(quiet, "install", &message),
    };
    let from = match std::env::current_exe() {
        Ok(exe) => exe.parent().map(Path::to_path_buf).unwrap_or_default(),
        Err(e) => return failed(quiet, "install", &e.to_string()),
    };
    if !quiet {
        let question = match installed_version(&places.registry) {
            Some(old) if old == VERSION => format!(
                "Ochre {VERSION} is installed already. Install it again?\n\n\
                 This repairs its Start menu entry and file types."
            ),
            Some(old) => format!("Ochre {old} is installed. Replace it with Ochre {VERSION}?"),
            None => format!(
                "Install Ochre {VERSION}?\n\n\
                 It goes in {}, for you only, with an entry in the Start menu. \
                 .ochre files will open in Ochre, and Ochre will be offered for PNG files.",
                places.folder.display()
            ),
        };
        if !ask(&question) {
            return ExitCode::SUCCESS;
        }
    }
    match install(&places, &from) {
        Ok(lines) => {
            for line in &lines {
                println!("{line}");
            }
            if !quiet
                && ask(
                    "Ochre is installed. You will find it in the Start menu.\n\n\
                     To open PNG files in Ochre when you double-click them: right-click a PNG, \
                     choose Open with > Choose another app, pick Ochre and choose Always.\n\n\
                     Open Ochre now?",
                )
            {
                let _ = Command::new(places.folder.join(APP)).spawn();
            }
            ExitCode::SUCCESS
        }
        Err(message) => failed(quiet, "install", &message),
    }
}

/// `ochre uninstall [--quiet] [--remove-settings]`.
pub fn main_uninstall(args: &[String]) -> ExitCode {
    let (quiet, remove_settings) = match quiet_flag(args, &["--remove-settings"]) {
        Ok((quiet, extra)) => (quiet, !extra.is_empty()),
        Err(message) => return usage(&message),
    };
    let places = match Places::for_user() {
        Ok(places) => places,
        Err(message) => return failed(quiet, "uninstall", &message),
    };
    let mut remove_settings = remove_settings;
    if !quiet {
        if !ask("Remove Ochre from this computer?\n\nYour documents and pictures are not touched.")
        {
            return ExitCode::SUCCESS;
        }
        if let Some(settings) = places.settings.as_ref().filter(|s| s.exists()) {
            let recovery = crate::recovery::dir(settings);
            let copies = std::fs::read_dir(&recovery).map_or(0, |d| d.count());
            let unsaved = if copies > 0 {
                format!(
                    "\n\nThis includes {copies} crash-recovery file(s): unsaved work Ochre kept \
                     after it closed unexpectedly."
                )
            } else {
                String::new()
            };
            remove_settings = ask(&format!(
                "Also delete Ochre's settings, key bindings and list of recent files in {}?{unsaved}\n\n\
                 Choose No to keep them for when Ochre is installed again.",
                settings.display()
            ));
        }
    }
    // Explorer's own uninstall entry may run this while the window file of
    // a closed Ochre is left over; Link::find clears that.
    match uninstall(&places, remove_settings) {
        Ok(lines) => {
            for line in &lines {
                println!("{line}");
            }
            if !quiet {
                let left: Vec<&String> = lines
                    .iter()
                    .filter(|l| l.starts_with("Left behind"))
                    .collect();
                let text = if left.is_empty() {
                    "Ochre has been removed.".to_owned()
                } else {
                    format!(
                        "Ochre has been removed, except:\n\n{}",
                        left.iter()
                            .map(|l| l.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    )
                };
                tell(&text, MessageLevel::Info);
            }
            ExitCode::SUCCESS
        }
        Err(message) => failed(quiet, "uninstall", &message),
    }
}

/// `--quiet` and the other flags allowed; anything else is a mistake.
fn quiet_flag<'a>(args: &'a [String], allowed: &[&str]) -> Result<(bool, Vec<&'a str>), String> {
    let mut quiet = false;
    let mut extra = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--quiet" => quiet = true,
            flag if allowed.contains(&flag) => extra.push(flag),
            other => return Err(format!("unexpected argument \"{other}\"")),
        }
    }
    Ok((quiet, extra))
}

fn usage(message: &str) -> ExitCode {
    eprintln!("ochre: {message}");
    ExitCode::from(2)
}

fn failed(quiet: bool, what: &str, message: &str) -> ExitCode {
    eprintln!("ochre {what}: {message}");
    if !quiet {
        tell(
            &format!("Ochre could not {what}:\n\n{message}"),
            MessageLevel::Error,
        );
    }
    ExitCode::FAILURE
}

fn ask(question: &str) -> bool {
    MessageDialog::new()
        .set_title("Ochre")
        .set_description(question)
        .set_buttons(MessageButtons::YesNo)
        .set_level(MessageLevel::Info)
        .show()
        == MessageDialogResult::Yes
}

fn tell(text: &str, level: MessageLevel) {
    MessageDialog::new()
        .set_title("Ochre")
        .set_description(text)
        .set_buttons(MessageButtons::Ok)
        .set_level(level)
        .show();
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ochre-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Places under a temporary folder and a registry key of the test's
    /// own, so the real installation and file types are never touched.
    fn test_places(name: &str) -> (Places, PathBuf, String) {
        // Its full name: Windows spells out a short one (RUNNER~1) when it
        // reads the shortcut back.
        let root = std::fs::canonicalize(temp(name)).unwrap();
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let key = format!(r"{USER}\Software\OchreTest-{name}-{}", std::process::id());
        let places = Places {
            folder: root.join("Programs").join("Ochre"),
            shortcut: root.join("Start Menu").join("Ochre.lnk"),
            settings: Some(root.join("Settings")),
            registry: Registry {
                classes: format!(r"{key}\Classes"),
                software: format!(r"{key}\Ochre"),
                uninstall: format!(r"{key}\Uninstall\Ochre"),
                registered: format!(r"{key}\RegisteredApplications"),
                file_exts: format!(r"{key}\FileExts"),
            },
            window_file: root.join("no-window.json"),
            refresh_explorer: false,
        };
        (places, root, key)
    }

    fn query(key: &str, value: Option<&str>) -> Option<String> {
        match value {
            Some("") => reg(&["query", key, "/ve"]).ok(),
            Some(v) => reg(&["query", key, "/v", v]).ok(),
            None => reg(&["query", key]).ok(),
        }
    }

    #[test]
    fn the_icon_lists_five_sizes_as_png() {
        assert_eq!(&ICON[..6], &[0, 0, 1, 0, 5, 0]);
        let sides: Vec<u8> = (0..5).map(|k| ICON[6 + 16 * k]).collect();
        assert_eq!(sides, [16, 32, 48, 64, 0], "0 means 256");
        let first = u32::from_le_bytes(ICON[18..22].try_into().unwrap()) as usize;
        assert_eq!(&ICON[first..first + 8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn registry_text_names_the_folder_and_escapes_it() {
        let r = test_places("text").0.registry;
        let text = registry_file(&r, Path::new(r"C:\Users\A B\Ochre"), 24_000);
        assert!(text.starts_with("Windows Registry Editor Version 5.00\r\n"));
        assert!(text.contains(r#"@="\"C:\\Users\\A B\\Ochre\\ochre-app.exe\" \"%1\"""#));
        assert!(text.contains("\"EstimatedSize\"=dword:00005dc0"));
        assert!(text.contains(r#""Ochre.Image"="""#));
    }

    #[test]
    fn installs_and_uninstalls_completely() {
        let (places, root, key) = test_places("round-trip");
        let from = root.join("from");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join(APP), b"app").unwrap();
        std::fs::write(from.join(FRONT), b"front").unwrap();
        std::fs::create_dir_all(places.settings.as_ref().unwrap()).unwrap();
        std::fs::write(
            places.settings.as_ref().unwrap().join("settings.json"),
            "{}",
        )
        .unwrap();

        let lines = install(&places, &from).unwrap();
        assert!(lines[0].contains("Installed Ochre"));
        for name in [APP, FRONT, ICON_FILE, NOTICES_FILE] {
            assert!(places.folder.join(name).exists(), "{name}");
        }
        // The Start menu entry, read back by Windows' own shortcut reader.
        let script = format!(
            "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); \
             $s.TargetPath; $s.IconLocation",
            places.shortcut.display()
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        assert_eq!(
            lines,
            [
                places.folder.join(APP).display().to_string(),
                format!("{},0", places.folder.join(ICON_FILE).display()),
            ]
        );
        let r = &places.registry;
        assert!(
            query(&format!(r"{}\.ochre", r.classes), Some(""))
                .unwrap()
                .contains(DOCUMENT)
        );
        assert!(
            query(
                &format!(r"{}\{DOCUMENT}\shell\open\command", r.classes),
                None
            )
            .unwrap()
            .contains(&places.folder.join(APP).display().to_string())
        );
        assert!(query(&format!(r"{}\.png\OpenWithProgids", r.classes), Some(IMAGE)).is_some());
        assert_eq!(installed_version(r).as_deref(), Some(VERSION));
        assert!(
            query(&r.registered, Some("Ochre"))
                .unwrap()
                .contains(&format!(
                    r"{}\Capabilities",
                    r.software.trim_start_matches(&format!(r"{USER}\"))
                ))
        );

        // Installing again over itself (the installed copy repairing).
        install(&places, &places.folder).unwrap();

        // A PNG choice naming Ochre, as Open with > Always would leave it.
        let choice = format!(r"{}\.png\UserChoice", r.file_exts);
        reg(&["add", &choice, "/v", "ProgId", "/d", IMAGE, "/f"]).unwrap();

        let lines = uninstall(&places, true).unwrap();
        assert!(
            !lines.iter().any(|l| l.starts_with("Left behind")),
            "{lines:?}"
        );
        assert!(!places.folder.exists());
        assert!(!places.shortcut.exists());
        assert!(!places.settings.as_ref().unwrap().exists());
        assert!(query(&choice, None).is_none());
        for sub in [
            r"Classes\.ochre",
            r"Classes\Ochre.Document",
            r"Classes\Ochre.Image",
            r"Classes\Applications",
            "Ochre",
            "Uninstall",
        ] {
            let full = format!(r"{key}\{sub}");
            let left = query(&full, None).unwrap_or_default();
            // Emptied keys other programs share may stay; nothing of Ochre's.
            assert!(
                !left.contains("Ochre.") && !left.contains(APP),
                "{full}: {left}"
            );
        }
        assert!(query(&format!(r"{}\.png\OpenWithProgids", r.classes), Some(IMAGE)).is_none());
        assert!(query(&r.registered, Some("Ochre")).is_none());

        let _ = reg(&["delete", &key, "/f"]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The hidden command prompt that removes the installed folder after
    /// the uninstaller ends: it keeps trying while a file is in use.
    #[test]
    fn the_folder_goes_once_nothing_holds_it() {
        let dir = temp("remove-later");
        let held = dir.join("held.txt");
        std::fs::write(&held, b"busy").unwrap();
        // Standing in the folder keeps it from being removed, as a running
        // program would.
        let mut holder = Command::new(system_program("cmd.exe"))
            .args(["/d", "/c", "ping -n 3 127.0.0.1 >nul"])
            .current_dir(&dir)
            .spawn()
            .unwrap();
        remove_folder_after_exit(&dir).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert!(dir.exists(), "still in use, so still there");
        holder.wait().unwrap();
        let gone = (0..60).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            !dir.exists()
        });
        assert!(gone, "removed once nothing holds it");
    }

    #[test]
    fn will_not_install_over_an_open_ochre() {
        let (mut places, root, _) = test_places("open");
        let shared = crate::link::Shared::new(ochre_core::Session::default());
        let window_file = root.join("window.json");
        let _listener = crate::link::listen(shared, &window_file, || {}).unwrap();
        places.window_file = window_file;
        let error = install(&places, &root).unwrap_err();
        assert!(error.contains("Ochre is open"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }
}
