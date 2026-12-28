//! Autosave: copies of the open document written to a recovery folder
//! every few minutes while it has unsaved changes, never over the owner's
//! own file. A normal save or close removes the copy; a copy left behind
//! means Ochre stopped without closing, and the next start offers it back.
//!
//! Each window writes `<id>.ochre` and `<id>.json` (where the document was
//! saved, its name, when, and the window's agent port). A copy whose
//! window still answers on that port belongs to a window that is open, and
//! is left alone.

use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ochre_core::{Document, file};
use serde_json::{Value, json};

/// How long to wait for another window to answer before deciding it is
/// gone. On the same computer a refusal is immediate.
const ALIVE_TIMEOUT: Duration = Duration::from_millis(200);

/// One window's recovery copy.
pub struct Recovery {
    dir: PathBuf,
    id: String,
    /// The window's own id; each tab's copy is named after it.
    root: String,
    port: Option<u16>,
    /// A copy is being written now.
    busy: Arc<AtomicBool>,
}

/// A recovery copy another window left behind.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub document: PathBuf,
    meta: PathBuf,
    /// Where the document was saved, if it ever was.
    pub path: Option<PathBuf>,
    pub name: String,
    /// How long ago the copy was written.
    pub age: Option<Duration>,
}

impl Found {
    /// "lantern.ochre, autosaved 3 minutes ago".
    pub fn describe(&self) -> String {
        match self.age {
            Some(age) => format!("{}, autosaved {}", self.name, ago(age)),
            None => self.name.clone(),
        }
    }
}

/// "just now", "5 minutes ago", "2 hours ago", "3 days ago".
fn ago(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    let plural = |n: u64, unit: &str| {
        if n == 1 {
            format!("1 {unit} ago")
        } else {
            format!("{n} {unit}s ago")
        }
    };
    match minutes {
        0 => "just now".into(),
        1..60 => plural(minutes, "minute"),
        60..2880 => plural(minutes / 60, "hour"),
        _ => plural(minutes / 1440, "day"),
    }
}

impl Recovery {
    /// This window's copies in `dir`, named after the process.
    pub fn new(dir: PathBuf, port: Option<u16>) -> Self {
        Self::with_id(dir, std::process::id().to_string(), port)
    }

    pub fn with_id(dir: PathBuf, id: String, port: Option<u16>) -> Self {
        Self {
            dir,
            root: id.clone(),
            id,
            port,
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The copy for another tab of this window: tab 0 is the window's
    /// own, others are `<id>-<tab>`.
    pub fn sibling(&self, tab: u64) -> Self {
        let id = if tab == 0 {
            self.root.clone()
        } else {
            format!("{}-{tab}", self.root)
        };
        Self {
            dir: self.dir.clone(),
            root: self.root.clone(),
            id,
            port: self.port,
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether `meta` is one of this window's copies (any tab's).
    fn is_own(&self, meta: &Path) -> bool {
        let stem = meta.file_stem().map(|s| s.to_string_lossy().into_owned());
        stem.is_some_and(|s| {
            s == self.root
                || s.strip_prefix(&self.root)
                    .and_then(|rest| rest.strip_prefix('-'))
                    .is_some_and(|n| n.parse::<u64>().is_ok())
        })
    }

    fn document(&self) -> PathBuf {
        self.dir.join(format!("{}.ochre", self.id))
    }

    fn meta(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.id))
    }

    /// Writes a copy of `doc` on another thread, so drawing never waits on
    /// the disk. Returns false, writing nothing, while the last copy is
    /// still being written.
    pub fn write(&self, doc: Document, path: Option<PathBuf>, name: String) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let (dir, document, meta, port) =
            (self.dir.clone(), self.document(), self.meta(), self.port);
        let busy = self.busy.clone();
        let spawned = std::thread::Builder::new()
            .name("ochre-autosave".into())
            .spawn(move || {
                let _ = std::fs::create_dir_all(&dir);
                if file::save(&doc, &document).is_ok() {
                    let written = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    let info = json!({
                        "path": path.map(|p| p.display().to_string()),
                        "name": name,
                        "written": written,
                        "port": port,
                    });
                    let _ = std::fs::write(&meta, info.to_string());
                }
                busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.busy.store(false, Ordering::SeqCst);
        }
        spawned.is_ok()
    }

    /// Waits for a copy being written to finish.
    pub fn wait(&self) {
        while self.busy.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Removes this window's copy: the document was saved or closed.
    pub fn clear(&self) {
        self.wait();
        let _ = std::fs::remove_file(self.document());
        let _ = std::fs::remove_file(self.meta());
    }

    /// Whether this window has a copy on disk.
    #[cfg(test)]
    pub fn has_copy(&self) -> bool {
        self.document().exists()
    }

    /// Copies other windows left behind and that are not open any more,
    /// newest first.
    pub fn found(&self) -> Vec<Found> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<Found> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json") && !self.is_own(p))
            .filter_map(|meta| {
                let info: Value = serde_json::from_slice(&std::fs::read(&meta).ok()?).ok()?;
                let document = meta.with_extension("ochre");
                if !document.exists() {
                    return None;
                }
                if let Some(port) = info["port"].as_u64().and_then(|p| u16::try_from(p).ok())
                    && is_open(port)
                {
                    return None;
                }
                let age = info["written"].as_u64().and_then(|t| {
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH + Duration::from_secs(t))
                        .ok()
                });
                Some(Found {
                    document,
                    meta,
                    path: info["path"].as_str().map(PathBuf::from),
                    name: info["name"].as_str().unwrap_or("Untitled").to_owned(),
                    age,
                })
            })
            .collect();
        found.sort_by_key(|f| f.age);
        found
    }

    /// Takes a copy over as this window's own (so it stays safe until the
    /// document is saved) and opens it.
    pub fn take(&self, found: &Found) -> Result<Document, String> {
        self.wait();
        std::fs::rename(&found.document, self.document())
            .map_err(|e| format!("could not take the recovery copy: {e}"))?;
        let _ = std::fs::rename(&found.meta, self.meta());
        file::open(&self.document()).map_err(|e| e.to_string())
    }

    /// Throws a copy away.
    pub fn discard(found: &Found) {
        let _ = std::fs::remove_file(&found.document);
        let _ = std::fs::remove_file(&found.meta);
    }
}

/// Whether a window is listening on `port`.
fn is_open(port: u16) -> bool {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    TcpStream::connect_timeout(&at, ALIVE_TIMEOUT).is_ok()
}

/// The recovery folder inside the settings folder.
pub fn dir(settings: &Path) -> PathBuf {
    settings.join("recovery")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_core::Palette;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ochre-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_copy_left_behind_is_found_taken_and_cleared() {
        let dir = folder("found");
        let doc = Document::new(5, 3, Palette::starter()).unwrap();
        let crashed = Recovery::with_id(dir.clone(), "crashed".into(), None);
        assert!(crashed.write(
            doc,
            Some("art/lantern.ochre".into()),
            "lantern.ochre".into()
        ));
        crashed.wait();
        assert!(crashed.has_copy());

        let me = Recovery::with_id(dir.clone(), "me".into(), None);
        let found = me.found();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "lantern.ochre");
        assert_eq!(
            found[0].path.as_deref(),
            Some(Path::new("art/lantern.ochre"))
        );
        assert_eq!(found[0].describe(), "lantern.ochre, autosaved just now");
        assert!(crashed.found().is_empty(), "a window does not find its own");

        let doc = me.take(&found[0]).unwrap();
        assert_eq!((doc.width(), doc.height()), (5, 3));
        assert!(me.has_copy() && !crashed.has_copy());
        assert!(me.found().is_empty());
        me.clear();
        assert!(!me.has_copy());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_copy_from_an_open_window_is_left_alone() {
        let dir = folder("open");
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let doc = Document::new(2, 2, Palette::starter()).unwrap();
        let other = Recovery::with_id(dir.clone(), "other".into(), Some(port));
        other.write(doc, None, "Untitled".into());
        other.wait();
        let me = Recovery::with_id(dir.clone(), "me".into(), None);
        assert!(me.found().is_empty());
        drop(listener);
        assert_eq!(me.found().len(), 1, "once that window is gone");
        Recovery::discard(&me.found()[0]);
        assert!(me.found().is_empty() && !other.has_copy());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(ago(Duration::from_secs(30)), "just now");
        assert_eq!(ago(Duration::from_secs(60)), "1 minute ago");
        assert_eq!(ago(Duration::from_secs(600)), "10 minutes ago");
        assert_eq!(ago(Duration::from_secs(7200)), "2 hours ago");
        assert_eq!(ago(Duration::from_secs(3 * 86400)), "3 days ago");
    }
}
