//! The window's files: the system's open and save dialogs, the list of
//! recent documents, and where the window keeps its settings.
//!
//! The dialogs come from `rfd` (MIT). Tests answer them from a script
//! instead, so no dialog ever opens during `cargo test`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// How many recent documents the File menu lists.
pub const RECENT: usize = 10;

/// The folder Ochre keeps its settings in: `%APPDATA%\Ochre` on Windows,
/// `$XDG_CONFIG_HOME/ochre` or `~/.config/ochre` elsewhere.
pub fn settings_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Ochre"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("ochre"))
    }
}

/// Recent documents, newest first, kept in a small settings file.
#[derive(Debug, Default)]
pub struct Recent {
    /// The settings file; `None` keeps the list in memory only (tests).
    file: Option<PathBuf>,
    list: Vec<PathBuf>,
}

impl Recent {
    /// Reads the list from `file`; a missing or unreadable file is an empty
    /// list.
    pub fn load(file: Option<PathBuf>) -> Self {
        let list = file
            .as_deref()
            .and_then(read_settings)
            .and_then(|v| {
                v["recent_documents"].as_array().map(|a| {
                    a.iter()
                        .filter_map(|p| p.as_str().map(PathBuf::from))
                        .take(RECENT)
                        .collect()
                })
            })
            .unwrap_or_default();
        Self { file, list }
    }

    pub fn list(&self) -> &[PathBuf] {
        &self.list
    }

    /// Puts `path` first.
    pub fn add(&mut self, path: &Path) {
        if self.list.first().is_some_and(|p| p == path) {
            return;
        }
        self.list.retain(|p| p != path);
        self.list.insert(0, path.to_path_buf());
        self.list.truncate(RECENT);
        self.save();
    }

    pub fn remove(&mut self, path: &Path) {
        let before = self.list.len();
        self.list.retain(|p| p != path);
        if self.list.len() != before {
            self.save();
        }
    }

    /// Writes the list; failing to is not worth bothering the owner about.
    fn save(&self) {
        let Some(file) = &self.file else { return };
        let list = self
            .list
            .iter()
            .map(|p| Value::String(p.display().to_string()))
            .collect();
        write_setting(file, "recent_documents", list);
    }
}

/// Reads one setting from the settings file; `Null` if there is none.
pub fn read_setting(file: &Path, key: &str) -> Value {
    read_settings(file).map_or(Value::Null, |mut v| v[key].take())
}

/// The settings file's JSON, if it can be read. A byte-order mark, which
/// some editors add, is allowed.
fn read_settings(file: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(file).ok()?;
    serde_json::from_str(without_bom(&text)).ok()
}

/// `text` without the byte-order mark some editors put first.
pub fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// Writes one setting to the settings file, keeping the others. Failing
/// to is not worth bothering the owner about.
pub fn write_setting(file: &Path, key: &str, value: Value) {
    let mut settings = read_settings(file)
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    settings[key] = value;
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(&settings) {
        let _ = std::fs::write(file, text);
    }
}

/// What kind of file a dialog is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Opening: Ochre documents, PNG images and GIF animations.
    Open,
    /// Saving an Ochre document.
    Document,
    /// Exporting a PNG image.
    Image,
    /// Exporting an animated GIF.
    Gif,
    /// Exporting a Tiled map (or, named .tsx, its tileset alone).
    Tiled,
    /// A palette file: a picture, a .hex list or a GIMP palette.
    Palette,
    /// Tiles to import: a tileset picture or another Ochre document.
    Tiles,
}

impl Kind {
    fn filters(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Kind::Open => &[
                (
                    "Ochre documents, PNG images and GIF animations",
                    &["ochre", "png", "gif"],
                ),
                ("Ochre documents", &["ochre"]),
                ("PNG images", &["png"]),
                ("GIF animations", &["gif"]),
            ],
            Kind::Document => &[("Ochre documents", &["ochre"])],
            Kind::Image => &[("PNG images", &["png"])],
            Kind::Gif => &[("GIF animations", &["gif"])],
            Kind::Tiled => &[("Tiled maps", &["tmx"]), ("Tiled tilesets", &["tsx"])],
            Kind::Palette => &[
                ("Palettes (PNG, hex, GIMP)", &["png", "hex", "gpl"]),
                ("Hex lists", &["hex"]),
                ("GIMP palettes", &["gpl"]),
                ("PNG images", &["png"]),
            ],
            Kind::Tiles => &[
                ("Tileset pictures and Ochre documents", &["png", "ochre"]),
                ("PNG images", &["png"]),
                ("Ochre documents", &["ochre"]),
            ],
        }
    }

    /// The extension a saved file gets if the name has none.
    fn extension(self) -> &'static str {
        match self {
            Kind::Image => "png",
            Kind::Gif => "gif",
            Kind::Tiled => "tmx",
            Kind::Palette => "hex",
            _ => "ochre",
        }
    }
}

/// Asks for file paths: with the system's dialogs, or from a script in
/// tests.
pub enum Asker {
    Native,
    /// Answers given in order; `None` is the owner cancelling. When the
    /// script runs out, every dialog is cancelled.
    Script(VecDeque<Option<PathBuf>>),
}

impl Asker {
    /// A document to open, or `None` if the owner cancelled.
    pub fn open(&mut self, frame: &eframe::Frame, folder: Option<&Path>) -> Option<PathBuf> {
        self.open_kind(frame, Kind::Open, "Open", folder)
    }

    /// A file of `kind` to open, or `None` if the owner cancelled.
    pub fn open_kind(
        &mut self,
        frame: &eframe::Frame,
        kind: Kind,
        title: &str,
        folder: Option<&Path>,
    ) -> Option<PathBuf> {
        match self {
            Asker::Native => {
                let mut dialog = rfd::FileDialog::new().set_title(title).set_parent(frame);
                for (name, extensions) in kind.filters() {
                    dialog = dialog.add_filter(*name, extensions);
                }
                if let Some(folder) = folder {
                    dialog = dialog.set_directory(folder);
                }
                dialog.pick_file()
            }
            Asker::Script(answers) => answers.pop_front().flatten(),
        }
    }

    /// A folder to write into, or `None` if the owner cancelled.
    pub fn folder(
        &mut self,
        frame: &eframe::Frame,
        title: &str,
        folder: Option<&Path>,
    ) -> Option<PathBuf> {
        match self {
            Asker::Native => {
                let mut dialog = rfd::FileDialog::new().set_title(title).set_parent(frame);
                if let Some(folder) = folder {
                    dialog = dialog.set_directory(folder);
                }
                dialog.pick_folder()
            }
            Asker::Script(answers) => answers.pop_front().flatten(),
        }
    }

    /// Where to save, or `None` if the owner cancelled. A name typed
    /// without an extension gets the kind's.
    pub fn save(
        &mut self,
        frame: &eframe::Frame,
        kind: Kind,
        title: &str,
        name: &str,
        folder: Option<&Path>,
    ) -> Option<PathBuf> {
        let path = match self {
            Asker::Native => {
                let mut dialog = rfd::FileDialog::new()
                    .set_title(title)
                    .set_file_name(name)
                    .set_parent(frame);
                for (filter, extensions) in kind.filters() {
                    dialog = dialog.add_filter(*filter, extensions);
                }
                if let Some(folder) = folder {
                    dialog = dialog.set_directory(folder);
                }
                dialog.save_file()
            }
            Asker::Script(answers) => answers.pop_front().flatten(),
        }?;
        Some(with_extension(path, kind.extension()))
    }
}

/// `path`, with `extension` added if it has none.
fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if path.extension().is_some() {
        path
    } else {
        path.with_extension(extension)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_documents_are_newest_first_and_kept() {
        let dir = std::env::temp_dir().join(format!("ochre-recent-{}", std::process::id()));
        let file = dir.join("settings.json");
        let _ = std::fs::remove_dir_all(&dir);
        let mut recent = Recent::load(Some(file.clone()));
        assert!(recent.list().is_empty());
        for i in 0..12 {
            recent.add(Path::new(&format!("art/{i}.ochre")));
        }
        recent.add(Path::new("art/5.ochre"));
        assert_eq!(recent.list().len(), RECENT);
        assert_eq!(recent.list()[0], Path::new("art/5.ochre"));
        assert_eq!(recent.list()[1], Path::new("art/11.ochre"));
        recent.remove(Path::new("art/11.ochre"));

        let again = Recent::load(Some(file.clone()));
        assert_eq!(again.list(), recent.list(), "the list survives a restart");
        // Other settings in the file are left alone.
        let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        v["other"] = json!(1);
        std::fs::write(&file, v.to_string()).unwrap();
        let mut again = Recent::load(Some(file.clone()));
        again.add(Path::new("b.ochre"));
        let v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(v["other"], 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_names_get_an_extension() {
        assert_eq!(
            with_extension("a/lantern".into(), "ochre"),
            Path::new("a/lantern.ochre")
        );
        assert_eq!(
            with_extension("a/lantern.png".into(), "png"),
            Path::new("a/lantern.png")
        );
    }
}
