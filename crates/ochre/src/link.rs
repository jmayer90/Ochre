//! The local connection between the Ochre window and `ochre mcp`.
//!
//! The window owns the document. It listens on 127.0.0.1 only, on a port the
//! system picks, and writes that port with a random token to a small file in
//! the user's temporary folder ([`window_file`]). `ochre mcp` reads the file,
//! connects, and must send the token before anything else, so a web page
//! posting to the port gets nowhere.
//!
//! After that, one JSON object per line each way: the client sends
//! `{"name": ..., "arguments": {...}}` and the window answers with the MCP
//! tool result for it (`content` and `isError`), images already encoded.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ochre_core::{Bounds, Effect, Session};
use serde_json::{Map, Value, json};

/// Version of this line protocol; both ends must match.
const LINK_VERSION: u64 = 1;
/// How long a client waits to connect, and both ends wait for the greeting.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const GREETING_TIMEOUT: Duration = Duration::from_secs(2);

/// Where a running window says how to reach it. `OCHRE_WINDOW_FILE`
/// overrides it, for tests and for running two Ochres side by side.
pub fn window_file() -> PathBuf {
    std::env::var_os("OCHRE_WINDOW_FILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("ochre-window.json"))
}

/// The documents open in the window, shared with the agents connected to
/// it. The one in front is `session`, which every command acts on; the
/// others wait in `others`, in tab order.
pub struct Shared {
    pub session: Session,
    /// The front document's tab id: ids stay with a document while it is
    /// open, so the window can keep each tab's view.
    pub front_id: u64,
    /// The other open documents and their ids, in tab order without the
    /// front one, which sits at `front`.
    pub others: Vec<(u64, Session)>,
    pub front: usize,
    next_id: u64,
    /// Goes up whenever a command may have changed what the window shows.
    pub revision: u64,
    /// The part of the canvas changed since the window last drew it.
    pub dirty: Dirty,
    /// Agents connected now.
    pub agents: usize,
    /// The last command an agent ran, for the status bar.
    pub last: Option<LastCommand>,
    /// The transaction the owner ended by editing while it was open, which
    /// the agents have not been told about yet.
    pub taken_over: Option<String>,
    /// The window's keymap file, which `set_key` writes, and how many times
    /// it has; the window reads the file again when this changes.
    pub keys_file: Option<std::path::PathBuf>,
    pub keys_revision: u64,
    /// Files another Ochre handed over to open here (see [`OPEN_HERE`]),
    /// waiting for the window to open them in tabs.
    pub to_open: Vec<PathBuf>,
}

/// What a second Ochre started with a file (a double-click in Explorer)
/// asks the open window, instead of opening a window of its own: open this
/// file in a tab and come to the front. Not a registry command, so agents
/// are not offered it as a tool.
pub const OPEN_HERE: &str = "open_in_window";

/// What part of the canvas needs drawing again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dirty {
    Nothing,
    /// These rectangles, which may overlap.
    Regions(Vec<Bounds>),
    All,
}

impl Dirty {
    /// Past this many rectangles, one around them all is cheaper to keep.
    const MAX_REGIONS: usize = 256;

    pub fn region(b: Bounds) -> Self {
        Dirty::Regions(vec![b])
    }

    pub fn regions(rects: Vec<Bounds>) -> Self {
        if rects.is_empty() {
            Dirty::Nothing
        } else {
            Dirty::Regions(rects)
        }
    }

    /// Adds another change.
    pub fn add(&mut self, other: Dirty) {
        let this = std::mem::replace(self, Dirty::Nothing);
        *self = match (this, other) {
            (Dirty::All, _) | (_, Dirty::All) => Dirty::All,
            (Dirty::Nothing, d) | (d, Dirty::Nothing) => d,
            (Dirty::Regions(mut a), Dirty::Regions(b)) => {
                a.extend(b);
                if a.len() > Self::MAX_REGIONS {
                    a = vec![around(&a)];
                }
                Dirty::Regions(a)
            }
        };
    }
}

/// The smallest rectangle holding all of `rects` (not empty).
fn around(rects: &[Bounds]) -> Bounds {
    let x = rects.iter().map(|b| b.x).min().unwrap_or(0);
    let y = rects.iter().map(|b| b.y).min().unwrap_or(0);
    let right = rects
        .iter()
        .map(|b| b.x + b.width as i32)
        .max()
        .unwrap_or(0);
    let bottom = rects
        .iter()
        .map(|b| b.y + b.height as i32)
        .max()
        .unwrap_or(0);
    Bounds {
        x,
        y,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    }
}

pub struct LastCommand {
    pub summary: String,
    pub ok: bool,
}

impl Shared {
    pub fn new(session: Session) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            session,
            front_id: 0,
            others: Vec::new(),
            front: 0,
            next_id: 1,
            revision: 1,
            dirty: Dirty::All,
            agents: 0,
            last: None,
            taken_over: None,
            keys_file: None,
            keys_revision: 0,
            to_open: Vec::new(),
        }))
    }
}

impl Shared {
    /// How many documents are open.
    pub fn tab_count(&self) -> usize {
        self.others.len() + 1
    }

    /// Each tab's id, name and whether it has unsaved changes, left to
    /// right.
    pub fn tabs(&self) -> Vec<(u64, String, bool)> {
        let mut tabs: Vec<(u64, String, bool)> = self
            .others
            .iter()
            .map(|(id, s)| (*id, s.name(), s.has_unsaved_changes()))
            .collect();
        tabs.insert(
            self.front,
            (
                self.front_id,
                self.session.name(),
                self.session.has_unsaved_changes(),
            ),
        );
        tabs
    }

    /// The session of the tab with `id`.
    pub fn tab(&self, id: u64) -> Option<&Session> {
        if id == self.front_id {
            return Some(&self.session);
        }
        self.others.iter().find(|(i, _)| *i == id).map(|(_, s)| s)
    }

    /// The front one has been swapped: everything shown changes.
    fn changed_front(&mut self) {
        self.dirty.add(Dirty::All);
        self.revision += 1;
    }

    /// Brings tab `k` (counted from the left) to the front; the clipboards
    /// go with it, so copying in one tab and pasting in another works.
    /// False if there is no such tab.
    pub fn switch_to(&mut self, k: usize) -> bool {
        if k >= self.tab_count() {
            return false;
        }
        if k == self.front {
            return true;
        }
        let at = if k < self.front { k } else { k - 1 };
        let (id, mut session) = self.others.remove(at);
        session.set_clipboards(self.session.clipboards());
        let old = std::mem::replace(&mut self.session, session);
        let back = if self.front < k {
            self.front
        } else {
            self.front - 1
        };
        self.others.insert(back, (self.front_id, old));
        self.front = k;
        self.front_id = id;
        self.changed_front();
        true
    }

    /// Opens `session` in a new tab just after the front one and brings it
    /// to the front, with the clipboards. Returns its id.
    pub fn add_tab(&mut self, mut session: Session) -> u64 {
        session.set_clipboards(self.session.clipboards());
        let old = std::mem::replace(&mut self.session, session);
        self.others.insert(self.front, (self.front_id, old));
        self.front += 1;
        self.front_id = self.next_id;
        self.next_id += 1;
        self.changed_front();
        self.front_id
    }

    /// Closes the front tab; the one to its left (or right) comes to the
    /// front. The last tab is never closed: it becomes a new untitled
    /// document instead. Returns the closed tab's id.
    pub fn close_front(&mut self) -> u64 {
        let closed = self.front_id;
        let clipboards = self.session.clipboards();
        if self.others.is_empty() {
            self.session = Session::default();
            self.front_id = self.next_id;
            self.next_id += 1;
        } else {
            let k = self.front.saturating_sub(1).min(self.others.len() - 1);
            let (id, session) = self.others.remove(k);
            self.session = session;
            self.front_id = id;
            self.front = k;
        }
        self.session.set_clipboards(clipboards);
        self.changed_front();
        closed
    }

    /// The tab showing the document saved at `path`, if one does.
    pub fn tab_with_path(&self, path: &Path) -> Option<usize> {
        let same = |s: &Session| {
            s.path().is_some_and(|p| {
                p == path
                    || std::fs::canonicalize(p).ok() == std::fs::canonicalize(path).ok()
                        && p.exists()
            })
        };
        (0..self.tab_count()).find(|&k| {
            same(if k == self.front {
                &self.session
            } else {
                &self.others[if k < self.front { k } else { k - 1 }].1
            })
        })
    }

    /// Puts `session` in place of the front document, as a tab of its own
    /// (a new id), keeping the clipboards. Returns its id.
    pub fn replace_front(&mut self, mut session: Session) -> u64 {
        session.set_clipboards(self.session.clipboards());
        self.session = session;
        self.front_id = self.next_id;
        self.next_id += 1;
        self.changed_front();
        self.front_id
    }

    /// The open documents, for agents: "Open documents (tabs): 0 lantern.ochre
    /// (in front), 1 Untitled 2 (unsaved)".
    pub fn describe_tabs(&self) -> String {
        let list: Vec<String> = self
            .tabs()
            .iter()
            .enumerate()
            .map(|(k, (_, name, unsaved))| {
                let mut text = format!("{k} {name}");
                match (k == self.front, *unsaved) {
                    (true, true) => text.push_str(" (in front, unsaved)"),
                    (true, false) => text.push_str(" (in front)"),
                    (false, true) => text.push_str(" (unsaved)"),
                    (false, false) => {}
                }
                text
            })
            .collect();
        format!(
            "Open documents (tabs): {}. Commands act on the one in front; switch_document brings another forward.",
            list.join(", ")
        )
    }

    /// `switch_document` from an agent.
    fn switch_document(&mut self, args: &Map<String, Value>) -> Result<String, String> {
        let k = match (args.get("index"), args.get("name").and_then(Value::as_str)) {
            (Some(i), None) => i
                .as_u64()
                .map(|i| i as usize)
                .ok_or("switch_document: index is a whole number")?,
            (None, Some(name)) => self
                .tabs()
                .iter()
                .position(|(_, n, _)| n == name)
                .ok_or_else(|| {
                    format!(
                        "switch_document: no document is called \"{name}\". {}",
                        self.describe_tabs()
                    )
                })?,
            _ => return Err("switch_document: give index or name, not both".into()),
        };
        if !self.switch_to(k) {
            return Err(format!(
                "switch_document: there is no tab {k}. {}",
                self.describe_tabs()
            ));
        }
        Ok(format!(
            "{} is in front. {}",
            self.session.name(),
            self.describe_tabs()
        ))
    }
}

/// Locks the shared state, carrying on if a thread panicked while holding
/// it: commands run under `catch_unwind`, so the session is still whole.
pub fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The window's end: accepts agents until dropped.
pub struct Listener {
    file: PathBuf,
    token: String,
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Listener {
    /// The port agents connect to; recovery copies record it, so a window
    /// can tell whether the window that wrote one is still open.
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wake the accept loop so it sees the stop flag.
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, self.port)),
            CONNECT_TIMEOUT,
        );
        // Remove the file only if it is still ours; a newer window may have
        // replaced it.
        if read_window_file(&self.file).is_some_and(|(_, token)| token == self.token) {
            let _ = std::fs::remove_file(&self.file);
        }
    }
}

/// Starts listening for agents and announces the port in `file`.
/// `changed` is called after every command that may have changed the view.
pub fn listen(
    shared: Arc<Mutex<Shared>>,
    file: &Path,
    changed: impl Fn() + Send + Sync + 'static,
) -> io::Result<Listener> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let token = new_token();
    write_window_file(file, port, &token)?;

    let stop = Arc::new(AtomicBool::new(false));
    let changed: Arc<dyn Fn() + Send + Sync> = Arc::new(changed);
    {
        let (stop, token) = (stop.clone(), token.clone());
        std::thread::Builder::new()
            .name("ochre-link".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    let (shared, changed, token) = (shared.clone(), changed.clone(), token.clone());
                    let _ = std::thread::Builder::new()
                        .name("ochre-agent".into())
                        .spawn(move || serve_agent(stream, &shared, &*changed, &token));
                }
            })?;
    }
    Ok(Listener {
        file: file.to_path_buf(),
        token,
        port,
        stop,
    })
}

fn serve_agent(stream: TcpStream, shared: &Mutex<Shared>, changed: &dyn Fn(), token: &str) {
    let _ = stream.set_nodelay(true);
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);

    // The greeting: the right token, or the connection closes.
    let _ = reader.get_ref().set_read_timeout(Some(GREETING_TIMEOUT));
    let mut line = String::new();
    let greeted = reader.read_line(&mut line).is_ok()
        && serde_json::from_str::<Value>(&line).is_ok_and(|hello| {
            hello["ochre"] == "hello" && hello["token"] == token && hello["version"] == LINK_VERSION
        });
    if !greeted || send(&mut writer, &json!({ "ok": true })).is_err() {
        return;
    }
    let _ = reader.get_ref().set_read_timeout(None);

    lock(shared).agents += 1;
    changed();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(request) => handle(shared, &request, changed),
            Err(e) => crate::mcp::tool_error(format!("Ochre window: not valid JSON: {e}")),
        };
        if send(&mut writer, &reply).is_err() {
            break;
        }
    }
    lock(shared).agents -= 1;
    changed();
}

fn handle(shared: &Mutex<Shared>, request: &Value, changed: &dyn Fn()) -> Value {
    let (Some(name), Some(args)) = (request["name"].as_str(), request["arguments"].as_object())
    else {
        return crate::mcp::tool_error("Ochre window: a request needs a name and arguments".into());
    };
    if name == OPEN_HERE {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return crate::mcp::tool_error(format!("{OPEN_HERE}: give the file's path"));
        };
        lock(shared).to_open.push(PathBuf::from(path));
        changed();
        let text = format!("Opening {path} in the Ochre window");
        return json!({ "content": [{ "type": "text", "text": text }], "isError": false });
    }
    if name == "switch_document" {
        let reply = {
            let mut state = lock(shared);
            let switched = state.switch_document(args);
            state.last = Some(LastCommand {
                summary: switched.clone().unwrap_or_else(|e| e.clone()),
                ok: switched.is_ok(),
            });
            match switched {
                Ok(text) => {
                    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
                }
                Err(e) => crate::mcp::tool_error(e),
            }
        };
        changed();
        return reply;
    }
    let reply = {
        let mut state = lock(shared);
        let keys = state.keys_file.clone();
        let mut ran =
            crate::mcp::run_tool_with_keys(&mut state.session, name, args, keys.as_deref());
        if name == "set_key" && ran.ok {
            state.keys_revision += 1;
        }
        // Info names the documents open in tabs, and which is in front.
        if name == "info"
            && ran.ok
            && let Some(content) = ran.result["content"].as_array_mut()
        {
            content.push(json!({ "type": "text", "text": state.describe_tabs() }));
        }
        if let Some(transaction) = state.taken_over.take()
            && let Some(content) = ran.result["content"].as_array_mut()
        {
            content.push(json!({ "type": "text", "text": taken_over(&transaction) }));
        }
        let effect = ochre_core::command::spec(name).map(|s| s.effect);
        if effect != Some(Effect::ReadOnly) {
            state.revision += 1;
        }
        // Drawing commands say which pixels they changed; any other edit
        // (layers, palette, undo, open) may change the whole picture.
        let dirty = match (effect, ran.change) {
            (Some(Effect::EditsDocument), Some(change)) if ran.ok => {
                change.bounds.map_or(Dirty::Nothing, Dirty::region)
            }
            (Some(Effect::EditsDocument), _) => Dirty::All,
            _ => Dirty::Nothing,
        };
        state.dirty.add(dirty);
        state.last = Some(LastCommand {
            summary: ran.summary,
            ok: ran.ok,
        });
        ran.result
    };
    changed();
    reply
}

/// What an agent is told after the owner edited during its transaction.
pub fn taken_over(transaction: &str) -> String {
    format!(
        "The owner edited by hand while transaction \"{transaction}\" was open, so Ochre          ended it there: its edits are one undo step, and later commands are not part of it.          Check the canvas with view before carrying on, and begin a new transaction if needed."
    )
}

fn send(writer: &mut TcpStream, value: &Value) -> io::Result<()> {
    let mut text = value.to_string();
    text.push('\n');
    writer.write_all(text.as_bytes())
}

/// The agent's end: a connection to a running window.
pub struct Link {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Link {
    /// Connects to the window named in `file`, if one is running. A file
    /// left by a window that is gone is removed.
    pub fn find(file: &Path) -> Option<Self> {
        let (port, token) = read_window_file(file)?;
        match Self::connect(port, &token) {
            Ok(link) => Some(link),
            Err(_) => {
                // Remove it only if no new window has replaced it meanwhile.
                if read_window_file(file).is_some_and(|(_, t)| t == token) {
                    let _ = std::fs::remove_file(file);
                }
                None
            }
        }
    }

    fn connect(port: u16, token: &str) -> io::Result<Self> {
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(GREETING_TIMEOUT))?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        send(
            &mut writer,
            &json!({ "ochre": "hello", "token": token, "version": LINK_VERSION }),
        )?;
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let answer: Value = serde_json::from_str(&line).map_err(io::Error::other)?;
        if answer["ok"] != true {
            return Err(io::Error::other("the window refused the connection"));
        }
        reader.get_ref().set_read_timeout(None)?;
        Ok(Self { reader, writer })
    }

    /// Runs a tool in the window and returns its MCP tool result. Relative
    /// paths are made absolute first: they mean the agent's folder, not the
    /// window's.
    pub fn call(&mut self, name: &str, args: &Map<String, Value>) -> io::Result<Value> {
        let mut args = args.clone();
        for key in ["path", "project"] {
            if let Some(Value::String(path)) = args.get(key)
                && Path::new(path).is_relative()
            {
                // Through components, so separators come out one way.
                let absolute: PathBuf = std::env::current_dir()?.join(path).components().collect();
                args.insert(key.into(), absolute.display().to_string().into());
            }
        }
        send(
            &mut self.writer,
            &json!({ "name": name, "arguments": args }),
        )?;
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the window closed the connection",
            ));
        }
        serde_json::from_str(&line).map_err(io::Error::other)
    }
}

fn write_window_file(file: &Path, port: u16, token: &str) -> io::Result<()> {
    let text = json!({ "port": port, "token": token, "pid": std::process::id() }).to_string();
    let temporary = file.with_extension("json.tmp");
    std::fs::write(&temporary, text)?;
    std::fs::rename(&temporary, file)
}

fn read_window_file(file: &Path) -> Option<(u16, String)> {
    let value: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let port = u16::try_from(value["port"].as_u64()?).ok()?;
    Some((port, value["token"].as_str()?.to_owned()))
}

/// 128 random bits as hex, from the standard library's randomly keyed hasher.
fn new_token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (0..2u64)
        .map(|i| {
            let mut h = RandomState::new().build_hasher();
            h.write_u64(i);
            h.write_u128(nanos);
            h.write_u32(std::process::id());
            format!("{:016x}", h.finish())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("ochre-link-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        file
    }

    fn args(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn an_agent_draws_into_the_windows_document() {
        let file = temp_file("draws");
        let shared = Shared::new(Session::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let listener = listen(shared.clone(), &file, move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();

        let mut link = Link::find(&file).expect("the window is found");
        let reply = link
            .call("new_document", &args(json!({ "width": 8, "height": 4 })))
            .unwrap();
        assert_eq!(reply["isError"], false);
        let reply = link
            .call(
                "line",
                &args(json!({ "x0": 0, "y0": 0, "x1": 7, "y1": 0, "color": 2 })),
            )
            .unwrap();
        assert_eq!(reply["isError"], false, "{reply}");

        {
            let state = lock(&shared);
            assert_eq!(state.session.document().width(), 8);
            assert_eq!(state.session.document().get(7, 0), Some(2));
            assert_eq!(state.agents, 1);
            assert!(state.revision >= 3);
            assert!(state.last.as_ref().unwrap().summary.starts_with("Line"));
        }
        // Connecting, and each command, asked the window to redraw.
        assert!(calls.load(Ordering::SeqCst) >= 3);

        // Command errors come back as tool errors, not broken connections.
        let reply = link.call("fill", &args(json!({ "x": 0 }))).unwrap();
        assert_eq!(reply["isError"], true);
        let reply = link.call("view", &args(json!({}))).unwrap();
        assert_eq!(reply["content"][1]["type"], "image");

        drop(link);
        drop(listener);
        assert!(!file.exists(), "the window file is removed on close");
    }

    /// A session on a new document `w` pixels wide.
    fn sized(w: u32) -> Session {
        let mut s = Session::default();
        s.run("new_document", &args(json!({ "width": w, "height": 2 })))
            .unwrap();
        s
    }

    fn widths(state: &Shared) -> Vec<u32> {
        let mut out: Vec<u32> = state
            .others
            .iter()
            .map(|(_, s)| s.document().width())
            .collect();
        out.insert(state.front, state.session.document().width());
        out
    }

    #[test]
    fn tabs_open_switch_and_close_in_order_with_the_clipboards() {
        let shared = Shared::new(sized(1));
        let mut state = lock(&shared);
        let two = state.add_tab(sized(2));
        state.add_tab(sized(3));
        assert_eq!(widths(&state), [1, 2, 3]);
        assert_eq!(state.front, 2);
        // Copy in the third, paste in the first.
        state
            .session
            .run("pixels", &args(json!({ "points": [[0, 0]], "color": 2 })))
            .unwrap();
        state.session.run("copy", &args(json!({}))).unwrap();
        assert!(state.switch_to(0));
        assert_eq!(widths(&state), [1, 2, 3], "the order stays");
        assert_eq!(state.session.document().width(), 1);
        state
            .session
            .run("paste", &args(json!({ "x": 0, "y": 0 })))
            .unwrap();
        assert_eq!(state.session.document().get(0, 0), Some(2));
        assert!(!state.switch_to(3));
        // A new tab goes just after the front one.
        state.add_tab(sized(4));
        assert_eq!(widths(&state), [1, 4, 2, 3]);
        assert_eq!(state.front, 1);
        // Closing brings the one to the left forward.
        state.switch_to(2);
        assert_eq!(state.front_id, two);
        assert_eq!(state.close_front(), two);
        assert_eq!(widths(&state), [1, 4, 3]);
        assert_eq!(state.front, 1);
        state.switch_to(0);
        state.close_front();
        assert_eq!(widths(&state), [4, 3]);
        assert_eq!(state.front, 0, "the first closed: its right-hand one");
        state.close_front();
        state.close_front();
        assert_eq!(state.tab_count(), 1, "the last becomes a new document");
        assert_eq!(state.session.document().width(), 32);
    }

    #[test]
    fn an_agent_lists_and_switches_documents() {
        let file = temp_file("tabs");
        let named = |w: u32, name: &str| {
            let doc = ochre_core::Document::new(w, 2, ochre_core::Palette::starter()).unwrap();
            Session::recovered(doc, None, Some(name.into()))
        };
        let shared = Shared::new(named(5, "sky.png"));
        lock(&shared).add_tab(named(6, "walk.png"));
        let listener = listen(shared.clone(), &file, || {}).unwrap();
        let mut link = Link::find(&file).expect("the window is found");
        let reply = link.call("info", &args(json!({}))).unwrap();
        let text = reply["content"].to_string();
        assert!(
            text.contains("0 sky.png") && text.contains("1 walk.png (in front"),
            "{text}"
        );
        let reply = link
            .call("switch_document", &args(json!({ "name": "sky.png" })))
            .unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
        assert_eq!(lock(&shared).session.document().width(), 5);
        let reply = link
            .call("switch_document", &args(json!({ "index": 1 })))
            .unwrap();
        assert_eq!(reply["isError"], false);
        assert_eq!(lock(&shared).session.document().width(), 6);
        // Commands act on the one in front.
        link.call("pixels", &args(json!({ "points": [[0, 0]], "color": 3 })))
            .unwrap();
        assert_eq!(lock(&shared).session.document().get(0, 0), Some(3));
        let reply = link
            .call("switch_document", &args(json!({ "index": 7 })))
            .unwrap();
        assert_eq!(reply["isError"], true);
        assert!(reply["content"].to_string().contains("no tab 7"), "{reply}");
        drop(link);
        drop(listener);
    }

    /// A second Ochre started with a file hands it to the open window,
    /// which opens it on its next frame.
    #[test]
    fn a_second_ochre_hands_its_file_to_the_open_window() {
        let file = temp_file("open-here");
        let shared = Shared::new(Session::default());
        let _listener = listen(shared.clone(), &file, || {}).unwrap();
        let mut link = Link::find(&file).unwrap();
        let path = std::env::temp_dir().join("lantern.ochre");
        let reply = link
            .call(
                OPEN_HERE,
                &args(json!({ "path": path.display().to_string() })),
            )
            .unwrap();
        assert_eq!(reply["isError"], false);
        assert_eq!(lock(&shared).to_open, [path]);
        let refused = link.call(OPEN_HERE, &args(json!({}))).unwrap();
        assert_eq!(refused["isError"], true);
    }

    #[test]
    fn a_wrong_token_is_refused() {
        let file = temp_file("token");
        let shared = Shared::new(Session::default());
        let listener = listen(shared.clone(), &file, || {}).unwrap();
        assert!(Link::connect(listener.port(), "not-the-token").is_err());
        assert_eq!(lock(&shared).agents, 0);
        assert!(Link::find(&file).is_some());
    }

    #[test]
    fn a_web_page_posting_to_the_port_gets_nothing() {
        let file = temp_file("http");
        let shared = Shared::new(Session::default());
        let listener = listen(shared.clone(), &file, || {}).unwrap();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, listener.port())).unwrap();
        stream
            .write_all(
                b"POST / HTTP/1.1\r\nHost: localhost\r\n\r\n\
                  {\"name\":\"new_document\",\"arguments\":{\"width\":2,\"height\":2}}\n",
            )
            .unwrap();
        let mut answer = String::new();
        let _ = BufReader::new(stream).read_line(&mut answer);
        assert_eq!(answer, "", "the connection closes without a reply");
        assert_eq!(lock(&shared).session.document().width(), 32);
    }

    #[test]
    fn a_stale_window_file_is_ignored_and_removed() {
        let file = temp_file("stale");
        // A port nothing listens on: bind one, note it, and close it.
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        write_window_file(&file, port, "gone").unwrap();
        assert!(Link::find(&file).is_none());
        assert!(!file.exists());
        assert!(Link::find(&file).is_none(), "no file, no window");
    }

    #[test]
    fn relative_paths_mean_the_agents_folder() {
        let file = temp_file("paths");
        let shared = Shared::new(Session::default());
        let _listener = listen(shared.clone(), &file, || {}).unwrap();
        let mut link = Link::find(&file).unwrap();
        let name = format!("link-test-{}.ochre", std::process::id());
        let reply = link.call("save", &args(json!({ "path": name }))).unwrap();
        assert_eq!(reply["isError"], false, "{reply}");
        let saved = std::env::current_dir().unwrap().join(&name);
        assert_eq!(lock(&shared).session.path(), Some(saved.as_path()));
        std::fs::remove_file(saved).unwrap();
    }

    #[test]
    fn the_window_learns_what_part_of_the_canvas_changed() {
        let file = temp_file("dirty");
        let shared = Shared::new(Session::default());
        let _listener = listen(shared.clone(), &file, || {}).unwrap();
        let mut link = Link::find(&file).unwrap();
        let take = || std::mem::replace(&mut lock(&shared).dirty, Dirty::Nothing);
        assert_eq!(take(), Dirty::All, "a new window draws everything");

        let line = json!({ "x0": 2, "y0": 3, "x1": 5, "y1": 3, "color": 1 });
        link.call("line", &args(line)).unwrap();
        let dot = json!({ "points": [[9, 7]], "color": 1 });
        link.call("pixels", &args(dot)).unwrap();
        let line = Bounds {
            x: 2,
            y: 3,
            width: 4,
            height: 1,
        };
        let dot = Bounds {
            x: 9,
            y: 7,
            width: 1,
            height: 1,
        };
        assert_eq!(
            take(),
            Dirty::Regions(vec![line, dot]),
            "a rectangle for each edit"
        );

        link.call("info", &args(json!({}))).unwrap();
        link.call("pixels", &args(json!({ "points": [[9, 7]], "color": 1 })))
            .unwrap();
        assert_eq!(take(), Dirty::Nothing, "a query or a no-op changes nothing");

        link.call("add_layer", &args(json!({}))).unwrap();
        assert_eq!(take(), Dirty::All, "layer changes redraw everything");
        link.call("undo", &args(json!({}))).unwrap();
        assert_eq!(take(), Dirty::All);
        link.call("fill", &args(json!({ "x": 0 }))).unwrap();
        assert_eq!(take(), Dirty::All, "a failed edit redraws to be safe");
    }

    #[test]
    fn many_regions_become_one() {
        let px = |x: i32| Bounds {
            x,
            y: 0,
            width: 1,
            height: 1,
        };
        let mut d = Dirty::Nothing;
        for x in 0..300 {
            d.add(Dirty::region(px(x)));
        }
        let Dirty::Regions(rects) = &d else {
            panic!("{d:?}")
        };
        assert!(rects.len() <= Dirty::MAX_REGIONS);
        assert_eq!(around(rects), around(&(0..300).map(px).collect::<Vec<_>>()));
        d.add(Dirty::All);
        assert_eq!(d, Dirty::All);
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(new_token(), new_token());
        assert_eq!(new_token().len(), 32);
    }
}
