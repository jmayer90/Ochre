//! The Ochre window: the owner draws in it, and it updates live as an agent
//! connected through `ochre mcp` draws into it.
//!
//! The document lives in [`link::Shared`]; agents change it from the link's
//! threads and ask for a repaint, and the owner's tools change it from here.
//! Each frame re-uploads the part of the canvas that changed.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui::{
    self, Color32, ColorImage, CursorIcon, Event, Pos2, Rect, Sense, StrokeKind, TextureHandle,
    TextureOptions, Vec2, ViewportCommand, pos2, vec2,
};
use eframe::egui::{Modifiers, PointerButton};
use ochre_core::render::{self, Backdrop, RenderOptions};
use ochre_core::selection::Run;
use ochre_core::shapes::{self, MAX_BRUSH, Point};
use ochre_core::{Blend, Bounds, Command, Image, Mask, Ramp, Reference, Rgba, Session};
use serde_json::{Map, Value};

use crate::files::{Asker, Recent};
use crate::keymap::Keymap;
use crate::keymap::{self, Action};
use crate::link::{self, Dirty, Listener, Shared};
use crate::prefs::{self, Prefs, Theme};
use crate::recovery::{self, Found, Recovery};
use crate::tools::{Brush, PenMode, Settings, Tool};

mod animation;
mod dock;
mod free;
mod icons;
mod layers;
mod menus;
mod palette;
mod panels;
#[cfg(test)]
mod pictures;
mod reference;
mod selection;
mod settings_sync;
mod symmetry;
mod tabs;
mod terrain;
mod tile_editor;
mod tiles;
use menus::{Form, LastExport, Pending, Request};

/// Zoom steps, in screen pixels per canvas pixel.
const ZOOMS: [u32; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];
/// The grid shows from this zoom up.
const GRID_FROM: u32 = 4;
/// Space kept around the canvas when fitting it, in screen pixels.
const FIT_MARGIN: f32 = 24.0;
/// Checker squares are at least this many screen pixels and a whole number
/// of canvas pixels, as in the core's renderer.
const CHECKER_MIN_CELL: u32 = 8;
/// How far to drag sideways with Z held to zoom one step, in points.
const ZOOM_DRAG: f32 = 40.0;

const TEXTURE: TextureOptions = TextureOptions::NEAREST;

const BACKGROUND: Color32 = Color32::from_gray(52);
/// The tool bar's width, and its icon buttons' size, in points.
const TOOL_BAR_WIDTH: f32 = 76.0;
const TOOL_BUTTON: f32 = 30.0;
const CHECKER_LIGHT: Color32 = Color32::from_gray(0xe8);
const CHECKER_DARK: Color32 = Color32::from_gray(0xc8);
const GRID: Color32 = Color32::from_rgba_unmultiplied_const(0x60, 0x60, 0x60, 72);
const CONNECTED: Color32 = Color32::from_rgb(0x6a, 0xbe, 0x6a);
const FAILED: Color32 = Color32::from_rgb(0xe0, 0x6c, 0x5a);

/// Opens the window, with `file` open in it if given, and returns when it
/// closes.
pub fn run(file: Option<PathBuf>) -> Result<(), String> {
    // Ochre is open already: it opens the file in a tab, and that is all
    // (a double-click on a file in Explorer).
    if let Some(path) = &file
        && let Some(mut open) = link::Link::find(&link::window_file())
    {
        let mut args = Map::new();
        args.insert("path".into(), Value::String(path.display().to_string()));
        if open
            .call(link::OPEN_HERE, &args)
            .is_ok_and(|reply| reply["isError"] == false)
        {
            return Ok(());
        }
    }
    let mut session = Session::default();
    // A file that will not open still opens the window, which says why:
    // started from Explorer, there is nowhere else to say it.
    let mut not_opened = None;
    if let Some(path) = &file {
        let mut args = Map::new();
        args.insert("path".into(), Value::String(path.display().to_string()));
        if let Err(e) = session.run("open", &args) {
            not_opened = Some(e.to_string());
        }
    }
    let shared = Shared::new(session);
    let dir = crate::files::settings_dir();
    let settings = dir.as_ref().map(|d| d.join("settings.json"));
    let prefs = settings.as_deref().map(Prefs::load).unwrap_or_default();
    let keymap_file = dir.as_ref().map(|d| d.join("keys.txt"));
    let (keymap, keymap_problems) = match &keymap_file {
        Some(path) => Keymap::load(path),
        None => (Keymap::default(), Vec::new()),
    };
    keymap::install(keymap);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Ochre")
            .with_inner_size(prefs.size.unwrap_or(prefs::WINDOW_SIZE))
            .with_maximized(prefs.maximized)
            .with_min_inner_size([480.0, 320.0])
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon-32.rgba")).to_vec(),
                width: 32,
                height: 32,
            })),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Ochre",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            let listener = link::listen(shared.clone(), &link::window_file(), move || {
                ctx.request_repaint();
            });
            let port = listener.as_ref().ok().map(Listener::port);
            let mut app = App::new(&cc.egui_ctx, shared, listener);
            app.recent = Recent::load(settings.clone());
            app.asker = Asker::Native;
            app.system_clipboard = true;
            app.animate = true;
            app.settings = prefs.tools.clone();
            cc.egui_ctx.set_theme(prefs.theme.preference());
            app.prefs = prefs;
            app.prefs_file = settings;
            link::lock(&app.shared).keys_file = keymap_file.clone();
            app.keymap_file = keymap_file;
            if !keymap_problems.is_empty() {
                let n = keymap_problems.len();
                app.tell((
                    format!("{n} line(s) of the keymap file were skipped; see Settings"),
                    false,
                ));
            }
            app.keymap_problems = keymap_problems;
            if let Some(dir) = &dir {
                let recovery = Recovery::new(recovery::dir(dir), port);
                app.found = recovery.found();
                app.recovery = Some(recovery);
            }
            match (&file, not_opened) {
                (Some(path), None) => app
                    .recent
                    .add(&std::path::absolute(path).unwrap_or(path.clone())),
                (_, Some(message)) => app.tell((message, false)),
                (None, None) => {}
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| format!("the window could not open: {e}"))
}

/// The canvas, or part of it, as the window's texture: one screen pixel per
/// canvas pixel, transparent where nothing is drawn (the window paints its
/// own checkerboard and grid around it).
fn render_options(region: Option<Bounds>) -> RenderOptions {
    RenderOptions {
        zoom: 1,
        region,
        grid: false,
        backdrop: Backdrop::None,
        reference: false,
    }
}

/// What the mouse is doing on the canvas, from press to release.
#[derive(Clone, Copy, Debug)]
enum Gesture {
    /// A pen or eraser stroke.
    Draw {
        button: PointerButton,
    },
    /// A shape being dragged out, previewed on the canvas.
    Shape {
        button: PointerButton,
        tool: Tool,
        from: Point,
        to: Point,
    },
    /// Picking colours while the button is down.
    Pick {
        button: PointerButton,
    },
    Pan {
        button: PointerButton,
    },
    Zoom {
        at: Pos2,
        travel: f32,
        stepped: bool,
        out: bool,
    },
    /// A rectangle being dragged out with the Select tool.
    Select {
        button: PointerButton,
        from: Point,
        to: Point,
        mode: &'static str,
    },
    /// Floating pixels being dragged, which had moved `start` when the
    /// drag began at `from`.
    Move {
        button: PointerButton,
        from: Point,
        start: (i32, i32),
    },
    /// The reference picture being dragged from screen point `from`; it
    /// was at `start` then.
    Reference {
        from: Pos2,
        start: (i32, i32),
    },
    /// The tile stamp held down; the slots it passed over are in
    /// `App::tiles`, placed on release.
    Stamp {
        button: PointerButton,
    },
    /// The tile offset tool dragged from pixel `from`, having shifted the
    /// tile by `moved` so far.
    TileOffset {
        from: Point,
        moved: (i32, i32),
    },
    /// The symmetry axes being dragged to a new place.
    Axes,
    /// Slots being dragged across for a new animation, first to last.
    Frames {
        from: usize,
        to: usize,
    },
    /// The terrain brush held down; the points it passed are in
    /// `App::terrain`, painted on release.
    Terrain {
        button: PointerButton,
    },
    /// The free transform box dragged from canvas point `from`, when its
    /// transform was `start`.
    Free {
        drag: free::FreeDrag,
        from: (f64, f64),
        start: ochre_core::FreeTransform,
    },
}

impl Gesture {
    fn button(self) -> PointerButton {
        match self {
            Gesture::Draw { button }
            | Gesture::Shape { button, .. }
            | Gesture::Pick { button }
            | Gesture::Pan { button }
            | Gesture::Select { button, .. }
            | Gesture::Move { button, .. }
            | Gesture::Stamp { button }
            | Gesture::Terrain { button } => button,
            Gesture::Zoom { .. }
            | Gesture::Reference { .. }
            | Gesture::TileOffset { .. }
            | Gesture::Axes
            | Gesture::Free { .. }
            | Gesture::Frames { .. } => PointerButton::Primary,
        }
    }

    /// Whether it is drawing on the canvas, live.
    fn is_live(self) -> bool {
        matches!(
            self,
            Gesture::Draw { .. } | Gesture::Shape { .. } | Gesture::Move { .. }
        )
    }
}

/// Keys held down this frame that change what the mouse does.
#[derive(Clone, Copy, Default)]
struct Held {
    pan: bool,
    zoom: bool,
    alt: bool,
}

/// What a shape being dragged is, for the status bar.
fn describe(command: &Command) -> Option<String> {
    Some(match command {
        Command::Line { from, to, .. } => {
            let (w, h) = ((to.0 - from.0).abs() + 1, (to.1 - from.1).abs() + 1);
            format!("line {w} × {h} from {}, {}", from.0, from.1)
        }
        Command::Rect {
            x,
            y,
            width,
            height,
            ..
        } => format!("rectangle {width} × {height} at {x}, {y}"),
        Command::Ellipse {
            x,
            y,
            width,
            height,
            ..
        } => format!("ellipse {width} × {height} at {x}, {y}"),
        _ => return None,
    })
}

struct App {
    shared: Arc<Mutex<Shared>>,
    /// Kept so agents can connect while the window is open.
    _listener: Option<Listener>,
    listen_error: Option<String>,

    canvas: Option<TextureHandle>,
    checker: TextureHandle,
    /// The revision the canvas texture shows.
    shown: u64,
    size: [u32; 2],
    info: Info,

    /// Screen pixels per canvas pixel.
    zoom: u32,
    /// Where the canvas's top-left corner sits, from the panel's corner, in
    /// points.
    offset: Vec2,
    fit: bool,
    /// The canvas on screen, last frame.
    canvas_rect: Rect,
    /// The canvas pixel under the pointer, from the last frame.
    hover: Option<Hover>,

    tool: Tool,
    settings: Settings,
    primary: u8,
    secondary: u8,
    gesture: Option<Gesture>,
    /// The pointer's last position, for panning.
    pointer: Option<Pos2>,
    /// Where the last stroke ended, for Shift-click lines.
    last_point: Option<Point>,
    /// Modifier keys held now.
    modifiers: Modifiers,
    /// The shape shown on the canvas while dragging.
    previewed: Option<Command>,

    title: String,
    /// Unsaved changes would be lost: waiting for the owner to say what to
    /// do.
    pending: Option<Pending>,
    may_close: bool,
    save_error: Option<String>,
    /// One of the window's own dialogs.
    form: Option<Form>,
    /// System file dialogs to open at the end of this frame.
    requests: Vec<Request>,
    /// What the last command from the window did, and whether it worked.
    notice: Option<(String, bool)>,
    recent: Recent,
    asker: Asker,
    last_export: Option<LastExport>,
    /// Copy and paste go through the system clipboard (off in tests).
    system_clipboard: bool,
    /// The picture last put on (or taken from) the system clipboard, to
    /// tell Ochre's own copies from pictures copied elsewhere.
    copied: Option<Image>,

    /// The document's selection, and its outline once worked out.
    selection: Option<Arc<Mask>>,
    outline: Option<(Arc<Mask>, Vec<Run>)>,
    /// The ants march and notices fade (off in tests, which wait for the
    /// window to settle).
    animate: bool,

    thumbnails: layers::Thumbnails,
    /// A layer row being dragged to a new place.
    layer_drag: Option<usize>,
    /// The group chosen in the layers panel: the opacity slider is its.
    selected_group: Option<usize>,
    /// The step the History panel last scrolled to.
    history_at: Option<usize>,
    /// A group being renamed in the layers panel, and the name so far.
    renaming_group: Option<(usize, String)>,
    /// A group's opacity, in percent, while its slider is dragged.
    group_opacity: Option<u32>,
    /// The gradient dialog's last colours between and hue shift.
    last_gradient: (u32, u32),
    /// The free transform box, while it shows.
    free: Option<free::FreeView>,
    /// A layer being renamed, and the name so far.
    renaming: Option<(usize, String)>,
    /// A palette colour being dragged to a new place.
    palette_drag: Option<u8>,
    editor: Option<palette::Editor>,
    delete_ask: Option<palette::DeleteAsk>,
    /// A palette file previewed in place of the document's.
    swap: Option<palette::Swap>,
    /// The colours the canvas texture was last drawn with, in place of the
    /// palette's.
    shown_swap: Option<Vec<Rgba>>,
    /// The reference picture's texture; the reference as a drag or slider
    /// is changing it; whether dragging on the canvas moves it.
    reference_texture: Option<reference::RefTexture>,
    reference_preview: Option<Reference>,
    moving_reference: bool,
    /// The tile stamp and the tile pictures shown.
    tiles: tiles::TileView,
    /// Dragging on the canvas moves the symmetry axes; where a drag has
    /// them, in half pixels, until let go.
    moving_axes: bool,
    /// The last click with the selection tool, for a double click.
    last_select_click: Option<(Point, Instant)>,
    /// The front session's settings revision taken in, and its tab; and
    /// the keymap file's revision from `set_key`.
    settings_seen: u64,
    settings_front: u64,
    keys_seen: u64,
    axes_preview: Option<(i32, i32)>,
    /// The animation shown, its frame, playing, onion skins and frame
    /// edit.
    anim: animation::AnimView,
    /// The terrain brush's set, terrain and drag.
    terrain: terrain::TerrainView,

    /// The tab the window's view state belongs to, and the views of the
    /// tabs not in front.
    front_id: u64,
    views: std::collections::HashMap<u64, tabs::TabView>,

    /// What the window remembers between runs, and where (none in tests).
    prefs: Prefs,
    prefs_file: Option<PathBuf>,
    /// The Settings window is open.
    settings_open: bool,
    /// The keymap file, and the lines of it that were skipped.
    keymap_file: Option<PathBuf>,
    keymap_problems: Vec<String>,
    /// When the notice first showed, in egui's time; `None` until shown.
    notice_at: Option<f64>,
    /// The canvas panel on screen, last frame.
    view_rect: Rect,
    /// Recovery copies (none in tests), copies left by an earlier run, and
    /// whether this window has one on disk.
    recovery: Option<Recovery>,
    found: Vec<Found>,
    recovery_copy: bool,
    /// The revision last autosaved, and when.
    autosaved: u64,
    last_autosave: Instant,

    show_stats: bool,
    /// Time to turn the document into the canvas texture, last time.
    update_ms: f64,
    /// CPU time of the last frame, from eframe.
    frame_ms: f32,
    /// From reading the mouse to the canvas texture updated, in the last
    /// frame that drew, and the most in the stroke so far.
    draw_ms: f64,
    draw_worst_ms: f64,
}

/// What the panels show, copied out of the shared state each frame.
#[derive(Default)]
struct Info {
    /// The open documents, left to right (id, name, unsaved), and which
    /// is in front.
    tabs: Vec<(u64, String, bool)>,
    front_tab: usize,
    layers: Vec<LayerInfo>,
    groups: Vec<GroupInfo>,
    current: usize,
    palette: Vec<(Color32, String)>,
    colors: Vec<Rgba>,
    ramps: Vec<Ramp>,
    path: Option<PathBuf>,
    /// The document's name, for the title, and the file name to suggest.
    name: String,
    file_name: String,
    unsaved: bool,
    /// The next undo and redo steps' names.
    undo: Option<String>,
    redo: Option<String>,
    /// Every undo step's name, oldest first, and every redo step's, next
    /// first.
    undo_steps: Vec<String>,
    redo_steps: Vec<String>,
    /// How many pixels are selected, and the rectangle around them.
    selected: Option<(usize, Bounds)>,
    /// How far floating pixels have moved, while there are some.
    floating: Option<(i32, i32)>,
    agents: usize,
    last: Option<(String, bool)>,
    reference: Option<Reference>,
    tiles: tiles::TileInfo,
    /// The terrain sets, copied when they change.
    terrains: Vec<ochre_core::terrain::TerrainSet>,
    symmetry: ochre_core::Symmetry,
    animations: Vec<ochre_core::Animation>,
}

struct LayerInfo {
    name: String,
    visible: bool,
    opacity: u8,
    blend: Blend,
    solo: bool,
    mute: bool,
    group: Option<u16>,
}

/// A group of layers, as the layers panel shows it.
struct GroupInfo {
    name: String,
    visible: bool,
    opacity: u8,
    open: bool,
    solo: bool,
    mute: bool,
}

struct Hover {
    x: i32,
    y: i32,
    index: Option<u8>,
}

impl App {
    fn new(
        ctx: &egui::Context,
        shared: Arc<Mutex<Shared>>,
        listener: std::io::Result<Listener>,
    ) -> Self {
        // Ctrl+= and Ctrl+- zoom the canvas, not the whole interface.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        ctx.set_theme(Theme::default().preference());
        let checker = ctx.load_texture(
            "checker",
            ColorImage::new(
                [2, 2],
                vec![CHECKER_LIGHT, CHECKER_DARK, CHECKER_DARK, CHECKER_LIGHT],
            ),
            TextureOptions::NEAREST_REPEAT,
        );
        let (listener, listen_error) = match listener {
            Ok(l) => (Some(l), None),
            Err(e) => (None, Some(e.to_string())),
        };
        Self {
            shared,
            _listener: listener,
            listen_error,
            canvas: None,
            checker,
            shown: 0,
            size: [0, 0],
            info: Info::default(),
            zoom: 1,
            offset: Vec2::ZERO,
            fit: true,
            canvas_rect: Rect::NOTHING,
            hover: None,
            tool: Tool::Pen,
            settings: Settings::default(),
            primary: 1,
            secondary: 0,
            gesture: None,
            pointer: None,
            last_point: None,
            modifiers: Modifiers::NONE,
            previewed: None,
            title: String::new(),
            pending: None,
            may_close: false,
            save_error: None,
            form: None,
            requests: Vec::new(),
            notice: None,
            recent: Recent::default(),
            asker: Asker::Script(Default::default()),
            last_export: None,
            system_clipboard: false,
            copied: None,
            selection: None,
            outline: None,
            animate: false,
            thumbnails: layers::Thumbnails::default(),
            layer_drag: None,
            selected_group: None,
            history_at: None,
            renaming_group: None,
            group_opacity: None,
            last_gradient: (4, 0),
            free: None,
            renaming: None,
            palette_drag: None,
            editor: None,
            delete_ask: None,
            swap: None,
            shown_swap: None,
            reference_texture: None,
            reference_preview: None,
            moving_reference: false,
            tiles: tiles::TileView::default(),
            moving_axes: false,
            last_select_click: None,
            settings_seen: 0,
            settings_front: u64::MAX,
            keys_seen: 0,
            axes_preview: None,
            anim: animation::AnimView::default(),
            front_id: 0,
            views: std::collections::HashMap::new(),
            terrain: terrain::TerrainView::default(),
            prefs: Prefs::default(),
            prefs_file: None,
            settings_open: false,
            keymap_file: None,
            keymap_problems: Vec::new(),
            notice_at: None,
            view_rect: Rect::NOTHING,
            recovery: None,
            found: Vec::new(),
            recovery_copy: false,
            autosaved: 0,
            last_autosave: Instant::now(),
            show_stats: std::env::var_os("OCHRE_STATS").is_some(),
            frame_ms: 0.0,
            update_ms: 0.0,
            draw_ms: 0.0,
            draw_worst_ms: 0.0,
        }
    }

    fn brush(&self) -> Brush {
        self.settings.brush(self.tool)
    }

    /// The colour a mouse button draws with, then the other one.
    fn colors(&self, button: PointerButton) -> (u8, u8) {
        if button == PointerButton::Secondary {
            (self.secondary, self.primary)
        } else {
            (self.primary, self.secondary)
        }
    }

    /// Copies what changed out of the shared state. A changed rectangle is
    /// redrawn in place while the lock is held (it is small); for anything
    /// else the document is copied out and drawn whole after the lock is
    /// released, so agents never wait on a full redraw.
    fn sync(&mut self, ctx: &egui::Context) {
        let mut whole = None;
        // A handle of its own, so the view can change while it is locked.
        let shared = self.shared.clone();
        // An agent's set_key wrote the keymap file: read it again.
        let keys = link::lock(&shared).keys_revision;
        if keys != self.keys_seen {
            self.keys_seen = keys;
            self.reload_keys();
        }
        {
            let mut state = link::lock(&shared);
            self.info.agents = state.agents;
            self.info.last = state.last.as_ref().map(|l| (l.summary.clone(), l.ok));
            self.sync_settings(&mut state, ctx);
            let preview = self.preview_colors();
            if preview != self.shown_swap {
                self.shown_swap = preview;
                state.dirty.add(Dirty::All);
                state.revision += 1;
            }
            if state.revision == self.shown {
                return;
            }
            self.shown = state.revision;
            if state.front_id != self.front_id {
                self.change_tab(&state);
            }
            self.info.tabs = state.tabs();
            self.info.front_tab = state.front;
            self.thumbnails.mark_stale();
            let dirty = std::mem::replace(&mut state.dirty, Dirty::Nothing);
            let doc = state.session.document();
            let size = [doc.width(), doc.height()];
            let resized = size != self.size;
            if resized {
                self.size = size;
                self.fit = true;
            }
            self.info.layers = doc
                .layers()
                .iter()
                .map(|l| LayerInfo {
                    name: l.props.name.clone(),
                    visible: l.props.visible,
                    opacity: l.props.opacity,
                    blend: l.props.blend,
                    solo: l.view.solo,
                    mute: l.view.mute,
                    group: l.props.group,
                })
                .collect();
            self.info.groups = doc
                .groups()
                .iter()
                .map(|g| GroupInfo {
                    name: g.name.clone(),
                    visible: g.visible,
                    opacity: g.opacity,
                    open: g.open,
                    solo: g.view.solo,
                    mute: g.view.mute,
                })
                .collect();
            if self
                .selected_group
                .is_some_and(|g| g >= self.info.groups.len())
            {
                self.selected_group = None;
            }
            self.info.current = doc.current_layer();
            self.info.colors = doc.palette().colors().to_vec();
            self.info.ramps = doc.palette().ramps().to_vec();
            self.info.palette = doc
                .palette()
                .colors()
                .iter()
                .map(|c| {
                    (
                        Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a),
                        c.to_hex(),
                    )
                })
                .collect();
            let path = state.session.path().map(PathBuf::from);
            if path != self.info.path
                && let Some(p) = &path
            {
                self.recent
                    .add(&std::path::absolute(p).unwrap_or(p.clone()));
            }
            self.info.path = path;
            self.info.name = state.session.name();
            self.info.file_name = state.session.file_name();
            self.info.unsaved = state.session.has_unsaved_changes();
            let history = state.session.history();
            self.info.undo = history.can_undo().map(String::from);
            self.info.redo = history.can_redo().map(String::from);
            // Copied again only when the history changed shape.
            if history.undo_depth() != self.info.undo_steps.len()
                || history.redo_depth() != self.info.redo_steps.len()
                || self.info.undo != self.info.undo_steps.last().cloned()
                || self.info.redo != self.info.redo_steps.first().cloned()
            {
                self.info.undo_steps = history.undo_labels().map(String::from).collect();
                self.info.redo_steps = history.redo_labels().map(String::from).collect();
            }
            let selection = doc.selection_shared();
            let same = match (&selection, &self.selection) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if !same {
                self.info.selected = selection
                    .as_ref()
                    .and_then(|m| m.bounds().map(|b| (m.count(), b)));
                self.selection = selection;
            }
            self.info.floating = state.session.floating();
            self.info.reference = doc.reference().cloned();
            if self.info.reference.is_none() {
                // Gone by undo or an agent: the mouse goes back to drawing.
                self.moving_reference = false;
                self.reference_preview = None;
            }
            self.info.tiles = tiles::TileInfo::read(&state.session);
            self.info.symmetry = doc.symmetry();
            if doc.animations() != self.info.animations.as_slice() {
                self.info.animations = doc.animations().to_vec();
            }
            if doc.terrain_sets() != self.info.terrains.as_slice() {
                self.info.terrains = doc.terrain_sets().to_vec();
            }
            if self.tool.needs_tiles() && self.info.tiles.grid.is_none() {
                self.tool = Tool::Pen;
            }

            match (dirty, &mut self.canvas) {
                (Dirty::Regions(rects), Some(texture)) if !resized => {
                    let started = Instant::now();
                    for b in rects {
                        let swap = self.shown_swap.as_deref();
                        if let Ok(image) = render::render_with(doc, swap, &render_options(Some(b)))
                        {
                            let size = [image.width as usize, image.height as usize];
                            let image = ColorImage::from_rgba_unmultiplied(size, &image.rgba);
                            texture.set_partial([b.x as usize, b.y as usize], image, TEXTURE);
                        }
                    }
                    self.update_ms = started.elapsed().as_secs_f64() * 1e3;
                }
                (Dirty::Nothing, Some(_)) if !resized => {}
                _ => whole = Some((Instant::now(), doc.clone())),
            }
        }
        if let Some((started, doc)) = whole {
            if let Ok(image) =
                render::render_with(&doc, self.shown_swap.as_deref(), &render_options(None))
            {
                let size = [image.width as usize, image.height as usize];
                let image = ColorImage::from_rgba_unmultiplied(size, &image.rgba);
                match &mut self.canvas {
                    Some(texture) => texture.set(image, TEXTURE),
                    None => self.canvas = Some(ctx.load_texture("canvas", image, TEXTURE)),
                }
            }
            self.update_ms = started.elapsed().as_secs_f64() * 1e3;
        }
    }

    /// Changes the document from the window, under the lock: ends any
    /// transaction an agent left open first (and has the agent told), then
    /// marks what `edit` reports changed.
    fn edit(&self, edit: impl FnOnce(&mut Session) -> Dirty) {
        let mut state = link::lock(&self.shared);
        if let Some(name) = state.session.take_over() {
            state.taken_over = Some(name);
        }
        let dirty = edit(&mut state.session);
        state.dirty.add(dirty);
        state.revision += 1;
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = &self.info.name;
        let star = if self.info.unsaved { "*" } else { "" };
        let title = format!("{name}{star} - Ochre");
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let [w, h] = self.size;
            ui.label(format!("{w} × {h}"));
            ui.separator();
            ui.label(format!("zoom {}×", self.zoom));
            if let Some(hover) = &self.hover {
                ui.separator();
                let mut text = format!("x {}, y {}", hover.x, hover.y);
                if let Some(index) = hover.index {
                    let hex = self
                        .info
                        .palette
                        .get(index as usize)
                        .map_or("", |(_, hex)| hex.as_str());
                    text.push_str(&format!("   colour {index} {hex} on the current layer"));
                }
                ui.label(text);
            }
            if let Some((slot, tile)) = self.slot_words() {
                ui.separator();
                ui.label(format!("slot at {slot}: {tile}"));
            }
            if let Some(selection) = self.selection_status() {
                ui.separator();
                ui.label(selection);
            }
            if let Some(shape) = self.previewed.as_ref().and_then(describe) {
                ui.separator();
                ui.label(shape);
            }
            // Whether an agent is connected, always in view.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.listen_error.is_some() {
                    ui.colored_label(FAILED, "Agents cannot connect")
                        .on_hover_text("See the Agent tab");
                } else if self.info.agents > 0 {
                    ui.colored_label(CONNECTED, "Agent connected")
                        .on_hover_text("An agent is drawing over MCP; its last action is in the Agent tab");
                } else {
                    ui.weak("No agent connected").on_hover_text(
                        "An agent using Ochre's MCP server connects by itself while this window is open",
                    );
                }
            });
        });
    }

    /// Timings for measuring speed, on their own line (F3).
    fn stats_bar(&self, ui: &mut egui::Ui) {
        ui.weak(format!(
            "canvas update {:.2} ms, frame {:.2} ms, drawing {:.2} ms (worst {:.2})",
            self.update_ms, self.frame_ms, self.draw_ms, self.draw_worst_ms
        ));
    }

    /// Paints a palette colour into `rect`, over a checkerboard where it is
    /// see-through.
    fn swatch(&self, ui: &egui::Ui, rect: Rect, index: u8) {
        let painter = ui.painter();
        let color = self.info.palette.get(index as usize).map(|(c, _)| *c);
        if color.is_none_or(|c| c.a() < 255) {
            let cells = (rect.width() / 6.0).max(1.0);
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(cells / 2.0, cells / 2.0));
            painter.image(self.checker.id(), rect, uv, Color32::WHITE);
        }
        if let Some(c) = color {
            painter.rect_filled(rect, 0, c);
        }
        // Dark inside and light outside, so a swatch shows on either theme.
        painter.rect_stroke(rect, 0, (1.0, Color32::from_gray(30)), StrokeKind::Inside);
        painter.rect_stroke(rect, 0, (1.0, Color32::from_gray(150)), StrokeKind::Outside);
    }

    fn color_name(&self, index: u8) -> String {
        match self.info.palette.get(index as usize) {
            Some((_, hex)) => format!("{index} {hex}"),
            None => format!("{index}, not in the palette"),
        }
    }

    fn tool_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        let tiled = self.tiled();
        let tools: Vec<Tool> = Tool::ALL
            .into_iter()
            .filter(|t| tiled || !t.needs_tiles())
            .collect();
        // Two columns, a little space before each group.
        let mut groups: Vec<Vec<Tool>> = Vec::new();
        for tool in tools {
            match groups.last_mut() {
                Some(g) if !tool.starts_group() => g.push(tool),
                _ => groups.push(vec![tool]),
            }
        }
        for group in groups {
            for pair in group.chunks(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for &tool in pair {
                        let tip = tool.tooltip();
                        if icons::sized_button(
                            ui,
                            icons::tool_icon(tool),
                            tool.name(),
                            &tip,
                            true,
                            self.tool == tool,
                            TOOL_BUTTON,
                        )
                        .clicked()
                        {
                            self.select(tool);
                        }
                    }
                });
            }
            ui.add_space(6.0);
        }
        ui.add_space(6.0);

        // Primary in front, secondary behind and below it.
        let (rect, response) = ui.allocate_exact_size(vec2(56.0, 50.0), Sense::click());
        let back = Rect::from_min_size(rect.min + vec2(20.0, 16.0), vec2(32.0, 32.0));
        let front = Rect::from_min_size(rect.min + vec2(4.0, 0.0), vec2(32.0, 32.0));
        self.swatch(ui, back, self.secondary);
        self.swatch(ui, front, self.primary);
        let (primary, secondary) = (
            self.color_name(self.primary),
            self.color_name(self.secondary),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("Colours: primary {primary}, secondary {secondary}"),
            )
        });
        let swap = keymap::shortcut(Action::SwapColors).unwrap_or_default();
        if response
            .on_hover_text(format!(
                "Primary colour {primary} (left button)\nSecondary colour {secondary} (right button)\nClick or press {swap} to swap them."
            ))
            .clicked()
        {
            self.act(Action::SwapColors, None, &ui.ctx().clone());
        }
    }

    fn options_bar(&mut self, ui: &mut egui::Ui) {
        let tiled = self.tiled();
        ui.horizontal(|ui| {
            if self.free.is_some() {
                self.free_options(ui);
                return;
            }
            self.settings
                .options_bar(ui, self.tool, tiled, self.prefs.brush_limit);
            if tiled {
                self.tile_options(ui);
            }
            ui.separator();
            self.symmetry_menu(ui);
        });
    }

    fn select(&mut self, tool: Tool) {
        if tool.is_shape() {
            self.settings.last_shape = tool;
        }
        self.tool = tool;
    }

    /// Whether an agent is connected, and what it did last.
    pub(super) fn agent_panel(&mut self, ui: &mut egui::Ui) {
        {
            if let Some(e) = &self.listen_error {
                ui.colored_label(FAILED, format!("Agents cannot connect: {e}"));
            } else if self.info.agents > 0 {
                ui.colored_label(CONNECTED, "Connected");
            } else {
                ui.weak("Waiting. An agent using Ochre's MCP server connects by itself.");
            }
            if let Some((summary, ok)) = &self.info.last {
                let text = egui::RichText::new(summary).small();
                if *ok {
                    ui.label(text);
                } else {
                    ui.label(text.color(FAILED));
                }
            }
        }
    }

    /// Does what a shortcut asks. `view` is the canvas panel and the display
    /// scale, for zooming about its middle.
    fn act(&mut self, action: Action, view: Option<(Rect, f32)>, ctx: &egui::Context) {
        let zoom = |app: &mut Self, step: i32| {
            if let Some((rect, ppp)) = view {
                app.zoom_about(step, rect.center(), rect.min, ppp);
            }
        };
        match action {
            Action::Pen => self.select(Tool::Pen),
            Action::PenMode => {
                if self.tool == Tool::Pen {
                    self.settings.pen_mode = self.settings.pen_mode.next();
                }
                self.select(Tool::Pen);
            }
            Action::Eraser => self.select(Tool::Eraser),
            Action::Shapes => self.select(self.settings.last_shape),
            Action::NextShape => {
                let shapes = Tool::SHAPES;
                let next = match shapes.iter().position(|&t| t == self.tool) {
                    Some(i) => shapes[(i + 1) % shapes.len()],
                    None => self.settings.last_shape,
                };
                self.select(next);
            }
            Action::Fill => self.select(Tool::Fill),
            Action::Picker => self.select(Tool::Picker),
            Action::Cancel => {
                self.tiles.adding = false;
                self.anim.adding = false;
                self.cancel_live();
            }
            Action::SwapColors => std::mem::swap(&mut self.primary, &mut self.secondary),
            Action::BrushSmaller => {
                if let Some(b) = self.settings.brush_mut(self.tool) {
                    b.size = b.size.saturating_sub(1).max(1);
                }
            }
            Action::BrushBigger => {
                if let Some(b) = self.settings.brush_mut(self.tool) {
                    b.size = (b.size + 1)
                        .min(self.prefs.brush_limit.min(MAX_BRUSH))
                        .max(b.size);
                }
            }
            Action::Undo | Action::Redo => {
                self.end_live();
                let (name, next) = if action == Action::Undo {
                    ("undo", &self.info.undo)
                } else {
                    ("redo", &self.info.redo)
                };
                // Nothing to undo is not worth a message. (An agent may
                // have added a step since the last frame; then it waits
                // for the next press.)
                if next.is_some() {
                    let _ = self.command(name, serde_json::json!({}));
                }
            }
            Action::ZoomIn => zoom(self, 1),
            Action::ZoomOut => zoom(self, -1),
            Action::Fit => self.fit = true,
            Action::ActualSize => {
                if let Some((rect, ppp)) = view {
                    self.zoom_to(1, rect.center(), rect.min, ppp);
                }
            }
            Action::ToggleStats => self.show_stats = !self.show_stats,
            Action::ThemeDark | Action::ThemeLight | Action::ThemeSystem => {
                self.prefs.theme = match action {
                    Action::ThemeDark => Theme::Dark,
                    Action::ThemeLight => Theme::Light,
                    _ => Theme::System,
                };
                ctx.set_theme(self.prefs.theme.preference());
                self.save_prefs();
            }
            Action::Settings => self.settings_open = true,
            _ => {
                if !self.selection_action(action, view, ctx)
                    && !self.palette_action(action)
                    && !self.reference_action(action)
                    && !self.tile_action(action)
                    && !self.symmetry_action(action)
                    && !self.animation_action(action)
                {
                    self.file_action(action, ctx);
                }
            }
        }
    }

    /// Where the canvas's top-left corner is on screen. Whole screen pixels
    /// per canvas pixel, with the corner on a whole screen pixel, keep the
    /// art crisp at any display scale.
    fn origin(&self, panel: Pos2, ppp: f32) -> Pos2 {
        (((panel + self.offset).to_vec2() * ppp).round() / ppp).to_pos2()
    }

    /// The canvas pixel under a screen position (possibly off the canvas).
    fn pixel_at(&self, pos: Pos2, panel: Pos2, ppp: f32) -> Point {
        let scale = self.zoom as f32 / ppp;
        let at = (pos - self.origin(panel, ppp)) / scale;
        (at.x.floor() as i32, at.y.floor() as i32)
    }

    fn press(
        &mut self,
        pos: Pos2,
        button: PointerButton,
        mods: Modifiers,
        held: Held,
        panel: Pos2,
        ppp: f32,
    ) {
        let drawing = matches!(button, PointerButton::Primary | PointerButton::Secondary);
        // Drawing pauses playing, on the frame showing; in frame view that
        // frame is then the one under the pointer.
        if drawing && !held.pan && !held.zoom {
            self.pause();
        }
        let at = self.pixel_at(pos, panel, ppp);
        if drawing {
            self.settings.next_seed();
        }
        // In frame view a press in another frame's slot is ignored below,
        // not taken as a change of frame.
        if drawing && !self.anim.adding && !self.keep_in_frame() {
            self.note_frame_at(at);
        }
        let picking =
            self.tool == Tool::Picker || (self.tool.alt_picks() && (held.alt || mods.alt));
        self.gesture = match button {
            PointerButton::Middle => Some(Gesture::Pan { button }),
            _ if drawing && held.pan => Some(Gesture::Pan { button }),
            PointerButton::Primary if held.zoom => Some(Gesture::Zoom {
                at: pos,
                travel: 0.0,
                stepped: false,
                out: held.alt || mods.alt,
            }),
            _ if !drawing => None,
            PointerButton::Primary if self.anim.adding => self.begin_frames_gesture(at),
            PointerButton::Primary if self.free.is_some() => self.free_press(pos),
            _ if self.free.is_some() => None,
            // Frame view draws only in the frame.
            _ if self.outside_frame(at) => None,
            PointerButton::Primary if self.moving_reference => self.begin_reference_drag(pos),
            PointerButton::Primary if self.moving_axes => self.begin_axes_drag(pos),
            PointerButton::Primary if self.tiles.adding => {
                self.tiles.adding = false;
                self.add_tile_at(at);
                None
            }
            _ if picking => {
                self.pick_at(at, button);
                Some(Gesture::Pick { button })
            }
            _ => match self.tool {
                Tool::Pen | Tool::Eraser => self.begin_stroke(at, button, mods.shift),
                Tool::Fill => {
                    self.fill_at(at, button);
                    None
                }
                Tool::Select => {
                    self.end_live();
                    let mode = selection::mode(mods, held.alt);
                    if button == PointerButton::Primary && self.double_click_tile(at, mode) {
                        return;
                    }
                    Some(Gesture::Select {
                        button,
                        from: at,
                        to: at,
                        mode: selection::mode(mods, held.alt),
                    })
                }
                Tool::Wand => {
                    self.wand_at(at, selection::mode(mods, held.alt));
                    None
                }
                Tool::Move => self.begin_move(at, button),
                Tool::Stamp | Tool::TileOffset => self.begin_tile_gesture(at, button),
                Tool::Terrain => self.begin_terrain_gesture(at, button),
                tool => {
                    self.end_live();
                    self.previewed = None;
                    self.gesture = Some(Gesture::Shape {
                        button,
                        tool,
                        from: at,
                        to: at,
                    });
                    self.update_shape();
                    self.gesture
                }
            },
        };
    }

    fn begin_stroke(&mut self, at: Point, button: PointerButton, line: bool) -> Option<Gesture> {
        let (color, other) = self.colors(button);
        let mut ink = self.settings.ink(self.tool, color, other);
        ink.in_tile |= self.keep_in_frame();
        if self.tool == Tool::Pen && self.settings.pen_mode == PenMode::Shade {
            ink.shade = Some(button != PointerButton::Secondary);
        }
        let from = match self.last_point {
            Some(last) if line => last,
            _ => at,
        };
        let label = match self.tool {
            Tool::Eraser => "Erase",
            _ if ink.shade.is_some() => "Shade",
            _ if ink.only.is_some() => "Replace colour",
            _ => "Stroke",
        };
        let pixel_perfect = self.brush().pixel_perfect;
        let mut began = false;
        self.edit(|s| match s.stroke_begin(label, from, ink, pixel_perfect) {
            Ok(first) => {
                began = true;
                let mut dirty = Dirty::regions(first);
                if from != at {
                    dirty.add(Dirty::regions(s.stroke_to(at)));
                }
                dirty
            }
            // A colour the palette no longer has: nothing to draw.
            Err(_) => Dirty::Nothing,
        });
        began.then_some(Gesture::Draw { button })
    }

    /// Shows the shape being dragged, if it changed since last shown.
    fn update_shape(&mut self) {
        let Some(Gesture::Shape {
            button,
            tool,
            from,
            to,
        }) = self.gesture
        else {
            return;
        };
        let (color, other) = self.colors(button);
        let mut ink = self.settings.ink(tool, color, other);
        ink.in_tile |= self.keep_in_frame();
        let (square, centred) = (self.modifiers.shift, self.modifiers.alt);
        let Some(command) = self.settings.shape(tool, from, to, square, centred, ink) else {
            return;
        };
        if self.previewed.as_ref() == Some(&command) {
            return;
        }
        self.edit(|s| match s.preview(&command) {
            Ok(changed) => Dirty::regions(changed),
            Err(_) => Dirty::Nothing,
        });
        self.previewed = Some(command);
    }

    fn fill_at(&mut self, (x, y): Point, button: PointerButton) {
        let (color, other) = self.colors(button);
        let contiguous = self.settings.contiguous;
        let texture = self
            .settings
            .texture
            .texture(other, self.settings.seed, false);
        let in_tile = self.settings.keep_in_tile || self.keep_in_frame();
        self.end_live();
        self.edit(|s| {
            match s.execute(Command::Fill {
                x,
                y,
                color,
                contiguous,
                in_tile,
                texture,
            }) {
                Ok(out) => out
                    .change
                    .and_then(|c| c.bounds)
                    .map_or(Dirty::Nothing, Dirty::region),
                // Off the canvas, or a colour the palette no longer has.
                Err(_) => Dirty::Nothing,
            }
        });
    }

    /// Picks the colour at a pixel into the button's colour.
    fn pick_at(&mut self, (x, y): Point, button: PointerButton) {
        let mut args = Map::new();
        args.insert("x".into(), x.into());
        args.insert("y".into(), y.into());
        args.insert("all_layers".into(), self.settings.all_layers.into());
        args.insert("reference".into(), self.settings.pick_reference.into());
        let picked = link::lock(&self.shared).session.run("pick", &args);
        let index = picked
            .ok()
            .and_then(|out| out.data)
            .and_then(|d| d["index"].as_u64());
        if let Some(index) = index {
            match button {
                PointerButton::Secondary => self.secondary = index as u8,
                _ => self.primary = index as u8,
            }
        }
    }

    /// Ends the stroke or shape being drawn, as one undo step.
    fn end_live(&mut self) {
        if self.gesture.is_some_and(Gesture::is_live) {
            self.gesture = None;
        }
        self.previewed = None;
        let mut state = link::lock(&self.shared);
        if let Some(at) = state.session.stroke_at() {
            self.last_point = Some(at);
        }
        if state.session.commit_live().is_some() {
            state.revision += 1;
        }
    }

    /// Abandons the stroke or shape being drawn, putting the canvas back.
    fn cancel_live(&mut self) {
        if self.gesture.is_some_and(Gesture::is_live) {
            self.gesture = None;
        }
        self.previewed = None;
        let mut state = link::lock(&self.shared);
        let changed = state.session.cancel_live();
        state.dirty.add(Dirty::regions(changed));
        state.revision += 1;
    }

    fn pointer_moved(&mut self, pos: Pos2, panel: Pos2, ppp: f32) {
        let delta = self.pointer.map_or(Vec2::ZERO, |last| pos - last);
        self.pointer = Some(pos);
        let at = self.pixel_at(pos, panel, ppp);
        match &mut self.gesture {
            Some(Gesture::Pan { .. }) => self.offset += delta,
            Some(Gesture::Zoom {
                at,
                travel,
                stepped,
                ..
            }) => {
                *travel += delta.x;
                let at = *at;
                let mut steps = 0;
                while travel.abs() >= ZOOM_DRAG {
                    let step = travel.signum();
                    *travel -= step * ZOOM_DRAG;
                    steps += step as i32;
                    *stepped = true;
                }
                if steps != 0 {
                    self.zoom_about(steps, at, panel, ppp);
                }
            }
            Some(Gesture::Draw { .. }) => {
                let mut state = link::lock(&self.shared);
                let changed = state.session.stroke_to(at);
                if !changed.is_empty() {
                    state.dirty.add(Dirty::regions(changed));
                    state.revision += 1;
                }
            }
            Some(Gesture::Shape { to, .. }) => {
                *to = at;
                self.update_shape();
            }
            Some(Gesture::Pick { button }) => {
                let button = *button;
                self.pick_at(at, button);
            }
            Some(Gesture::Select { to, .. }) => *to = at,
            Some(Gesture::Move { from, start, .. }) => {
                let offset = (start.0 + at.0 - from.0, start.1 + at.1 - from.1);
                self.float_to(offset);
            }
            Some(Gesture::Reference { from, start }) => {
                let (from, start) = (*from, *start);
                self.drag_reference(pos, from, start, ppp);
            }
            Some(Gesture::Free { drag, from, start }) => {
                let (drag, from, start) = (*drag, *from, *start);
                self.free_drag(drag, from, start, pos);
            }
            Some(Gesture::Stamp { .. }) => self.stamp_over(at),
            Some(Gesture::Terrain { .. }) => self.terrain_over(at),
            Some(Gesture::Axes) => self.axes_drag_to(pos),
            Some(Gesture::Frames { .. }) => self.frames_over(at),
            Some(Gesture::TileOffset { from, moved }) => {
                let (from, moved) = (*from, *moved);
                self.offset_drag(from, moved, at);
            }
            None => {}
        }
    }

    fn release(&mut self, button: PointerButton, panel: Pos2, ppp: f32) {
        let Some(gesture) = self.gesture else {
            return;
        };
        if gesture.button() != button {
            return;
        }
        match gesture {
            Gesture::Draw { .. } | Gesture::Shape { .. } => self.end_live(),
            // Moved pixels float until put down, so they can be nudged.
            Gesture::Pick { .. }
            | Gesture::Pan { .. }
            | Gesture::Move { .. }
            | Gesture::Free { .. } => self.gesture = None,
            Gesture::Select { from, to, mode, .. } => {
                self.gesture = None;
                self.finish_select(from, to, mode);
            }
            Gesture::Reference { .. } => {
                self.gesture = None;
                self.commit_reference();
            }
            Gesture::Stamp { .. } => {
                self.gesture = None;
                self.finish_stamp();
            }
            Gesture::Terrain { .. } => {
                self.gesture = None;
                self.finish_terrain();
            }
            Gesture::Axes => {
                self.gesture = None;
                self.finish_axes_drag();
            }
            Gesture::Frames { from, to } => {
                self.gesture = None;
                self.finish_frames(from, to);
            }
            Gesture::TileOffset { moved, .. } => {
                self.gesture = None;
                self.finish_tile_offset(moved);
            }
            Gesture::Zoom {
                at, stepped, out, ..
            } => {
                self.gesture = None;
                if !stepped {
                    self.zoom_about(if out { -1 } else { 1 }, at, panel, ppp);
                }
            }
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let [w, h] = self.size.map(|s| s as f32);

        self.anim.ppp = ppp;
        if self.fit && self.anim.frame_view {
            // In frame view, fitting fits the frame.
            self.fit = false;
            self.anim.refocus = true;
        }
        if self.fit {
            self.fit = false;
            let room = (rect.size() * ppp - Vec2::splat(2.0 * FIT_MARGIN)).max(Vec2::splat(1.0));
            let best = (room.x / w).min(room.y / h).floor().max(1.0) as u32;
            let zoom = ZOOMS
                .iter()
                .rev()
                .copied()
                .find(|&z| z <= best)
                .unwrap_or(1);
            self.zoom = zoom;
            self.offset = (rect.size() - vec2(w, h) * zoom as f32 / ppp) / 2.0;
        }
        if self.anim.refocus {
            self.anim.refocus = false;
            self.focus_frame(rect, ppp);
        }

        // Shortcuts, then the mouse, in the order things happened.
        let started = Instant::now();
        let was_drawing = self.gesture.is_some_and(Gesture::is_live);
        let (actions, events, held, down, modifiers) = ui.input(|i| {
            let held = Held {
                pan: i.key_down(egui::Key::Space) || i.key_down(egui::Key::H),
                zoom: i.key_down(egui::Key::Z) && !i.modifiers.command,
                alt: i.modifiers.alt,
            };
            let down = [
                PointerButton::Primary,
                PointerButton::Secondary,
                PointerButton::Middle,
            ]
            .map(|b| i.pointer.button_down(b));
            (
                keymap::pressed(i),
                i.events.clone(),
                held,
                down,
                i.modifiers,
            )
        });
        self.modifiers = modifiers;
        if !ctx.egui_wants_keyboard_input() && !self.dialog_open() {
            let view = Some((rect, ppp));
            for target in actions {
                match target {
                    keymap::Target::Action(action) => {
                        if !self.stamp_key(action) {
                            self.act(action, view, &ctx);
                        }
                    }
                    keymap::Target::Command { name, args } => {
                        let _ = self.command(&name, Value::Object(args));
                    }
                }
            }
            // Ctrl+C, X and V arrive as clipboard events, not keys.
            for event in &events {
                match event {
                    Event::Copy => self.act(Action::Copy, view, &ctx),
                    Event::Cut => self.act(Action::Cut, view, &ctx),
                    Event::Paste(_) => self.paste(view, None),
                    Event::PasteImage(image) => {
                        self.paste(view, Some(selection::from_color_image(image)))
                    }
                    _ => {}
                }
            }
        }
        let over = response.contains_pointer() && !self.dialog_open();
        for event in &events {
            match *event {
                Event::PointerMoved(pos) => self.pointer_moved(pos, rect.min, ppp),
                // The other button while drawing cancels the stroke or shape
                // (Settings).
                Event::PointerButton {
                    button,
                    pressed: true,
                    ..
                } if self.prefs.other_button_cancels
                    && matches!(button, PointerButton::Primary | PointerButton::Secondary)
                    && self.gesture.is_some_and(|g| {
                        matches!(g, Gesture::Draw { .. } | Gesture::Shape { .. })
                            && g.button() != button
                    }) =>
                {
                    self.cancel_live();
                    self.tell(("Cancelled".into(), true));
                }
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                } if over && self.gesture.is_none() => {
                    self.pointer = Some(pos);
                    self.press(pos, button, modifiers, held, rect.min, ppp);
                }
                Event::PointerButton {
                    button,
                    pressed: false,
                    ..
                } => self.release(button, rect.min, ppp),
                Event::MouseWheel { delta, .. } if over && delta.y != 0.0 => {
                    let at = self.pointer.unwrap_or(rect.center());
                    self.zoom_about(delta.y.signum() as i32, at, rect.min, ppp);
                }
                _ => {}
            }
        }
        // A release the window never saw (it happened elsewhere) still ends
        // the gesture.
        if let Some(g) = self.gesture {
            let index = match g.button() {
                PointerButton::Secondary => 1,
                PointerButton::Middle => 2,
                _ => 0,
            };
            if !down[index] {
                self.release(g.button(), rect.min, ppp);
            }
        }
        // Shift and Alt change a shape even when the mouse stands still.
        self.update_shape();
        // Whatever was just drawn shows in this same frame.
        self.sync(&ctx);
        self.update_onion(&ctx);
        self.update_terrain_preview(&ctx);
        let drawing = self.gesture.is_some_and(Gesture::is_live);
        if drawing || was_drawing {
            if !was_drawing {
                self.draw_worst_ms = 0.0;
            }
            self.draw_ms = started.elapsed().as_secs_f64() * 1e3;
            self.draw_worst_ms = self.draw_worst_ms.max(self.draw_ms);
        }
        if self.fit {
            ctx.request_repaint();
        }

        let scale = self.zoom as f32 / ppp;
        let canvas = Rect::from_min_size(self.origin(rect.min, ppp), vec2(w, h) * scale);
        self.canvas_rect = canvas;
        self.view_rect = rect;

        let full = ui.painter_at(rect);
        full.rect_filled(rect, 0, BACKGROUND);
        // In frame view only the current frame is painted.
        let frame = self.frame_rect(canvas, scale);
        let painter = match frame {
            Some(f) => full.with_clip_rect(f.intersect(rect)),
            None => full.clone(),
        };
        let cell = CHECKER_MIN_CELL.div_ceil(self.zoom) as f32;
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(w / cell / 2.0, h / cell / 2.0));
        painter.image(self.checker.id(), canvas, uv, Color32::WHITE);
        self.paint_reference(&painter, canvas, scale, false);
        self.paint_onion(&painter, canvas, scale, false);
        if let Some(texture) = &self.canvas {
            match (frame, self.playing_uv()) {
                (Some(f), Some(uv)) => {
                    painter.image(texture.id(), f, uv, Color32::WHITE);
                }
                _ => {
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    painter.image(texture.id(), canvas, uv, Color32::WHITE);
                }
            }
        }
        self.paint_onion(&painter, canvas, scale, true);
        self.paint_reference(&painter, canvas, scale, true);
        if self.zoom >= GRID_FROM && self.prefs.grid {
            let line = 1.0 / ppp;
            let visible = canvas.intersect(rect);
            let first = |from: f32, start: f32| ((from - start) / scale).floor().max(1.0) as u32;
            let (x0, x1) = (first(visible.min.x, canvas.min.x), self.size[0]);
            let (y0, y1) = (first(visible.min.y, canvas.min.y), self.size[1]);
            for x in x0..x1 {
                let sx = canvas.min.x + x as f32 * scale;
                if sx > visible.max.x {
                    break;
                }
                let r = Rect::from_min_max(pos2(sx, visible.min.y), pos2(sx + line, visible.max.y));
                painter.rect_filled(r, 0, GRID);
            }
            for y in y0..y1 {
                let sy = canvas.min.y + y as f32 * scale;
                if sy > visible.max.y {
                    break;
                }
                let r = Rect::from_min_max(pos2(visible.min.x, sy), pos2(visible.max.x, sy + line));
                painter.rect_filled(r, 0, GRID);
            }
        }
        let hover_pixel = response
            .hover_pos()
            .filter(|p| over && canvas.contains(*p))
            .map(|p| self.pixel_at(p, rect.min, ppp));
        self.paint_tiles(&painter, canvas, rect, scale, ppp, hover_pixel);
        self.paint_terrain_marks(&painter, canvas, scale, ppp, hover_pixel);
        self.paint_symmetry(&painter, canvas, rect, scale, ppp);
        self.paint_animation(&full, canvas, rect, scale, ppp);
        self.paint_free(&full, response.hover_pos().filter(|_| over), ppp);
        if frame.is_none() {
            painter.rect_stroke(
                canvas,
                0,
                (1.0 / ppp, Color32::from_gray(20)),
                StrokeKind::Outside,
            );
        }
        let time = ctx.input(|i| i.time);
        if self.paint_ants(&painter, canvas, rect, scale, ppp, time) && self.animate {
            let wait = selection::ANTS_STEP - time.rem_euclid(selection::ANTS_STEP);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }

        let pointer = response.hover_pos().filter(|_| over);
        self.hover = pointer.filter(|p| canvas.contains(*p)).map(|p| {
            let (x, y) = self.pixel_at(p, rect.min, ppp);
            let index = link::lock(&self.shared).session.document().get(x, y);
            Hover { x, y, index }
        });

        let drawing = self.gesture.is_some_and(Gesture::is_live);
        let picking = matches!(self.gesture, Some(Gesture::Pick { .. }))
            || (self.gesture.is_none() && self.tool.alt_picks() && held.alt);
        let cursor = match self.gesture {
            Some(Gesture::Pan { .. } | Gesture::Reference { .. }) => Some(CursorIcon::Grabbing),
            Some(Gesture::Zoom { out: true, .. }) => Some(CursorIcon::ZoomOut),
            Some(Gesture::Zoom { .. }) => Some(CursorIcon::ZoomIn),
            _ if !over || drawing => None,
            _ if held.pan => Some(CursorIcon::Grab),
            _ if held.zoom && held.alt => Some(CursorIcon::ZoomOut),
            _ if held.zoom => Some(CursorIcon::ZoomIn),
            _ => None,
        };
        match cursor {
            Some(c) => ctx.set_cursor_icon(c),
            None if over
                && (matches!(self.tool, Tool::Move | Tool::TileOffset)
                    || self.moving_reference
                    || self.moving_axes) =>
            {
                ctx.set_cursor_icon(CursorIcon::Move)
            }
            None if over
                && (matches!(self.tool, Tool::Select | Tool::Wand | Tool::Stamp)
                    || self.tiles.adding
                    || self.anim.adding) =>
            {
                ctx.set_cursor_icon(CursorIcon::Crosshair)
            }
            None if over => {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
                if let Some(p) = pointer {
                    let at = self.pixel_at(p, rect.min, ppp);
                    let brush = if picking {
                        Brush::default()
                    } else {
                        self.brush()
                    };
                    self.brush_outline(&painter, canvas.min, scale, at, brush, ppp);
                }
            }
            None => {}
        }
    }

    /// Outlines the pixels the brush would cover at `at`.
    fn brush_outline(
        &self,
        painter: &egui::Painter,
        origin: Pos2,
        scale: f32,
        at: Point,
        brush: Brush,
        ppp: f32,
    ) {
        let tip = shapes::tip(brush.size, brush.shape);
        let n = brush.size.clamp(1, MAX_BRUSH) as i32;
        let start = -(n - 1) / 2;
        let mut inside = vec![false; (n * n) as usize];
        for &(dx, dy) in &tip {
            inside[((dy - start) * n + (dx - start)) as usize] = true;
        }
        let has = |dx: i32, dy: i32| {
            let (i, j) = (dx - start, dy - start);
            i >= 0 && j >= 0 && i < n && j < n && inside[(j * n + i) as usize]
        };
        let corner =
            |dx: i32, dy: i32| origin + vec2((at.0 + dx) as f32, (at.1 + dy) as f32) * scale;
        let mut edges = Vec::new();
        for &(dx, dy) in &tip {
            if !has(dx, dy - 1) {
                edges.push([corner(dx, dy), corner(dx + 1, dy)]);
            }
            if !has(dx, dy + 1) {
                edges.push([corner(dx, dy + 1), corner(dx + 1, dy + 1)]);
            }
            if !has(dx - 1, dy) {
                edges.push([corner(dx, dy), corner(dx, dy + 1)]);
            }
            if !has(dx + 1, dy) {
                edges.push([corner(dx + 1, dy), corner(dx + 1, dy + 1)]);
            }
        }
        // Dark under light, so it shows on any colour.
        for (width, color) in [
            (3.0 / ppp, Color32::from_black_alpha(160)),
            (1.0 / ppp, Color32::WHITE),
        ] {
            for edge in &edges {
                painter.line_segment(*edge, (width, color));
            }
        }
    }

    fn zoom_about(&mut self, step: i32, at: Pos2, panel: Pos2, ppp: f32) {
        let now = ZOOMS.iter().position(|&z| z >= self.zoom).unwrap_or(0) as i32;
        let next = ZOOMS[(now + step).clamp(0, ZOOMS.len() as i32 - 1) as usize];
        self.zoom_to(next, at, panel, ppp);
    }

    /// Zooms to `next`, keeping the canvas point under `at` where it is.
    fn zoom_to(&mut self, next: u32, at: Pos2, panel: Pos2, ppp: f32) {
        if next == self.zoom {
            return;
        }
        let old = self.zoom as f32 / ppp;
        let new = next as f32 / ppp;
        let corner = panel + self.offset;
        let point = (at - corner) / old;
        self.offset = at - point * new - panel;
        self.zoom = next;
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(seconds) = frame.info().cpu_usage {
            self.frame_ms = seconds * 1e3;
        }
        self.sync(&ctx);
        self.settle_free();
        self.settle_animation();
        let now = ctx.input(|i| i.time);
        if let Some(wait) = self.advance_playback(now)
            && self.animate
        {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        self.check_palette_windows();
        self.update_thumbnails(&ctx);
        self.update_reference_texture(&ctx);
        self.update_tile_textures(&ctx);

        if ctx.input(|i| i.viewport().close_requested()) && !self.may_close {
            // A stroke in progress ends here, so it is saved or counted.
            self.end_live();
            // Ask the sessions: an agent may have saved meanwhile. An
            // unsaved tab comes to the front to be asked about.
            let unsaved = self.front_unsaved_tab();
            if unsaved {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.save_error = None;
                self.pending = Some(Pending::CloseWindow);
                // Show the question now, not at the next mouse move.
                ctx.request_repaint();
            }
        }
        // Files another Ochre handed over (a double-click in Explorer while
        // this window is open) open in tabs, and the window comes forward.
        let handed = std::mem::take(&mut link::lock(&self.shared).to_open);
        if !handed.is_empty() {
            for path in handed {
                self.guard(Pending::Open(path), &ctx);
            }
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        // A file dropped on the window opens.
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .find(|p| !p.as_os_str().is_empty())
        });
        if let Some(path) = dropped
            && !self.dialog_open()
        {
            self.guard(Pending::Open(path), &ctx);
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));

        egui::Panel::bottom("status")
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| self.status_bar(ui));
        if self.show_stats {
            egui::Panel::bottom("stats")
                .frame(
                    egui::Frame::side_top_panel(ui.style())
                        .inner_margin(egui::Margin::symmetric(8, 2)),
                )
                .show(ui, |ui| self.stats_bar(ui));
        }
        egui::Panel::top("options")
            .frame(
                egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| self.options_bar(ui));
        egui::Panel::left("tools")
            .resizable(false)
            .exact_size(TOOL_BAR_WIDTH)
            .show(ui, |ui| self.tool_bar(ui));
        let side = egui::Panel::right("side")
            .default_size(self.prefs.side_width)
            .min_size(200.0)
            .show(ui, |ui| self.side_panel(ui))
            .response
            .rect;
        self.timeline(ui);
        self.tab_bar(ui);
        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas(ui));

        self.notices(&ctx);
        self.dialogs(&ctx);
        self.palette_windows(&ctx);
        self.tile_editor(&ctx);
        self.settings_window(&ctx);
        self.recovery_dialog(&ctx);
        self.file_dialogs(frame, &ctx);
        self.update_title(&ctx);
        self.autosave(&ctx);
        self.remember_layout(&ctx, side);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_prefs();
        // Closing normally: any unsaved work was saved or let go on
        // purpose, so the recovery copy goes.
        if let Some(recovery) = &self.recovery {
            recovery.clear();
        }
        for view in self.views.values() {
            view.clear_recovery();
        }
    }
}

#[cfg(test)]
mod tests {
    //! The real window app, run headless by egui_kittest: widgets are found
    //! by their text through AccessKit, and clicked or typed into.

    use super::*;
    use crate::link::Link;
    use crate::tools::PenMode;
    use egui::{Key, ViewportEvent, ViewportId};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    /// A window on a fresh document, listening on its own window file so
    /// the tests never meet a window the person running them has open.
    fn open(name: &str) -> (Harness<'static, App>, PathBuf) {
        let dir = std::env::temp_dir().join("ochre-window-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let listen_at = file.clone();
        // Frames a 60th of a second apart, as on screen, so two clicks can
        // make a double click.
        let harness = Harness::builder()
            .with_size(vec2(1280.0, 900.0))
            .with_step_dt(1.0 / 60.0)
            // Enough frames for the layer thumbnails to catch up (0.15 s).
            .with_max_steps(30)
            .build_eframe(move |cc| {
                let shared = Shared::new(Session::default());
                let ctx = cc.egui_ctx.clone();
                let listener = link::listen(shared.clone(), &listen_at, move || {
                    ctx.request_repaint();
                });
                App::new(&cc.egui_ctx, shared, listener)
            });
        (harness, file)
    }

    /// Scrolls a widget into view in its dock group, then clicks it.
    fn tap(harness: &mut Harness<'static, App>, label: &str) {
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        harness.get_by_label(label).click();
        harness.run();
    }

    fn call(link: &mut Link, name: &str, args: Value) {
        let reply = link.call(name, args.as_object().unwrap()).unwrap();
        assert_eq!(reply["isError"], false, "{name}: {reply}");
    }

    fn request_close(harness: &mut Harness<'static, App>) {
        let viewport = harness
            .input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        viewport.events.push(ViewportEvent::Close);
        harness.step();
        let viewport = harness
            .input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        viewport.events.clear();
        harness.run();
    }

    fn temp_ochre(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join("ochre-window-tests")
            .join(format!("{name}-{}.ochre", std::process::id()))
    }

    #[test]
    fn the_panels_show_the_document_and_wait_for_an_agent() {
        let (mut harness, _) = open("panels");
        harness.run();
        harness.get_by_label("Layer 1");
        harness.get_by_label("32 × 32");
        harness.get_by_label("No agent connected");
        assert_eq!(harness.state().title, "Untitled - Ochre");
        assert_eq!(harness.state().info.palette.len(), 16);
    }

    #[test]
    fn an_agents_commands_show_up_in_the_window() {
        let (mut harness, file) = open("agent");
        harness.state_mut().prefs.dock.info_tab = 1;
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "new_document",
            json!({ "width": 16, "height": 8 }),
        );
        call(&mut link, "set_layer", json!({ "name": "Sky" }));
        call(&mut link, "add_layer", json!({ "name": "Ink" }));
        call(
            &mut link,
            "set_layer",
            json!({ "layer": 0, "visible": false }),
        );
        call(
            &mut link,
            "line",
            json!({ "x0": 0, "y0": 0, "x1": 15, "y1": 0, "color": 1 }),
        );
        harness.run();

        harness.get_by_label("Agent connected");
        harness.get_by_label("Ink");
        harness.get_by_label("Sky");
        let toggled = |h: &Harness<'static, App>, label: &str| {
            h.get_by_label(label).accesskit_node().toggled()
        };
        assert_eq!(
            toggled(&harness, "Sky visible"),
            Some(egui::accesskit::Toggled::False)
        );
        assert_eq!(
            toggled(&harness, "Ink visible"),
            Some(egui::accesskit::Toggled::True)
        );
        harness.get_by_label("16 × 8");
        harness.get_by_label_contains("Line: 16 pixels changed");
        assert_eq!(harness.state().title, "Untitled* - Ochre");
        assert_eq!(harness.state().info.current, 1);

        let path = temp_ochre("agent");
        call(
            &mut link,
            "save",
            json!({ "path": path.display().to_string() }),
        );
        harness.run();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(harness.state().title, format!("{name} - Ochre"));
        std::fs::remove_file(path).unwrap();

        drop(link);
        harness.run();
        harness.get_by_label_contains("Waiting.");
    }

    #[test]
    fn keys_zoom_and_fit_and_the_status_bar_names_the_pixel() {
        let (mut harness, file) = open("keys");
        harness.run();
        let fitted = harness.state().zoom;
        assert!(fitted > 1, "a 32×32 canvas fits at more than 1×");

        harness.key_press_modifiers(Modifiers::COMMAND, Key::Equals);
        harness.run();
        let bigger = harness.state().zoom;
        assert!(bigger > fitted);
        harness.get_by_label(&format!("zoom {bigger}×"));
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Minus);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Minus);
        harness.run();
        assert!(harness.state().zoom < fitted);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Num1);
        harness.run();
        assert_eq!(harness.state().zoom, 1);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
        harness.run();
        assert_eq!(harness.state().zoom, fitted);
        // Plain keys leave the view alone.
        harness.key_press(Key::Equals);
        harness.run();
        assert_eq!(harness.state().zoom, fitted);

        // Hover a pixel, colour it, and read it in the status bar.
        harness.hover_at(at(&harness, 12, 9));
        harness.run();
        let (x, y) = {
            let hover = harness
                .state()
                .hover
                .as_ref()
                .expect("the pointer is on the canvas");
            (hover.x, hover.y)
        };
        assert_eq!((x, y), (12, 9));
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "pixels",
            json!({ "points": [[x, y]], "color": 3 }),
        );
        harness.hover_at(at(&harness, 12, 9) + vec2(1.0, 0.0));
        harness.run();
        harness.get_by_label_contains("x 12, y 9   colour 3 #808080");
    }

    /// The middle of canvas pixel (x, y) on screen.
    fn at(harness: &Harness<'static, App>, x: i32, y: i32) -> Pos2 {
        let app = harness.state();
        let scale = app.canvas_rect.width() / app.size[0] as f32;
        app.canvas_rect.min + vec2(x as f32 + 0.5, y as f32 + 0.5) * scale
    }

    fn button(
        harness: &mut Harness<'static, App>,
        pos: Pos2,
        button: PointerButton,
        pressed: bool,
        modifiers: Modifiers,
    ) {
        harness.event(Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers,
        });
        harness.run();
    }

    /// Drags through canvas pixels with a mouse button, a frame per point.
    fn drag(harness: &mut Harness<'static, App>, with: PointerButton, points: &[(i32, i32)]) {
        let first = at(harness, points[0].0, points[0].1);
        harness.hover_at(first);
        harness.run();
        button(harness, first, with, true, Modifiers::NONE);
        for &(x, y) in &points[1..] {
            harness.hover_at(at(harness, x, y));
            harness.run();
        }
        let last = at(
            harness,
            points[points.len() - 1].0,
            points[points.len() - 1].1,
        );
        button(harness, last, with, false, Modifiers::NONE);
    }

    fn click(harness: &mut Harness<'static, App>, x: i32, y: i32, modifiers: Modifiers) {
        let pos = at(harness, x, y);
        harness.hover_at(pos);
        harness.run();
        button(harness, pos, PointerButton::Primary, true, modifiers);
        button(harness, pos, PointerButton::Primary, false, modifiers);
    }

    fn pixel(harness: &Harness<'static, App>, x: i32, y: i32) -> Option<u8> {
        link::lock(&harness.state().shared)
            .session
            .document()
            .get(x, y)
    }

    fn row(harness: &Harness<'static, App>, y: i32, xs: std::ops::Range<i32>) -> String {
        xs.map(|x| char::from(b'0' + pixel(harness, x, y).unwrap()))
            .collect()
    }

    fn undo_depth(harness: &Harness<'static, App>) -> usize {
        link::lock(&harness.state().shared)
            .session
            .history()
            .undo_depth()
    }

    #[test]
    fn the_pen_draws_with_a_dither_chosen_from_the_texture_menu() {
        let (mut harness, _) = open("texture");
        harness.run();
        harness.get_by_label("Texture: off").click();
        harness.run_steps(4);
        harness.get_by_label("Checker").click();
        harness.run_steps(4);
        harness.key_press(Key::Escape);
        harness.run_steps(4);
        assert_eq!(
            harness.state().settings.texture.dither,
            Some(ochre_core::Pattern::Checker)
        );
        harness.get_by_label("Texture: checker");
        drag(&mut harness, PointerButton::Primary, &[(2, 4), (9, 4)]);
        assert_eq!(row(&harness, 4, 0..12), "001010101000");
        // A second stroke a row down joins the pattern.
        drag(&mut harness, PointerButton::Primary, &[(2, 5), (9, 5)]);
        assert_eq!(row(&harness, 5, 0..12), "000101010100");

        // Density keeps a share, and each stroke picks other pixels.
        harness.state_mut().settings.texture = crate::tools::TextureSettings {
            density: 50,
            ..Default::default()
        };
        harness.run();
        harness.get_by_label("Texture: 50%");
        drag(&mut harness, PointerButton::Primary, &[(0, 10), (31, 10)]);
        drag(&mut harness, PointerButton::Primary, &[(0, 12), (31, 12)]);
        let (a, b) = (row(&harness, 10, 0..32), row(&harness, 12, 0..32));
        let drawn = a.chars().filter(|&c| c == '1').count();
        assert!((6..=26).contains(&drawn), "{a}");
        assert_ne!(a, b, "a new seed for each stroke");
    }

    #[test]
    fn the_pen_draws_as_the_mouse_moves_and_undo_takes_the_stroke_back() {
        let (mut harness, _) = open("pen");
        harness.run();
        let start = at(&harness, 2, 4);
        harness.hover_at(start);
        harness.run();
        button(
            &mut harness,
            start,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        assert_eq!(
            pixel(&harness, 2, 4),
            Some(1),
            "the first dab lands on press"
        );
        harness.hover_at(at(&harness, 9, 4));
        harness.run();
        assert_eq!(
            row(&harness, 4, 0..12),
            "001111111100",
            "drawn before release"
        );
        assert_eq!(harness.state().title, "Untitled* - Ochre");
        let end = at(&harness, 9, 4);
        button(
            &mut harness,
            end,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(undo_depth(&harness), 1);

        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run();
        assert_eq!(row(&harness, 4, 0..12), "000000000000");
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        harness.run();
        assert_eq!(row(&harness, 4, 0..12), "001111111100");
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
        harness.run();
        assert_eq!(row(&harness, 4, 0..12), "001111111100");
    }

    #[test]
    fn colours_come_from_the_palette_and_swap() {
        let (mut harness, _) = open("colours");
        harness.run();
        harness.get_by_label_contains("Palette colour 5 ").click();
        harness.run();
        harness
            .get_by_label_contains("Palette colour 3 ")
            .click_secondary();
        harness.run();
        assert_eq!((harness.state().primary, harness.state().secondary), (5, 3));
        harness.get_by_label_contains("Colours: primary 5 ");

        drag(&mut harness, PointerButton::Primary, &[(1, 1), (3, 1)]);
        drag(&mut harness, PointerButton::Secondary, &[(1, 2), (3, 2)]);
        assert_eq!(row(&harness, 1, 0..5), "05550");
        assert_eq!(row(&harness, 2, 0..5), "03330");

        harness.key_press(Key::X);
        harness.run();
        assert_eq!((harness.state().primary, harness.state().secondary), (3, 5));
        harness.get_by_label_contains("Colours: primary 3 ").click();
        harness.run();
        assert_eq!(
            harness.state().primary,
            5,
            "clicking the colours swaps them"
        );
    }

    #[test]
    fn the_eraser_and_brush_sizes() {
        let (mut harness, _) = open("eraser");
        harness.run();
        drag(&mut harness, PointerButton::Primary, &[(0, 3), (9, 3)]);
        harness.key_press(Key::E);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Eraser);
        drag(&mut harness, PointerButton::Secondary, &[(2, 3), (3, 3)]);
        assert_eq!(row(&harness, 3, 0..10), "1100111111");
        assert_eq!(
            link::lock(&harness.state().shared)
                .session
                .history()
                .can_undo(),
            Some("Erase")
        );

        // Each tool keeps its own size: ] twice makes the eraser 3 across.
        harness.key_press(Key::CloseBracket);
        harness.key_press(Key::CloseBracket);
        harness.run();
        assert_eq!(harness.state().brush().size, 3);
        click(&mut harness, 7, 3, Modifiers::NONE);
        assert_eq!(row(&harness, 3, 0..10), "1100110001");
        assert_eq!(pixel(&harness, 7, 2), Some(0));

        harness.key_press(Key::B);
        harness.run();
        assert_eq!(harness.state().brush().size, 1, "the pen kept size 1");
        for _ in 0..3 {
            harness.key_press(Key::OpenBracket);
        }
        harness.run();
        assert_eq!(harness.state().brush().size, 1, "never below 1");
        harness.get_by_label("Pixel-perfect");
    }

    #[test]
    fn shift_click_draws_a_line_from_the_last_point() {
        let (mut harness, _) = open("line");
        harness.run();
        click(&mut harness, 2, 2, Modifiers::NONE);
        click(&mut harness, 8, 2, Modifiers::SHIFT);
        assert_eq!(row(&harness, 2, 0..10), "0011111110");
        assert_eq!(undo_depth(&harness), 2, "the dot, then the line");
        click(&mut harness, 8, 6, Modifiers::SHIFT);
        for y in 2..=6 {
            assert_eq!(pixel(&harness, 8, y), Some(1));
        }
    }

    #[test]
    fn view_gestures_pan_and_zoom_without_drawing() {
        let (mut harness, _) = open("view");
        harness.run();
        let (zoom, offset) = (harness.state().zoom, harness.state().offset);

        // Space held: dragging pans.
        harness.key_down(Key::Space);
        harness.run();
        drag(&mut harness, PointerButton::Primary, &[(4, 4), (8, 4)]);
        harness.key_up(Key::Space);
        harness.run();
        assert!(harness.state().offset.x > offset.x, "panned right");
        assert_eq!(row(&harness, 4, 0..32), "0".repeat(32), "nothing drawn");

        // The middle button pans too.
        let offset = harness.state().offset;
        drag(&mut harness, PointerButton::Middle, &[(4, 4), (4, 1)]);
        assert!(harness.state().offset.y < offset.y);

        // Z held: a click zooms in, Alt-click zooms out.
        harness.key_down(Key::Z);
        harness.run();
        click(&mut harness, 10, 10, Modifiers::NONE);
        assert!(harness.state().zoom > zoom);
        click(&mut harness, 10, 10, Modifiers::ALT);
        assert_eq!(harness.state().zoom, zoom);
        harness.key_up(Key::Z);
        harness.run();
        assert_eq!(undo_depth(&harness), 0, "nothing was drawn");
    }

    #[test]
    fn the_owner_takes_over_an_agents_open_transaction() {
        let (mut harness, file) = open("take-over");
        let mut link = Link::find(&file).unwrap();
        call(&mut link, "begin_transaction", json!({ "name": "Sky" }));
        call(
            &mut link,
            "pixels",
            json!({ "points": [[0, 0]], "color": 2 }),
        );
        harness.run();
        click(&mut harness, 5, 5, Modifiers::NONE);

        let reply = link.call("info", &Map::new()).unwrap();
        let text = reply["content"].to_string();
        assert!(text.contains("The owner edited by hand"), "{text}");
        let info: Value =
            serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(info["data"]["transaction"], Value::Null, "{info}");
        let again = link.call("info", &Map::new()).unwrap();
        assert!(
            !again["content"].to_string().contains("owner edited"),
            "told once"
        );
        assert_eq!(
            undo_depth(&harness),
            2,
            "the agent's step, then the owner's"
        );
    }

    /// Like `drag`, with modifier keys held throughout.
    fn drag_holding(
        harness: &mut Harness<'static, App>,
        with: PointerButton,
        points: &[(i32, i32)],
        modifiers: Modifiers,
    ) {
        harness.event(Event::ModifiersChanged(modifiers));
        let first = at(harness, points[0].0, points[0].1);
        harness.hover_at(first);
        harness.run();
        button(harness, first, with, true, modifiers);
        for &(x, y) in &points[1..] {
            harness.hover_at(at(harness, x, y));
            harness.run();
        }
        let (x, y) = points[points.len() - 1];
        let last = at(harness, x, y);
        button(harness, last, with, false, modifiers);
        harness.event(Event::ModifiersChanged(Modifiers::NONE));
        harness.run();
    }

    fn last_step(harness: &Harness<'static, App>) -> Option<String> {
        link::lock(&harness.state().shared)
            .session
            .history()
            .can_undo()
            .map(str::to_owned)
    }

    #[test]
    fn shapes_preview_while_dragging_and_land_as_one_step() {
        let (mut harness, _) = open("shapes");
        harness.run();
        harness.key_press(Key::U);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Line);

        // While dragging, the line follows the mouse.
        let start = at(&harness, 2, 2);
        harness.hover_at(start);
        harness.run();
        button(
            &mut harness,
            start,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(at(&harness, 9, 2));
        harness.run();
        assert_eq!(row(&harness, 2, 0..12), "001111111100");
        harness.get_by_label_contains("line 8 × 1 from 2, 2");
        harness.hover_at(at(&harness, 5, 2));
        harness.run();
        assert_eq!(
            row(&harness, 2, 0..12),
            "001111000000",
            "the old preview is gone"
        );
        assert_eq!(undo_depth(&harness), 0, "not a step until release");
        let end = at(&harness, 5, 2);
        button(
            &mut harness,
            end,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(undo_depth(&harness), 1);
        assert_eq!(last_step(&harness).as_deref(), Some("Line"));

        // Shift snaps to two-by-one steps.
        drag_holding(
            &mut harness,
            PointerButton::Primary,
            &[(2, 10), (9, 13)],
            Modifiers::SHIFT,
        );
        assert_eq!(row(&harness, 10, 0..10), "0011000000");
        assert_eq!(row(&harness, 11, 0..10), "0000110000");
        assert_eq!(row(&harness, 12, 0..10), "0000001100");
        assert_eq!(row(&harness, 13, 0..10), "0000000000");

        // Shift+U: the rectangle, filled, with the right button's colour.
        harness.key_press_modifiers(Modifiers::SHIFT, Key::U);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Rectangle);
        harness.get_by_label("Filled").click();
        harness.run();
        harness.state_mut().secondary = 4;
        drag(
            &mut harness,
            PointerButton::Secondary,
            &[(20, 20), (22, 21)],
        );
        assert_eq!(row(&harness, 20, 19..24), "04440");
        assert_eq!(row(&harness, 21, 19..24), "04440");
        assert_eq!(last_step(&harness).as_deref(), Some("Rectangle"));

        // The ellipse, round with Shift and from the middle with Alt.
        harness.key_press_modifiers(Modifiers::SHIFT, Key::U);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Ellipse);
        drag_holding(
            &mut harness,
            PointerButton::Primary,
            &[(26, 6), (28, 5)],
            Modifiers::SHIFT | Modifiers::ALT,
        );
        assert_eq!(
            row(&harness, 6, 23..30),
            "0111110",
            "five across, centred on 26"
        );
        assert_eq!(pixel(&harness, 26, 3), Some(0), "a round corner");
        assert_eq!(pixel(&harness, 26, 4), Some(1));
    }

    #[test]
    fn escape_cancels_a_shape() {
        let (mut harness, _) = open("cancel");
        harness.run();
        harness.key_press(Key::U);
        let start = at(&harness, 1, 1);
        harness.hover_at(start);
        harness.run();
        button(
            &mut harness,
            start,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(at(&harness, 6, 1));
        harness.run();
        assert_eq!(pixel(&harness, 4, 1), Some(1));
        harness.key_press(Key::Escape);
        harness.run();
        assert_eq!(row(&harness, 1, 0..8), "00000000");
        let end = at(&harness, 6, 1);
        button(
            &mut harness,
            end,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(undo_depth(&harness), 0);
        assert_eq!(
            row(&harness, 1, 0..8),
            "00000000",
            "release after cancel draws nothing"
        );
    }

    #[test]
    fn fill_and_the_picker() {
        let (mut harness, _) = open("fill");
        harness.run();
        // A ring, then fill inside it and outside it.
        harness.key_press(Key::U);
        harness.key_press_modifiers(Modifiers::SHIFT, Key::U);
        harness.run();
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (6, 6)]);
        harness.key_press(Key::G);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Fill);
        harness.state_mut().primary = 5;
        click(&mut harness, 4, 4, Modifiers::NONE);
        assert_eq!(row(&harness, 4, 0..8), "00155510");
        assert_eq!(pixel(&harness, 0, 0), Some(0), "the fill stayed inside");
        assert_eq!(last_step(&harness).as_deref(), Some("Fill"));
        // Contiguous off: every 5 on the layer turns 7.
        harness.get_by_label("Contiguous").click();
        harness.state_mut().primary = 7;
        click(&mut harness, 3, 3, Modifiers::NONE);
        assert_eq!(row(&harness, 4, 0..8), "00177710");

        // The picker: left sets the primary, right the secondary.
        harness.key_press(Key::I);
        harness.run();
        assert_eq!(harness.state().tool, Tool::Picker);
        click(&mut harness, 2, 2, Modifiers::NONE);
        assert_eq!(harness.state().primary, 1);
        let pos = at(&harness, 4, 4);
        button(
            &mut harness,
            pos,
            PointerButton::Secondary,
            true,
            Modifiers::NONE,
        );
        button(
            &mut harness,
            pos,
            PointerButton::Secondary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(harness.state().secondary, 7);

        // Alt with the pen picks instead of drawing.
        harness.key_press(Key::B);
        harness.run();
        click(&mut harness, 0, 0, Modifiers::ALT);
        assert_eq!(harness.state().primary, 0);
        assert_eq!(pixel(&harness, 0, 0), Some(0), "nothing drawn");
    }

    #[test]
    fn the_picker_looks_through_layers_when_asked() {
        let (mut harness, file) = open("pick-layers");
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "pixels",
            json!({ "points": [[3, 3]], "color": 9 }),
        );
        call(&mut link, "add_layer", json!({}));
        harness.run();
        harness.key_press(Key::I);
        harness.run();
        click(&mut harness, 3, 3, Modifiers::NONE);
        assert_eq!(harness.state().primary, 0, "the current layer is empty");
        harness.get_by_label("All layers").click();
        harness.run();
        click(&mut harness, 3, 3, Modifiers::NONE);
        assert_eq!(harness.state().primary, 9);
    }

    #[test]
    fn the_pens_replace_mode_changes_only_the_other_colour() {
        let (mut harness, file) = open("replace");
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "pixels",
            json!({ "points": [[1, 1], [3, 1], [5, 1]], "color": 2 }),
        );
        call(
            &mut link,
            "pixels",
            json!({ "points": [[2, 1]], "color": 6 }),
        );
        harness.run();
        // The pen is already the tool, so Shift+B goes straight to its next mode.
        harness.key_press_modifiers(Modifiers::SHIFT, Key::B);
        harness.run();
        assert_eq!(harness.state().settings.pen_mode, PenMode::Replace);
        harness.get_by_label("Replace");
        harness.state_mut().primary = 4;
        harness.state_mut().secondary = 2;
        drag(&mut harness, PointerButton::Primary, &[(0, 1), (6, 1)]);
        assert_eq!(row(&harness, 1, 0..7), "0464040");
        assert_eq!(last_step(&harness).as_deref(), Some("Replace colour"));
    }

    #[test]
    fn closing_with_unsaved_changes_asks_first() {
        let (mut harness, file) = open("close");
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "pixels",
            json!({ "points": [[1, 1]], "color": 2 }),
        );
        harness.run();

        request_close(&mut harness);
        assert_eq!(harness.state().pending, Some(Pending::CloseWindow));
        harness.get_by_label("Close without saving?");
        assert!(
            harness.query_by_label("Save and close").is_none(),
            "a document never saved has nowhere to save to"
        );
        harness.get_by_label("Save as…");
        harness.get_by_label("Cancel").click();
        harness.run();
        assert!(harness.state().pending.is_none());
        assert!(harness.query_by_label("Close without saving?").is_none());
        assert!(!harness.state().may_close);

        request_close(&mut harness);
        harness.get_by_label("Close without saving").click();
        harness.run();
        assert!(harness.state().may_close);
    }

    #[test]
    fn tabs_keep_their_own_view_and_undo_and_closing_asks_about_each() {
        let (mut harness, _) = open("tabs");
        harness.run();
        click(&mut harness, 1, 1, Modifiers::NONE);
        harness.state_mut().fit = false;
        harness.state_mut().zoom = 7;
        harness.run();
        ctrl(&mut harness, Key::C);

        // A second document in its own tab, drawn on and fitted afresh.
        ctrl(&mut harness, Key::N);
        harness.get_by_label("Create").click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.tabs.len(), 2);
        assert_eq!(
            harness.query_all_by_label_contains("Document tab").count(),
            2
        );
        assert_ne!(harness.state().zoom, 7);
        assert_eq!(pixel(&harness, 1, 1), Some(0));
        click(&mut harness, 2, 2, Modifiers::NONE);
        // Ctrl+V pastes what was copied in the other tab.
        ctrl(&mut harness, Key::V);
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(pixel(&harness, 1, 1), Some(1), "pasted from the other tab");

        // Back to the first: its zoom, and an undo that is its own.
        ctrl(&mut harness, Key::Tab);
        assert_eq!(harness.state().info.front_tab, 0);
        assert_eq!(harness.state().zoom, 7);
        ctrl(&mut harness, Key::Z);
        assert_eq!(pixel(&harness, 1, 1), Some(0));
        ctrl_shift(&mut harness, Key::Tab);
        assert_eq!(pixel(&harness, 2, 2), Some(1), "the second kept its own");

        // Closing the window asks about each unsaved tab in turn.
        ctrl(&mut harness, Key::Tab);
        click(&mut harness, 3, 3, Modifiers::NONE);
        request_close(&mut harness);
        harness.get_by_label("Close without saving?");
        harness.get_by_label("Close without saving").click();
        harness.run_steps(4);
        assert!(!harness.state().may_close, "the other tab is unsaved too");
        assert_eq!(harness.state().info.tabs.len(), 1);
        harness.get_by_label("Close without saving?");
        harness.get_by_label("Close without saving").click();
        harness.run_steps(4);
        assert!(harness.state().may_close);
    }

    #[test]
    fn every_tab_can_be_reached_when_more_are_open_than_fit() {
        let (mut harness, _) = open("tabs-overflow");
        harness.run();
        for k in 0..12 {
            let mut session = Session::default();
            let path = temp_ochre(&format!("overflow-{k:02}"));
            session
                .run(
                    "new_document",
                    json!({ "width": 8, "height": 8 }).as_object().unwrap(),
                )
                .unwrap();
            session
                .run(
                    "save",
                    json!({ "path": path.display().to_string() })
                        .as_object()
                        .unwrap(),
                )
                .unwrap();
            link::lock(&harness.state().shared).add_tab(session);
        }
        harness.run();
        let name = |k: usize| {
            temp_ochre(&format!("overflow-{k:02}"))
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        let tab = |harness: &Harness<'static, App>, k: usize| {
            harness
                .get_by_label(&format!("Document tab {}", name(k)))
                .rect()
        };
        assert_eq!(harness.state().info.tabs.len(), 13);

        // The last one opened is in front, scrolled into view before the
        // buttons at the end; the first ones have scrolled off to the left.
        let all = harness.get_by_label("All tabs").rect();
        let strip_left = TOOL_BAR_WIDTH;
        let last = tab(&harness, 11);
        assert!(
            last.left() >= strip_left && last.right() <= all.left(),
            "the tab in front is in view: {last:?}, list button at {all:?}"
        );
        assert!(
            tab(&harness, 0).right() <= strip_left,
            "the first has scrolled away"
        );
        let side = harness.state().prefs.side_width;
        assert!(
            all.right() <= 1280.0 - side,
            "the list button is clear of the dock"
        );

        // The list of tabs brings the first forward, and it scrolls into view.
        harness.get_by_label("All tabs").click();
        harness.run();
        harness.get_by_label(&name(0)).click();
        harness.run();
        assert_eq!(harness.state().info.front_tab, 1, "after the untitled tab");
        let first = tab(&harness, 0);
        assert!(
            first.left() >= strip_left && first.right() <= all.left(),
            "the chosen tab came into view: {first:?}"
        );

        // With few tabs there is nothing to list.
        for _ in 0..12 {
            link::lock(&harness.state().shared).close_front();
            harness.run();
        }
        assert_eq!(harness.state().info.tabs.len(), 1);
        assert!(harness.query_by_label("All tabs").is_none());
    }

    #[test]
    fn save_and_close_saves_first() {
        let (mut harness, file) = open("save-close");
        let mut link = Link::find(&file).unwrap();
        let path = temp_ochre("save-close");
        call(
            &mut link,
            "save",
            json!({ "path": path.display().to_string() }),
        );
        call(
            &mut link,
            "pixels",
            json!({ "points": [[1, 1]], "color": 2 }),
        );
        harness.run();

        request_close(&mut harness);
        harness.get_by_label("Save and close").click();
        harness.run_steps(8);
        assert!(harness.state().may_close);
        let state = link::lock(&harness.state().shared);
        assert!(!state.session.has_unsaved_changes());
        let reopened = ochre_core::file::open(&path).unwrap();
        assert_eq!(reopened.get(1, 1), Some(2), "the change was saved");
        drop(state);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn closing_with_nothing_unsaved_does_not_ask() {
        let (mut harness, _) = open("clean-close");
        harness.run();
        request_close(&mut harness);
        assert!(harness.state().pending.is_none());
    }

    fn script(harness: &mut Harness<'static, App>, answers: &[Option<&PathBuf>]) {
        harness.state_mut().asker = Asker::Script(answers.iter().map(|a| a.cloned()).collect());
    }

    fn size(harness: &Harness<'static, App>) -> (u32, u32) {
        let state = link::lock(&harness.state().shared);
        let d = state.session.document();
        (d.width(), d.height())
    }

    fn ctrl(harness: &mut Harness<'static, App>, key: Key) {
        harness.key_press_modifiers(Modifiers::COMMAND, key);
        harness.run_steps(4);
    }

    fn ctrl_shift(harness: &mut Harness<'static, App>, key: Key) {
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, key);
        harness.run_steps(4);
    }

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("ochre-window-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn menus_show_shortcuts_and_run_commands() {
        let (mut harness, _) = open("menus");
        harness.run();
        // ("Select" is also a tool, so it is not unique.)
        for menu in ["File", "Edit", "Image", "Layer", "Colour", "View", "Help"] {
            harness.get_by_label(menu);
        }
        harness.get_by_label("File").click();
        harness.run_steps(4);
        // Each item shows its shortcut.
        harness.get_by_label("New… Ctrl+N");
        harness.get_by_label("Save as… Ctrl+Shift+S");
        harness.get_by_label("Repeat export Ctrl+Shift+X");
        harness.key_press(Key::Escape);
        harness.run_steps(4);

        // Image > Resize canvas opens the dialog, which runs resize_canvas.
        harness.get_by_label("Image").click();
        harness.run_steps(4);
        harness.get_by_label("Resize canvas…").click();
        harness.run_steps(4);
        harness.get_by_label("Resize canvas");
        assert!(matches!(harness.state().form, Some(Form::Resize { .. })));
        harness.state_mut().form = Some(Form::Resize {
            width: 40,
            height: 20,
            anchor: 0,
        });
        harness.run_steps(2);
        harness.get_by_label("From 32 × 32 to 40 × 20; new pixels are colour 0");
        harness.get_by_label("Resize").click();
        harness.run_steps(4);
        assert!(harness.state().form.is_none());
        assert_eq!(size(&harness), (40, 20));
        assert_eq!(last_step(&harness).as_deref(), Some("Resize canvas"));
        ctrl(&mut harness, Key::Z);
        assert_eq!(size(&harness), (32, 32));

        // Layer menu items run layer commands; Ctrl+Shift+N adds a layer.
        ctrl_shift(&mut harness, Key::N);
        assert_eq!(harness.state().info.layers.len(), 2);
        harness.get_by_label("Layer").click();
        harness.run_steps(4);
        harness.get_by_label("Merge down Ctrl+E").click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.layers.len(), 1);

        // Help > Keyboard shortcuts lists them; keys leave the canvas alone
        // while a dialog is open.
        harness.key_press(Key::F1);
        // The list takes a few frames to settle its size.
        harness.run_steps(12);
        assert_eq!(harness.state().form, Some(Form::Shortcuts));
        harness.get_by_label("Swap colours");
        harness.get_by_label("Ctrl+Shift+E");
        harness.key_press(Key::E);
        harness.run_steps(2);
        assert_eq!(harness.state().tool, Tool::Pen, "E did nothing");
        harness.get_by_label("Close").click();
        harness.run_steps(4);
        assert!(harness.state().form.is_none());
    }

    #[test]
    fn new_opens_a_tab_and_closing_asks_about_unsaved_changes() {
        let (mut harness, _) = open("new");
        harness.run();
        ctrl(&mut harness, Key::N);
        harness.get_by_label("New document");
        harness.get_by_label("32 × 32 pixels, 1,024 in all");
        harness.state_mut().form = Some(Form::New {
            width: 64,
            height: 48,
            preset: 2,
            tiled: false,
            tile_width: 16,
            tile_height: 16,
            across: 4,
            down: 3,
            frames: None,
        });
        harness.run_steps(2);
        harness.get_by_label("64 × 48 pixels, 3,072 in all");
        harness.get_by_label("Create").click();
        harness.run_steps(4);
        assert_eq!(size(&harness), (64, 48));
        assert_eq!(harness.state().info.palette.len(), 5, "4 greys and clear");

        assert_eq!(harness.state().info.tabs.len(), 1, "the blank one gave way");

        // With a change, New opens a tab beside it; nothing is asked or
        // lost, and Ctrl+Tab goes back.
        click(&mut harness, 3, 3, Modifiers::NONE);
        ctrl(&mut harness, Key::N);
        harness.get_by_label("Create").click();
        harness.run_steps(4);
        assert!(harness.state().pending.is_none());
        assert_eq!(harness.state().info.tabs.len(), 2);
        assert_eq!(harness.state().info.front_tab, 1);
        assert_eq!(pixel(&harness, 3, 3), Some(0), "a new blank document");
        ctrl(&mut harness, Key::Tab);
        assert_eq!(harness.state().info.front_tab, 0);
        assert_eq!(pixel(&harness, 3, 3), Some(1));

        // Closing the changed one asks first; Cancel keeps it.
        ctrl(&mut harness, Key::W);
        harness.get_by_label("Discard unsaved changes?");
        harness.get_by_label("Cancel").click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.tabs.len(), 2);
        assert_eq!(pixel(&harness, 3, 3), Some(1));
        ctrl(&mut harness, Key::W);
        harness.get_by_label("Discard changes").click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.tabs.len(), 1);
        assert_eq!(pixel(&harness, 3, 3), Some(0), "the other tab is left");
        assert!(harness.state().pending.is_none());
    }

    #[test]
    fn save_as_open_and_recent_documents() {
        let (mut harness, _) = open("files");
        harness.run();
        let first = temp_file("first.ochre");
        let typed = temp_file("second");
        let second = typed.with_extension("ochre");
        click(&mut harness, 1, 1, Modifiers::NONE);

        // Ctrl+S on an untitled document asks where.
        script(&mut harness, &[Some(&first)]);
        ctrl(&mut harness, Key::S);
        assert!(first.exists());
        assert_eq!(
            harness.state().info.name,
            first.file_name().unwrap().to_str().unwrap()
        );
        assert!(!harness.state().info.unsaved);
        assert_eq!(harness.state().recent.list()[0], first);

        // Save as, typing no extension, adds .ochre.
        script(&mut harness, &[Some(&typed)]);
        ctrl_shift(&mut harness, Key::S);
        assert!(second.exists());
        assert_eq!(harness.state().info.path.as_ref(), Some(&second));
        assert_eq!(
            harness.state().recent.list()[..2],
            [second.clone(), first.clone()]
        );

        // Opening with unsaved changes opens a tab; the changes stay in
        // theirs.
        click(&mut harness, 2, 2, Modifiers::NONE);
        script(&mut harness, &[Some(&first)]);
        ctrl(&mut harness, Key::O);
        assert!(harness.state().pending.is_none());
        assert_eq!(harness.state().info.path.as_ref(), Some(&first));
        assert_eq!(pixel(&harness, 2, 2), Some(0));
        assert_eq!(harness.state().info.tabs.len(), 2);
        assert!(harness.state().info.tabs[0].2, "the other tab is unsaved");

        // File > Open recent: a document open already comes forward.
        harness.get_by_label("File").click();
        harness.run_steps(4);
        harness.get_by_label("Open recent").hover();
        harness.run_steps(4);
        harness
            .get_by_label(second.file_name().unwrap().to_str().unwrap())
            .click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.path.as_ref(), Some(&second));

        // Cancelling the dialog does nothing.
        script(&mut harness, &[None]);
        ctrl(&mut harness, Key::O);
        assert_eq!(harness.state().info.path.as_ref(), Some(&second));

        // A PNG opens as an untitled document named after it.
        let png = temp_file("lantern.png");
        let image = ochre_core::Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
        };
        std::fs::write(&png, ochre_core::render::encode_png(&image).unwrap()).unwrap();
        script(&mut harness, &[Some(&png)]);
        ctrl(&mut harness, Key::O);
        assert_eq!(harness.state().info.path, None);
        assert_eq!(
            harness.state().info.file_name,
            format!("{}-lantern.ochre", std::process::id())
        );
        assert_eq!(size(&harness), (2, 1));
        harness.get_by_label_contains("Imported");

        // Closing the tabs: the PNG's, then the unsaved one (asked about),
        // then the last, which leaves a new untitled document.
        assert_eq!(harness.state().info.tabs.len(), 3);
        ctrl(&mut harness, Key::W);
        assert_eq!(harness.state().info.tabs.len(), 2);
        ctrl(&mut harness, Key::W);
        harness.get_by_label("Discard unsaved changes?");
        harness.get_by_label("Discard changes").click();
        harness.run_steps(4);
        assert_eq!(harness.state().info.tabs.len(), 1);
        assert_eq!(harness.state().info.path.as_ref(), Some(&first));
        ctrl(&mut harness, Key::W);
        assert_eq!(harness.state().info.tabs.len(), 1);
        assert_eq!(harness.state().info.name, "Untitled");
        for f in [first, second, png] {
            std::fs::remove_file(f).unwrap();
        }
    }

    #[test]
    fn export_and_repeat_export() {
        let (mut harness, _) = open("export");
        harness.run();
        click(&mut harness, 0, 0, Modifiers::NONE);
        let out = temp_file("export.png");

        // Repeat export before any export opens the dialog.
        ctrl_shift(&mut harness, Key::X);
        harness.get_by_label("Export image");
        harness.state_mut().form = Some(Form::Export {
            scale: 3,
            hidden_layers: false,
            selection: false,
        });
        harness.run_steps(2);
        harness.get_by_label("A PNG of 96 × 96 pixels");
        script(&mut harness, &[Some(&out)]);
        harness.get_by_label("Export…").click();
        harness.run_steps(4);
        let image = ochre_core::file::import_png(&out).unwrap();
        assert_eq!((image.width(), image.height()), (96, 96));

        // Repeat export writes again without asking.
        std::fs::remove_file(&out).unwrap();
        script(&mut harness, &[]);
        ctrl_shift(&mut harness, Key::X);
        assert!(out.exists());
        assert!(
            harness
                .state()
                .notice
                .as_ref()
                .unwrap()
                .0
                .starts_with("Exported 96x96")
        );
        std::fs::remove_file(out).unwrap();
    }

    #[derive(Debug)]
    struct Dropped(PathBuf);

    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn dropping_a_file_opens_it() {
        let (mut harness, _) = open("drop");
        harness.run();
        let path = temp_file("dropped.ochre");
        let mut doc = Session::default();
        let args = json!({ "width": 5, "height": 7 });
        doc.run("new_document", args.as_object().unwrap()).unwrap();
        let args = json!({ "path": path.display().to_string() });
        doc.run("save", args.as_object().unwrap()).unwrap();

        harness
            .input_mut()
            .dropped_files
            .push(std::sync::Arc::new(Dropped(path.clone())));
        harness.run_steps(4);
        assert_eq!(size(&harness), (5, 7));
        assert_eq!(harness.state().info.path.as_ref(), Some(&path));
        std::fs::remove_file(path).unwrap();
    }

    /// Changes the document as an agent would, without the link.
    fn setup(harness: &mut Harness<'static, App>, name: &str, args: Value) {
        {
            let mut state = link::lock(&harness.state().shared);
            state.session.run(name, args.as_object().unwrap()).unwrap();
            state.dirty.add(Dirty::All);
            state.revision += 1;
        }
        harness.run();
    }

    fn selected(harness: &Harness<'static, App>) -> Option<(usize, Bounds)> {
        harness.state().info.selected
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Bounds {
        Bounds {
            x,
            y,
            width,
            height,
        }
    }

    fn key(harness: &mut Harness<'static, App>, modifiers: Modifiers, key: Key) {
        harness.key_press_modifiers(modifiers, key);
        harness.run();
    }

    #[test]
    fn selecting_by_dragging_and_with_the_wand() {
        let (mut harness, _) = open("select");
        harness.run();
        key(&mut harness, Modifiers::NONE, Key::M);
        assert_eq!(harness.state().tool, Tool::Select);

        drag(&mut harness, PointerButton::Primary, &[(2, 2), (5, 4)]);
        assert_eq!(selected(&harness), Some((12, rect(2, 2, 4, 3))));
        harness.get_by_label_contains("selection 4 × 3 at 2, 2");
        assert_eq!(last_step(&harness).as_deref(), Some("Select rectangle"));
        assert_eq!(
            harness.state().title,
            "Untitled - Ochre",
            "selecting changes nothing to save"
        );
        let runs = harness.state().outline.as_ref().map(|(_, r)| r.len());
        assert_eq!(runs, Some(4), "the ants go round a rectangle");

        // Shift adds, Alt takes away.
        drag_holding(
            &mut harness,
            PointerButton::Primary,
            &[(10, 10), (11, 11)],
            Modifiers::SHIFT,
        );
        assert_eq!(selected(&harness).unwrap().0, 16);
        drag_holding(
            &mut harness,
            PointerButton::Primary,
            &[(2, 2), (3, 4)],
            Modifiers::ALT,
        );
        assert_eq!(selected(&harness).unwrap().0, 10);

        // The pen draws only inside.
        key(&mut harness, Modifiers::NONE, Key::B);
        drag(&mut harness, PointerButton::Primary, &[(0, 3), (12, 3)]);
        assert_eq!(row(&harness, 3, 0..13), "0000110000000");

        // A click with the Select tool selects nothing.
        key(&mut harness, Modifiers::NONE, Key::M);
        click(&mut harness, 1, 1, Modifiers::NONE);
        assert_eq!(selected(&harness), None);
        assert!(harness.state().outline.is_none());

        // The wand: the connected area, then that colour everywhere.
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[20, 20]], "color": 1 }),
        );
        key(&mut harness, Modifiers::NONE, Key::W);
        assert_eq!(harness.state().tool, Tool::Wand);
        click(&mut harness, 4, 3, Modifiers::NONE);
        assert_eq!(selected(&harness), Some((2, rect(4, 3, 2, 1))));
        assert_eq!(last_step(&harness).as_deref(), Some("Select colour"));
        harness.get_by_label("Contiguous").click();
        harness.run();
        click(&mut harness, 4, 3, Modifiers::NONE);
        assert_eq!(selected(&harness).unwrap().0, 3);
        click(&mut harness, 32, 1, Modifiers::NONE);
        assert_eq!(selected(&harness), None, "off the canvas: nothing");

        // Select all, nothing, and the opposite.
        key(&mut harness, Modifiers::COMMAND, Key::A);
        assert_eq!(selected(&harness).unwrap().0, 32 * 32);
        key(&mut harness, Modifiers::COMMAND, Key::D);
        assert_eq!(selected(&harness), None);
        click(&mut harness, 4, 3, Modifiers::NONE);
        key(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::I);
        assert_eq!(selected(&harness).unwrap().0, 32 * 32 - 3);
    }

    #[test]
    fn moving_nudging_putting_down_and_back() {
        let (mut harness, _) = open("move");
        harness.run();
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[2, 2], [3, 2], [4, 2], [2, 3], [3, 3], [4, 3]], "color": 1 }),
        );
        key(&mut harness, Modifiers::NONE, Key::M);
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (4, 3)]);
        let steps = undo_depth(&harness);

        // Drag them: they float until put down.
        key(&mut harness, Modifiers::NONE, Key::V);
        assert_eq!(harness.state().tool, Tool::Move);
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(3, 2), (5, 3), (6, 4)],
        );
        assert_eq!(row(&harness, 2, 0..9), "000000000");
        assert_eq!(row(&harness, 4, 0..9), "000001110");
        assert_eq!(undo_depth(&harness), steps, "not a step yet");
        assert_eq!(harness.state().info.floating, Some((3, 2)));
        harness.get_by_label_contains("moved 3, 2");
        assert_eq!(selected(&harness), Some((6, rect(5, 4, 3, 2))));

        // Nudge, then Enter puts them down as one step.
        key(&mut harness, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(harness.state().info.floating, Some((4, 2)));
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(harness.state().info.floating, None);
        assert_eq!(undo_depth(&harness), steps + 1);
        assert_eq!(last_step(&harness).as_deref(), Some("Move"));
        assert_eq!(row(&harness, 4, 0..10), "0000001110");
        assert_eq!(row(&harness, 5, 0..10), "0000001110");

        // Arrows lift what is selected; Esc puts it back.
        key(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(harness.state().info.floating, Some((0, 10)));
        assert_eq!(row(&harness, 14, 0..10), "0000001110");
        assert_eq!(row(&harness, 4, 0..10), "0000000000");
        key(&mut harness, Modifiers::NONE, Key::Escape);
        assert_eq!(harness.state().info.floating, None);
        assert_eq!(row(&harness, 4, 0..10), "0000001110");
        assert_eq!(row(&harness, 14, 0..10), "0000000000");
        assert_eq!(undo_depth(&harness), steps + 1);
        assert_eq!(selected(&harness), Some((6, rect(6, 4, 3, 2))));

        // Undo takes the move back.
        key(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(row(&harness, 2, 0..10), "0011100000");
        assert_eq!(row(&harness, 4, 0..10), "0000000000");

        // With nothing selected the Move tool moves the whole layer.
        key(&mut harness, Modifiers::COMMAND, Key::D);
        drag(&mut harness, PointerButton::Primary, &[(0, 0), (1, 0)]);
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(row(&harness, 2, 0..10), "0001110000");
        assert_eq!(selected(&harness), None, "nothing becomes selected");
    }

    #[test]
    fn copy_paste_cut_clear_and_pictures_from_elsewhere() {
        let (mut harness, _) = open("clipboard");
        harness.run();
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[2, 2], [3, 2]], "color": 1 }),
        );
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[2, 3]], "color": 5 }),
        );
        key(&mut harness, Modifiers::NONE, Key::M);
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (3, 3)]);

        // Copy goes on the system clipboard too (Ctrl+C arrives as a copy
        // event from the system, a key in tests).
        harness.event(Event::Copy);
        harness.run();
        let copied = harness.state().copied.clone().expect("copied");
        assert_eq!((copied.width, copied.height), (2, 2));
        assert_eq!(&copied.rgba[..4], &[0, 0, 0, 255]);

        // Ochre's own copy pastes where it came from, floating.
        let steps = undo_depth(&harness);
        key(&mut harness, Modifiers::COMMAND, Key::V);
        assert_eq!(harness.state().tool, Tool::Move);
        assert_eq!(harness.state().info.floating, Some((0, 0)));
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (6, 2)]);
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(undo_depth(&harness), steps + 1);
        assert_eq!(last_step(&harness).as_deref(), Some("Paste"));
        assert_eq!(row(&harness, 2, 0..9), "001100110");
        assert_eq!(row(&harness, 3, 0..9), "005000500");

        // Ochre's own copy coming back from the system clipboard pastes
        // where it came from; Esc takes it away again.
        let steps = undo_depth(&harness);
        let same = ColorImage::from_rgba_unmultiplied([2, 2], &copied.rgba);
        harness.event(Event::PasteImage(Arc::new(same)));
        harness.run();
        assert_eq!(harness.state().info.floating, Some((0, 0)));
        assert_eq!(selected(&harness), Some((4, rect(2, 2, 2, 2))));
        key(&mut harness, Modifiers::NONE, Key::Escape);
        assert_eq!(undo_depth(&harness), steps);
        assert_eq!(row(&harness, 2, 0..9), "001100110");

        // A picture from elsewhere: colours become the nearest in the
        // palette, transparent pixels stay out, and it lands top-left.
        key(&mut harness, Modifiers::COMMAND, Key::D);
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[1, 0]], "color": 3 }),
        );
        let picture = ColorImage::from_rgba_unmultiplied([2, 1], &[10, 12, 9, 255, 0, 0, 0, 0]);
        harness.event(Event::PasteImage(Arc::new(picture)));
        harness.run();
        let notice = harness.state().notice.clone().unwrap();
        assert!(notice.1, "{notice:?}");
        assert!(
            notice
                .0
                .contains("1 colour became the nearest palette colour"),
            "{notice:?}"
        );
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(row(&harness, 0, 0..3), "130");

        // Cut takes the selection (the pasted pixel) away.
        key(&mut harness, Modifiers::COMMAND, Key::X);
        assert_eq!(row(&harness, 0, 0..3), "030");
        assert_eq!(last_step(&harness).as_deref(), Some("Cut"));

        // Delete clears what is selected.
        key(&mut harness, Modifiers::NONE, Key::M);
        drag(&mut harness, PointerButton::Primary, &[(6, 2), (7, 3)]);
        key(&mut harness, Modifiers::NONE, Key::Delete);
        assert_eq!(row(&harness, 2, 0..9), "001100000");
        assert_eq!(row(&harness, 3, 0..9), "005000000");
        assert_eq!(last_step(&harness).as_deref(), Some("Clear"));
    }

    #[test]
    fn flip_turn_crop_and_export_the_selection() {
        let (mut harness, _) = open("transform");
        harness.run();
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[2, 2]], "color": 1 }),
        );
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[3, 2]], "color": 5 }),
        );
        key(&mut harness, Modifiers::NONE, Key::M);
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (3, 2)]);

        key(&mut harness, Modifiers::SHIFT, Key::H);
        assert_eq!(row(&harness, 2, 0..5), "00510");
        assert_eq!(last_step(&harness).as_deref(), Some("Flip horizontally"));

        // While floating, a turn changes the floating pixels.
        key(&mut harness, Modifiers::NONE, Key::V);
        drag(&mut harness, PointerButton::Primary, &[(2, 2), (2, 4)]);
        let steps = undo_depth(&harness);
        key(&mut harness, Modifiers::SHIFT, Key::R);
        assert_eq!(undo_depth(&harness), steps, "still floating");
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert_eq!(pixel(&harness, 2, 4), Some(5));
        assert_eq!(pixel(&harness, 2, 5), Some(1));
        assert_eq!(selected(&harness), Some((2, rect(2, 4, 1, 2))));

        // Export just the selection.
        let out = temp_file("selection.png");
        key(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::R);
        harness.run_steps(2);
        assert!(matches!(
            harness.state().form,
            Some(Form::Export {
                selection: true,
                ..
            })
        ));
        harness.get_by_label("A PNG of 1 × 2 pixels");
        script(&mut harness, &[Some(&out)]);
        harness.get_by_label("Export…").click();
        harness.run_steps(4);
        let image = ochre_core::file::import_png(&out).unwrap();
        assert_eq!((image.width(), image.height()), (1, 2));
        std::fs::remove_file(out).unwrap();

        // Crop to it from the Image menu.
        harness.get_by_label("Image").click();
        harness.run();
        harness.get_by_label("Crop to selection").click();
        harness.run_steps(4);
        assert_eq!(size(&harness), (1, 2));
        assert_eq!(row(&harness, 0, 0..1), "5");
    }

    fn layer_names(harness: &Harness<'static, App>) -> Vec<String> {
        harness
            .state()
            .info
            .layers
            .iter()
            .map(|l| l.name.clone())
            .collect()
    }

    fn shown(harness: &Harness<'static, App>) -> Vec<usize> {
        link::lock(&harness.state().shared)
            .session
            .document()
            .shown_layers()
    }

    fn palette_hex(harness: &Harness<'static, App>) -> Vec<String> {
        link::lock(&harness.state().shared)
            .session
            .document()
            .palette()
            .to_hex_list()
    }

    #[test]
    fn the_gradient_dialog_adds_a_ramp_between_primary_and_secondary() {
        let (mut harness, _) = open("palette-gradient");
        harness.run();
        let start = palette_hex(&harness);
        harness.state_mut().primary = 1;
        harness.state_mut().secondary = 6;
        harness.run();
        let (p, q) = (start[1].clone(), start[6].clone());
        harness
            .get_by_label("Gradient from primary to secondary…")
            .click();
        harness.run();
        assert_eq!(
            harness.state().form,
            Some(Form::Gradient {
                steps: 4,
                hue_shift: 0
            })
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "Colours between")
            .set_value_accesskit(3.0);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "Hue shift")
            .set_value_accesskit(50.0);
        harness.run();
        harness.get_by_label("Add").click();
        harness.run();
        let after = palette_hex(&harness);
        assert_eq!(after.len(), start.len() + 3);
        assert_eq!(last_step(&harness).as_deref(), Some("Add gradient"));
        // The primary and secondary stay on their colours.
        let state = harness.state();
        assert_eq!(after[state.primary as usize], p);
        assert_eq!(after[state.secondary as usize], q);
        // The new colours and the primary are one ramp.
        assert!(
            state
                .info
                .ramps
                .iter()
                .any(|r| r.contains(state.primary) && r.end - r.start >= 3),
            "{:?}",
            state.info.ramps
        );
        assert_eq!(state.last_gradient, (3, 50), "remembered for next time");
    }

    #[test]
    fn the_palette_panel_edits_colours() {
        let (mut harness, _) = open("palette-panel");
        harness.run();
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[0, 0], [1, 0]], "color": 3 }),
        );
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[2, 0]], "color": 8 }),
        );
        let start = palette_hex(&harness);

        // Double-click opens the editor; the canvas previews, the document
        // waits for OK.
        harness.get_by_label_contains("Palette colour 3 ").click();
        harness.step();
        harness.get_by_label_contains("Palette colour 3 ").click();
        harness.run();
        assert_eq!(harness.state().editor.as_ref().map(|e| e.index), Some(3));
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Hex")
            .click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.event(Event::Text("#ff00ff".into()));
        harness.run();
        assert!(
            harness.state().shown_swap.is_some(),
            "the canvas previews it"
        );
        assert_eq!(palette_hex(&harness), start, "not yet in the document");
        harness.get_by_label("OK").click();
        harness.run();
        assert_eq!(palette_hex(&harness)[3], "#ff00ff");
        assert_eq!(last_step(&harness).as_deref(), Some("Set colour"));
        assert!(harness.state().shown_swap.is_none());

        // Cancel leaves it alone; the number fields have names.
        harness.get_by_label("Edit colour…").click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Green")
            .set_value_accesskit(255.0);
        harness.run();
        assert_eq!(
            harness.state().editor.as_ref().map(|e| e.color().to_hex()),
            Some("#ffffff".into())
        );
        harness.get_by_label("Cancel").click();
        harness.run();
        assert_eq!(palette_hex(&harness)[3], "#ff00ff");

        // Add copies the primary colour after it; pixels keep their colours.
        harness.get_by_label("Add colour").click();
        harness.run();
        assert_eq!(palette_hex(&harness).len(), 17);
        assert_eq!(palette_hex(&harness)[4], "#ff00ff");
        assert_eq!(harness.state().primary, 4);
        assert_eq!(row(&harness, 0, 0..3), "339", "8 moved along to 9");

        // Deleting a colour in use asks which colour its pixels become.
        harness.state_mut().primary = 3;
        harness.get_by_label("Delete colour").click();
        harness.run();
        assert!(harness.state().delete_ask.is_some());
        harness
            .get_by_label_contains("Replacement colour 1 ")
            .click();
        harness.run();
        harness.get_by_label("Confirm delete").click();
        harness.run();
        assert!(harness.state().delete_ask.is_none());
        assert_eq!(row(&harness, 0, 0..3), "118");
        assert_eq!(palette_hex(&harness).len(), 16);

        // The starter's grey ramp grew with the added colour and shrank
        // with the deleted one. Unmark it, then mark a shorter one from
        // the primary to the secondary.
        assert_eq!(harness.state().info.ramps, [Ramp { start: 1, end: 5 }]);
        harness.state_mut().primary = 1;
        harness.state_mut().secondary = 4;
        harness.run();
        harness.get_by_label("Unmark ramp").click();
        harness.run();
        assert!(harness.state().info.ramps.is_empty());
        harness
            .get_by_label("Mark ramp (primary to secondary)")
            .click();
        harness.run();
        assert_eq!(harness.state().info.ramps, [Ramp { start: 1, end: 4 }]);

        // The pen's shade mode steps along it: left lighter, right darker.
        harness.state_mut().settings.pen_mode = PenMode::Shade;
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(0, 0), (1, 0), (0, 0)],
        );
        assert_eq!(row(&harness, 0, 0..3), "228", "once per stroke");
        assert_eq!(last_step(&harness).as_deref(), Some("Shade"));
        drag(&mut harness, PointerButton::Secondary, &[(0, 0), (2, 0)]);
        assert_eq!(row(&harness, 0, 0..3), "118", "8 is in no ramp");

        // Drag colour 8 to the front: the picture stays.
        let from = harness
            .get_by_label_contains("Palette colour 8 ")
            .rect()
            .center();
        let to = harness
            .get_by_label_contains("Palette colour 0 ")
            .rect()
            .center();
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(from + vec2(4.0, 0.0));
        harness.run();
        harness.hover_at(to);
        harness.run();
        button(
            &mut harness,
            to,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(last_step(&harness).as_deref(), Some("Move colour"));
        assert_eq!(row(&harness, 0, 0..3), "220");

        // A palette file previewed in place of the document's, then stopped.
        let file = temp_file("swap.hex");
        // Transparent first, or reading it would put one there.
        let mut colours: Vec<String> = palette_hex(&harness)
            .iter()
            .map(|_| "102030".to_owned())
            .collect();
        colours[0] = "00000000".into();
        std::fs::write(
            &file,
            colours.join(
                "
",
            ),
        )
        .unwrap();
        harness.state_mut().preview_swap(&file);
        harness.run();
        assert!(harness.state().shown_swap.is_some());
        tap(&mut harness, "Stop");
        assert!(harness.state().shown_swap.is_none());
    }

    #[test]
    fn the_layers_panel_edits_layers() {
        let (mut harness, _) = open("layers-panel");
        harness.run();
        harness.get_by_label("New layer").click();
        harness.run();
        harness.get_by_label("New layer").click();
        harness.run();
        assert_eq!(layer_names(&harness), ["Layer 1", "Layer 2", "Layer 3"]);
        assert_eq!(harness.state().info.current, 2);
        assert_eq!(harness.state().thumbnails_drawn(), 3);

        // Click a row to make it current; the checkbox shows and hides.
        harness.get_by_label("Layer row Layer 1").click();
        harness.run();
        assert_eq!(harness.state().info.current, 0);
        harness.get_by_label("Layer 2 visible").click();
        harness.run();
        assert!(!harness.state().info.layers[1].visible);
        assert_eq!(last_step(&harness).as_deref(), Some("Layer settings"));

        // Solo and mute: view settings, not undo steps.
        let steps = undo_depth(&harness);
        harness.get_by_label("Layer 3 solo").click();
        harness.run();
        assert_eq!(shown(&harness), [2]);
        harness.get_by_label("Layer 3 mute").click();
        harness.run();
        assert!(shown(&harness).is_empty());
        harness.get_by_label("Layer 3 solo").click();
        harness.get_by_label("Layer 3 mute").click();
        harness.run();
        assert_eq!(shown(&harness), [0, 2]);
        assert_eq!(undo_depth(&harness), steps);

        // Double-click a name to rename it; Enter keeps the new name.
        harness.get_by_label("Layer row Layer 1").click();
        harness.step();
        harness.get_by_label("Layer row Layer 1").click();
        harness.run();
        assert_eq!(harness.state().renaming.as_ref().map(|r| r.0), Some(0));
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.event(Event::Text("Sky".into()));
        harness.run();
        harness.key_press(Key::Enter);
        harness.run();
        assert_eq!(layer_names(&harness)[0], "Sky");
        assert!(harness.state().renaming.is_none());
        assert_eq!(
            harness.state().info.selected,
            None,
            "Ctrl+A went to the name, not the canvas"
        );

        // Opacity and blend for the current layer: one step each.
        let steps = undo_depth(&harness);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "Opacity")
            .set_value_accesskit(50.0);
        harness.run();
        assert_eq!(harness.state().info.layers[0].opacity, 128);
        assert_eq!(undo_depth(&harness), steps + 1);
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Blend mode")
            .click();
        harness.run();
        harness.get_by_label("Multiply").click();
        harness.run();
        assert_eq!(harness.state().info.layers[0].blend, Blend::Multiply);
        assert_eq!(undo_depth(&harness), steps + 2);

        // Drag a row to the top of the stack.
        let from = harness.get_by_label("Layer row Sky").rect().center();
        let to = harness.get_by_label("Layer row Layer 3").rect().center();
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(from + vec2(0.0, -10.0));
        harness.run();
        harness.hover_at(to);
        harness.run();
        button(
            &mut harness,
            to,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(layer_names(&harness), ["Layer 2", "Layer 3", "Sky"]);
        assert_eq!(
            harness.state().info.current,
            2,
            "the moved layer stays current"
        );

        // Duplicate, merge down and delete.
        harness.get_by_label("Duplicate layer").click();
        harness.run();
        assert_eq!(layer_names(&harness).len(), 4);
        harness.get_by_label("Merge down").click();
        harness.run();
        assert_eq!(layer_names(&harness).len(), 3);
        harness.get_by_label("Delete layer").click();
        harness.run();
        assert_eq!(layer_names(&harness), ["Layer 2", "Layer 3"]);
        assert_eq!(harness.state().thumbnails_drawn(), 2);
    }

    #[test]
    fn the_layers_panel_groups_layers() {
        let (mut harness, _) = open("layer-groups");
        harness.run();
        harness.get_by_label("New layer").click();
        harness.run();
        harness.get_by_label("New group").click();
        harness.run();
        let groups = |h: &Harness<'static, App>| -> Vec<Option<u16>> {
            h.state().info.layers.iter().map(|l| l.group).collect()
        };
        assert_eq!(groups(&harness), [None, Some(0)]);
        assert_eq!(harness.state().info.groups[0].name, "Group 1");

        // The header's eye hides the group's layers.
        harness.get_by_label("Group 1 visible").click();
        harness.run();
        assert_eq!(shown(&harness), [0]);
        harness.get_by_label("Group 1 visible").click();
        harness.run();
        assert_eq!(shown(&harness), [0, 1]);

        // Drop a layer on the header to take it into the group.
        let from = harness.get_by_label("Layer row Layer 1").rect().center();
        let to = harness.get_by_label("Group row Group 1").rect().center();
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(from + vec2(0.0, -10.0));
        harness.run();
        harness.hover_at(to);
        harness.run();
        button(
            &mut harness,
            to,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(groups(&harness), [Some(0), Some(0)]);

        // Fold the group: its layers leave the panel but still show.
        harness.get_by_label("Group 1 fold").click();
        harness.run();
        assert!(harness.query_by_label("Layer row Layer 2").is_none());
        assert_eq!(shown(&harness).len(), 2);
        harness.get_by_label("Group 1 unfold").click();
        harness.run();
        assert!(harness.query_by_label("Layer row Layer 2").is_some());

        // Choose the group to set its opacity: one undo step.
        harness.get_by_label("Group row Group 1").click();
        harness.run();
        let steps = undo_depth(&harness);
        harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, "Group opacity")
            .set_value_accesskit(50.0);
        harness.run();
        assert_eq!(harness.state().info.groups[0].opacity, 128);
        assert_eq!(undo_depth(&harness), steps + 1);

        // Take a layer back out from the Layer menu's action.
        harness.get_by_label("Layer row Layer 2").click();
        harness.run();
        harness.get_by_label("Layer").click();
        harness.run_steps(4);
        harness.get_by_label("Take layer out of its group").click();
        harness.run_steps(4);
        assert_eq!(groups(&harness).iter().filter(|g| g.is_none()).count(), 1);
    }

    fn notice(harness: &Harness<'static, App>) -> Option<(String, bool)> {
        harness.state().notice.clone()
    }

    #[test]
    fn history_notices_and_the_info_and_preview_panels() {
        let (mut harness, _) = open("history");
        harness.run();
        drag(&mut harness, PointerButton::Primary, &[(1, 1), (5, 1)]);
        harness.state_mut().select(Tool::Line);
        drag(&mut harness, PointerButton::Primary, &[(1, 3), (6, 3)]);
        harness.state_mut().select(Tool::Fill);
        click(&mut harness, 10, 10, Modifiers::NONE);
        assert_eq!(undo_depth(&harness), 3);

        // The Edit menu names the steps; undo says what it undid.
        harness.get_by_label("Edit").click();
        harness.run();
        harness.get_by_label("Undo fill Ctrl+Z");
        harness.get_by_label("Redo Ctrl+Shift+Z");
        harness.key_press(Key::Escape);
        harness.run();
        ctrl(&mut harness, Key::Z);
        assert_eq!(notice(&harness), Some(("Undid fill".into(), true)));
        harness.get_by_label("Undid fill");
        harness.get_by_label("Edit").click();
        harness.run();
        harness.get_by_label("Redo fill Ctrl+Shift+Z");
        harness.key_press(Key::Escape);
        harness.run();

        // The history lists every step and jumps to any of them.
        harness.get_by_label("History tab").click();
        harness.run();
        harness.get_by_label("1  Stroke");
        harness.get_by_label("2  Line");
        harness.get_by_label("3  Fill");
        harness.get_by_label("Start").click();
        harness.run();
        assert_eq!(undo_depth(&harness), 0);
        assert_eq!(row(&harness, 1, 0..7), "0000000");
        assert_eq!(
            notice(&harness).unwrap().0,
            "Undid 2 steps, back to before stroke"
        );
        harness.get_by_label("2  Line").click();
        harness.run();
        assert_eq!(undo_depth(&harness), 2);
        assert_eq!(row(&harness, 3, 0..8), "01111110");
        assert_eq!(harness.state().info.redo_steps, ["Fill"]);

        // The info panel.
        harness.get_by_label("Info tab").click();
        harness.run();
        harness.get_by_label("32 × 32 pixels");
        harness.hover_at(at(&harness, 3, 3));
        harness.run();
        harness.get_by_label("x 3, y 3");
        harness.get_by_label("Layer 1 (1 of 1)");

        // Zoomed in, the preview outlines the view; clicking it moves the
        // view there.
        harness.state_mut().zoom = 64;
        harness.run();
        let preview = harness.get_by_label("Preview picture").rect();
        let before = harness.state().offset;
        harness.get_by_label("Preview picture").scroll_to_me();
        harness.run();
        harness.get_by_label("Preview picture").click();
        harness.run();
        assert_ne!(harness.state().offset, before);
        let (view, canvas) = (harness.state().view_rect, harness.state().canvas_rect);
        // The middle of the preview is the middle of the picture: the view
        // is centred on it now.
        let middle = canvas.min + canvas.size() / 2.0;
        assert!(
            (middle - view.center()).length() < 64.0,
            "{middle:?} {view:?} {preview:?}"
        );
    }

    #[test]
    fn keys_can_run_commands_and_the_keymap_file_reloads() {
        let (mut harness, _) = open("keys");
        harness.run();
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[0, 0]], "color": 2 }),
        );
        let file = temp_file("keys.txt");
        std::fs::write(
            &file,
            "F5 = run flip {\"direction\": \"horizontal\"}\nCtrl+Alt+K = undo\n",
        )
        .unwrap();
        harness.state_mut().keymap_file = Some(file.clone());

        // Settings opens with Ctrl+, and reloads the file.
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
        harness.run();
        harness.get_by_label("Reload keys").click();
        harness.run();
        assert_eq!(
            notice(&harness),
            Some(("Keys reloaded; 1 line skipped (see Settings)".into(), false))
        );
        harness.get_by_label_contains("line 2: \"Ctrl+Alt+K\"");

        harness.key_press(Key::F5);
        harness.run();
        assert_eq!(pixel(&harness, 31, 0), Some(2), "F5 flipped the picture");
        assert!(notice(&harness).unwrap().1);
        keymap::install(Keymap::default());
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn autosave_writes_a_copy_and_a_save_removes_it() {
        let (mut harness, _) = open("autosave");
        harness.run();
        let dir = std::env::temp_dir().join(format!("ochre-autosave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        harness.state_mut().recovery = Some(Recovery::with_id(dir.clone(), "me".into(), None));
        harness.state_mut().prefs.autosave_minutes = 1;
        harness.state_mut().last_autosave = Instant::now() - std::time::Duration::from_secs(61);

        click(&mut harness, 4, 4, Modifiers::NONE);
        harness.state().recovery.as_ref().unwrap().wait();
        assert!(dir.join("me.ochre").exists(), "a copy was written");
        // Not again until the interval passes, even after another edit.
        std::fs::remove_file(dir.join("me.ochre")).unwrap();
        click(&mut harness, 5, 4, Modifiers::NONE);
        harness.state().recovery.as_ref().unwrap().wait();
        assert!(!dir.join("me.ochre").exists());

        // A copy from a run that stopped is offered at the start.
        harness.state_mut().last_autosave = Instant::now() - std::time::Duration::from_secs(61);
        harness.run();
        harness.state().recovery.as_ref().unwrap().wait();
        let crashed = Recovery::with_id(dir.clone(), "crashed".into(), None);
        let doc = ochre_core::Document::new(7, 5, ochre_core::Palette::starter()).unwrap();
        crashed.write(doc, Some(dir.join("lantern.ochre")), "lantern.ochre".into());
        crashed.wait();
        let found = harness.state().recovery.as_ref().unwrap().found();
        assert_eq!(found.len(), 1);
        harness.state_mut().found = found;
        harness.run();
        harness.get_by_label("Restore unsaved work?");
        harness.get_by_label_contains("lantern.ochre, autosaved just now");
        harness.get_by_label("Restore").click();
        harness.run();
        assert_eq!(size(&harness), (7, 5));
        assert_eq!(harness.state().title, "lantern.ochre* - Ochre");
        assert!(
            !dir.join("crashed.ochre").exists(),
            "taken over as this window's"
        );
        // The unsaved document was left in its tab, with its own copy
        // written as it went behind; the restored one has a tab and copy
        // of its own.
        assert_eq!(harness.state().info.tabs.len(), 2);
        assert!(dir.join("me-1.ochre").exists());
        assert!(dir.join("me.ochre").exists());

        // Restoring into a window with nothing unsaved keeps the copy too.
        let again = Recovery::with_id(dir.clone(), "again".into(), None);
        let doc = ochre_core::Document::new(3, 2, ochre_core::Palette::starter()).unwrap();
        again.write(doc, None, "Untitled".into());
        again.wait();
        setup(
            &mut harness,
            "new_document",
            json!({ "width": 4, "height": 4 }),
        );
        assert!(!harness.state().info.unsaved);
        harness.state().recovery.as_ref().unwrap().wait();
        let found = harness.state().recovery.as_ref().unwrap().found();
        harness.state_mut().found = found;
        harness.run();
        harness.get_by_label("Restore").click();
        harness.run();
        assert_eq!(size(&harness), (3, 2));
        assert_eq!(
            harness.state().info.tabs.len(),
            2,
            "in place of the blank one"
        );
        assert!(
            dir.join("me-1.ochre").exists(),
            "the restored work stays safe"
        );

        // Saving removes the copy (here an agent saves it).
        setup(
            &mut harness,
            "save",
            json!({ "path": dir.join("lantern.ochre").display().to_string() }),
        );
        harness.run();
        assert!(dir.join("lantern.ochre").exists());
        assert!(
            !dir.join("me-1.ochre").exists(),
            "saved, so no copy is needed"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_reference_loads_moves_and_picks() {
        let (mut harness, _) = open("reference");
        // The Reference tab, so its buttons are in view.
        harness.state_mut().prefs.dock.info_tab = 2;
        harness.run();
        let png = temp_file("reference.png");
        let red = ochre_core::Image {
            width: 4,
            height: 4,
            rgba: [0xd0, 0x20, 0x20, 0xff].repeat(16),
        };
        std::fs::write(&png, ochre_core::render::encode_png(&red).unwrap()).unwrap();
        script(&mut harness, &[Some(&png)]);
        harness.get_by_label("Load reference image…").click();
        harness.run();
        let reference = || harness.state().info.reference.clone();
        let r = reference().expect("loaded");
        assert_eq!((r.x, r.y, r.scale, r.above), (0, 0, 100, false));
        let steps = undo_depth(&harness);

        // Over the drawing, from its section.
        harness.get_by_label("Over the drawing").click();
        harness.run();
        assert!(harness.state().info.reference.as_ref().unwrap().above);
        assert_eq!(undo_depth(&harness), steps + 1);

        // Moved with the mouse: one step on release.
        tap(&mut harness, "Move reference");
        assert!(harness.state().moving_reference);
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(1, 1), (3, 2), (4, 3)],
        );
        let r = harness.state().info.reference.clone().unwrap();
        assert_eq!((r.x, r.y), (3, 2));
        assert_eq!(undo_depth(&harness), steps + 2);
        assert_eq!(pixel(&harness, 1, 1), Some(0), "nothing was drawn");
        harness.get_by_label("Move reference").click();
        harness.run();

        // The picker takes the nearest palette colour when asked.
        harness.state_mut().settings.pick_reference = true;
        harness.state_mut().select(Tool::Picker);
        click(&mut harness, 4, 3, Modifiers::NONE);
        let primary = harness.state().primary;
        let hex = harness.state().info.palette[primary as usize].1.clone();
        assert_eq!(hex, "#c8382c", "the starter palette's red");

        // Removed, and back with undo.
        tap(&mut harness, "Remove");
        assert!(harness.state().info.reference.is_none());
        ctrl(&mut harness, Key::Z);
        assert!(harness.state().info.reference.is_some());
        let _ = std::fs::remove_file(png);
    }

    fn tile_link(harness: &Harness<'static, App>, slot: usize) -> Option<ochre_core::TileRef> {
        let state = link::lock(&harness.state().shared);
        let doc = state.session.document();
        doc.layers()[doc.current_layer()].slot(slot)
    }

    #[test]
    fn tiles_are_made_stamped_shifted_and_drawn_in_the_window() {
        let (mut harness, _) = open("tiles");
        harness.state_mut().prefs.dock.tiles_tab = 0;
        // A tall preview, for the seamless 3×3 under it.
        harness.state_mut().prefs.dock.heights[0] = 420.0;
        harness.run();
        // A plain document has no tile tools.
        assert!(harness.query_by_label("Tile stamp").is_none());

        // A tiled document from the New dialog.
        ctrl(&mut harness, Key::N);
        harness.state_mut().form = Some(Form::New {
            width: 32,
            height: 32,
            preset: 0,
            tiled: true,
            tile_width: 8,
            tile_height: 8,
            across: 4,
            down: 2,
            frames: None,
        });
        harness.run_steps(2);
        harness.get_by_label("4 × 2 tiles of 8 × 8: 32 × 16 pixels");
        harness.get_by_label("Create").click();
        harness.run_steps(4);
        assert_eq!(size(&harness), (32, 16));
        harness.get_by_label("Tile stamp");
        harness.get_by_label_contains("No tiles yet.");

        // T adds the slot under the pointer, and chooses its tile.
        setup(
            &mut harness,
            "pixels",
            json!({ "points": [[1, 1]], "color": 1 }),
        );
        let pos = at(&harness, 1, 1);
        harness.hover_at(pos);
        harness.run();
        harness.get_by_label_contains("slot at column 1, row 1 (slot 0): free pixels");
        key(&mut harness, Modifiers::NONE, Key::T);
        assert_eq!(tile_link(&harness, 0).map(|r| r.tile), Some(0));
        assert_eq!(harness.state().tiles.chosen, Some(0));
        harness.get_by_label("Tile 0");
        harness.get_by_label_contains("slot at column 1, row 1 (slot 0): tile 0, as drawn");

        // The stamp, turned a quarter turn, dragged over two slots: one
        // undo step.
        key(&mut harness, Modifiers::NONE, Key::S);
        assert_eq!(harness.state().tool, Tool::Stamp);
        key(&mut harness, Modifiers::SHIFT, Key::R);
        assert_eq!(
            harness.state().tiles.orient,
            ochre_core::Orient::new(1, false)
        );
        harness.get_by_label("Tile 0, turned 90°");
        let depth = undo_depth(&harness);
        drag(&mut harness, PointerButton::Primary, &[(9, 1), (17, 1)]);
        assert_eq!(undo_depth(&harness), depth + 1);
        // (1, 1) turned clockwise in an 8 × 8 tile lands on (6, 1).
        assert_eq!(pixel(&harness, 8 + 6, 1), Some(1));
        assert_eq!(pixel(&harness, 16 + 6, 1), Some(1));
        assert_eq!(tile_link(&harness, 2).map(|r| r.orient.turns()), Some(1));
        // Shift+R turned the stamp, not the picture.
        assert_eq!(pixel(&harness, 1, 1), Some(1));

        // Right-click picks a tile up, turned as it is there.
        key(&mut harness, Modifiers::SHIFT, Key::H);
        let pos = at(&harness, 1, 1);
        harness.hover_at(pos);
        harness.run();
        button(
            &mut harness,
            pos,
            PointerButton::Secondary,
            true,
            Modifiers::NONE,
        );
        button(
            &mut harness,
            pos,
            PointerButton::Secondary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(harness.state().tiles.orient, ochre_core::Orient::IDENTITY);

        // Drawing on one copy changes the others while the stroke goes on.
        key(&mut harness, Modifiers::NONE, Key::B);
        let from = at(&harness, 3, 3);
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        // (3, 3) turned clockwise lands on (4, 3) in the turned copies.
        assert_eq!(pixel(&harness, 16 + 4, 3), Some(1), "live, before release");
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );

        // The offset tool shifts the tile round; every copy follows.
        key(&mut harness, Modifiers::NONE, Key::O);
        assert_eq!(harness.state().tool, Tool::TileOffset);
        let depth = undo_depth(&harness);
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(2, 2), (3, 2), (4, 2)],
        );
        assert_eq!(undo_depth(&harness), depth + 1, "one drag, one step");
        assert_eq!(pixel(&harness, 3, 1), Some(1));
        assert_eq!(pixel(&harness, 1, 1), Some(0));
        assert_eq!(
            pixel(&harness, 8 + 6, 3),
            Some(1),
            "the turned copy follows"
        );
        ctrl(&mut harness, Key::Z);
        assert_eq!(pixel(&harness, 1, 1), Some(1));

        // Keep in tile: a stroke stops at the edge of the tile it began in.
        key(&mut harness, Modifiers::NONE, Key::B);
        harness.get_by_label("Keep in tile").click();
        harness.run();
        drag(&mut harness, PointerButton::Primary, &[(6, 10), (10, 10)]);
        assert_eq!(row(&harness, 10, 5..11), "011000");

        // Add slot, then a click on the canvas adds that slot.
        harness.get_by_label("Add slot").click();
        harness.run();
        click(&mut harness, 6, 10, Modifiers::NONE);
        assert_eq!(tile_link(&harness, 4).map(|r| r.tile), Some(1));
        assert!(!harness.state().tiles.adding);

        // The edit mode from the options bar.
        harness.get_by_label("Tile edit mode").click();
        harness.run();
        harness.get_by_label("Always new").click();
        harness.run();
        assert_eq!(
            link::lock(&harness.state().shared).session.tile_mode(),
            ochre_core::TileMode::New
        );

        // Tidy: merge, and the seamless preview.
        tap(&mut harness, "Seamless 3×3");
        assert!(harness.state().prefs.seamless);
        harness.get_by_label("Seamless preview");
        harness.state_mut().prefs.tile_numbers = true;
        harness.run();
    }

    #[test]
    fn the_tile_grid_dialog_cuts_a_picture_into_tiles_and_back() {
        let (mut harness, _) = open("tile-grid");
        harness.run();
        let ctx = harness.ctx.clone();
        harness.state_mut().act(Action::TileGrid, None, &ctx);
        harness.run();
        harness.get_by_label("Tile grid");
        harness.state_mut().form = Some(Form::TileGrid {
            tiled: true,
            width: 5,
            height: 5,
        });
        harness.run_steps(2);
        harness.get_by_label("32 × 32 is not a whole number of these tiles");
        harness.state_mut().form = Some(Form::TileGrid {
            tiled: true,
            width: 8,
            height: 16,
        });
        harness.run_steps(2);
        harness.get_by_label("Apply").click();
        harness.run_steps(4);
        let grid = harness.state().info.tiles.grid.unwrap();
        assert_eq!((grid.tile_width, grid.tile_height), (8, 16));

        key(&mut harness, Modifiers::NONE, Key::O);
        assert_eq!(harness.state().tool, Tool::TileOffset);
        harness.state_mut().form = Some(Form::TileGrid {
            tiled: false,
            width: 8,
            height: 16,
        });
        harness.run_steps(2);
        harness.get_by_label("Apply").click();
        harness.run_steps(4);
        assert!(harness.state().info.tiles.grid.is_none());
        assert_eq!(
            harness.state().tool,
            Tool::Pen,
            "tile tools go with the grid"
        );
    }

    #[test]
    fn mirrored_drawing_and_moving_the_axes() {
        let (mut harness, _) = open("symmetry");
        harness.run();
        harness.get_by_label("Mirror: off").click();
        harness.run();
        harness.get_by_label("Left and right").click();
        harness.run();
        assert!(harness.state().info.symmetry.left_right);
        harness.get_by_label("Mirror: 1 axis");

        // The copy shows while the stroke goes on.
        let from = at(&harness, 1, 1);
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        assert_eq!(pixel(&harness, 30, 1), Some(1), "live, before release");
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        ctrl(&mut harness, Key::Z);
        assert_eq!(pixel(&harness, 30, 1), Some(0), "one undo takes both");

        // Drag the axes to the middle of pixel 8, then draw beside it.
        harness.get_by_label("Mirror: 1 axis").click();
        harness.run();
        harness.get_by_label("Move the axes with the mouse").click();
        harness.run();
        assert!(harness.state().moving_axes);
        drag(&mut harness, PointerButton::Primary, &[(20, 20), (8, 8)]);
        assert_eq!(harness.state().info.symmetry.centre, Some((17, 17)));
        assert_eq!(
            pixel(&harness, 8, 8),
            Some(0),
            "moving the axes draws nothing"
        );
        harness.state_mut().moving_axes = false;
        click(&mut harness, 6, 3, Modifiers::NONE);
        assert_eq!(pixel(&harness, 10, 3), Some(1));

        // Back to the middle, and a diagonal too: eight copies.
        harness.get_by_label("Mirror: 1 axis").click();
        harness.run();
        harness.get_by_label("Put the axes in the middle").click();
        harness.run();
        assert_eq!(harness.state().info.symmetry.centre, None);
        harness.get_by_label("Mirror: 1 axis").click();
        harness.run();
        harness.get_by_label("Diagonal, down to the right").click();
        harness.run();
        click(&mut harness, 2, 5, Modifiers::NONE);
        for (x, y) in [
            (2, 5),
            (29, 5),
            (5, 2),
            (26, 2),
            (2, 26),
            (29, 26),
            (5, 29),
            (26, 29),
        ] {
            assert_eq!(pixel(&harness, x, y), Some(1), "({x}, {y})");
        }
    }

    #[test]
    fn animations_are_added_stepped_played_edited_and_exported() {
        let (mut harness, _) = open("animation");
        harness.state_mut().prefs.dock.timeline = true;
        setup(
            &mut harness,
            "new_document",
            json!({ "width": 32, "height": 8, "tile_width": 8, "tile_height": 8 }),
        );
        for k in 0..3 {
            setup(
                &mut harness,
                "rect",
                json!({ "x": k * 8, "y": 0, "width": 8, "height": 8, "color": k + 1, "filled": true }),
            );
        }
        let animations = |h: &Harness<'static, App>| {
            link::lock(&h.state().shared)
                .session
                .document()
                .animations()
                .to_vec()
        };
        harness.get_by_label_contains("No animations yet.");

        // Add, then drag across three slots.
        harness.get_by_label("Add animation").click();
        harness.run();
        assert!(harness.state().anim.adding);
        let depth = undo_depth(&harness);
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(1, 1), (9, 2), (17, 3)],
        );
        let a = animations(&harness);
        assert_eq!(
            (a[0].name.as_str(), a[0].start, a[0].len()),
            ("Animation 1", 0, 3)
        );
        assert_eq!(undo_depth(&harness), depth + 1);
        assert!(!harness.state().anim.adding);
        assert_eq!(pixel(&harness, 1, 1), Some(1), "dragging drew nothing");
        harness.get_by_label_contains("Frame 1 of 3, 100 ms");

        // , and . step round; Enter plays and pauses.
        key(&mut harness, Modifiers::NONE, Key::Period);
        assert_eq!(harness.state().anim.frame, 1);
        key(&mut harness, Modifiers::NONE, Key::Comma);
        key(&mut harness, Modifiers::NONE, Key::Comma);
        assert_eq!(harness.state().anim.frame, 2);
        harness.get_by_label_contains("Frame 3 of 3");
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.state().anim.playing);
        harness.get_by_label("Pause");
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(!harness.state().anim.playing);

        // Timing and direction through the panel's commands.
        harness.get_by_label("Direction");
        tap(&mut harness, "All frames");
        // Duplicate the last frame into the empty slot after it.
        let frame = harness.state().anim.frame;
        tap(&mut harness, "Duplicate frame");
        assert_eq!(animations(&harness)[0].len(), 4);
        assert_eq!(harness.state().anim.frame, frame + 1);
        assert_eq!(pixel(&harness, 25, 1), pixel(&harness, 17, 1));
        tap(&mut harness, "Delete frame");
        assert_eq!(animations(&harness)[0].len(), 3);
        // The strip: a click goes to a frame.
        tap(&mut harness, "Go to frame 2 (100 ms)");
        assert_eq!(harness.state().anim.frame, 1);

        // Paste frame with nothing copied changes nothing and says so;
        // after Copy frame it pastes over another frame as one step.
        let depth = undo_depth(&harness);
        tap(&mut harness, "Paste frame");
        assert_eq!(undo_depth(&harness), depth);
        assert!(
            harness
                .state()
                .notice
                .as_ref()
                .is_some_and(|n| n.0.contains("nothing to paste")),
            "{:?}",
            harness.state().notice
        );
        tap(&mut harness, "Copy frame");
        tap(&mut harness, "Go to frame 3 (100 ms)");
        tap(&mut harness, "Paste frame");
        assert_eq!(pixel(&harness, 17, 1), Some(2));
        assert_eq!(undo_depth(&harness), depth + 1);
        assert_eq!(harness.state().anim.frame, 2);
        key(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(pixel(&harness, 17, 1), Some(3));
        tap(&mut harness, "Go to frame 2 (100 ms)");

        // Frame view: the frame fills the view and drawing keeps to it.
        let zoom = harness.state().zoom;
        tap(&mut harness, "Frame view");
        assert!(harness.state().anim.frame_view);
        assert!(harness.state().zoom > zoom);
        key(&mut harness, Modifiers::NONE, Key::B);
        let frame = harness.state().anim.frame;
        let x = frame as i32 * 8;
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(x - 2, 4), (x + 2, 4)],
        );
        assert_eq!(
            pixel(&harness, x - 2, 4),
            Some(frame as u8),
            "outside: untouched"
        );
        drag(
            &mut harness,
            PointerButton::Primary,
            &[(x + 2, 4), (x - 2, 4)],
        );
        assert_eq!(pixel(&harness, x + 2, 4), Some(harness.state().primary));
        assert_eq!(
            pixel(&harness, x - 1, 4),
            Some(frame as u8),
            "a stroke into the next frame stops at its edge"
        );
        // Stepping keeps the zoom, and the next frame takes this one's place.
        let (zoom, offset) = (harness.state().zoom, harness.state().offset);
        let place = harness.state().canvas_rect.min + vec2(x as f32, 0.0) * zoom as f32;
        key(&mut harness, Modifiers::NONE, Key::Period);
        assert_eq!(harness.state().anim.frame, frame + 1);
        assert_eq!(harness.state().zoom, zoom);
        assert_ne!(harness.state().offset, offset);
        let moved = harness.state().canvas_rect.min + vec2((x + 8) as f32, 0.0) * zoom as f32;
        assert!((moved - place).length() < 1.0, "{moved:?} vs {place:?}");
        // Playing runs on the canvas; drawing pauses it, on the frame shown.
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.state().anim.playing);
        let x = harness.state().anim.frame as i32 * 8;
        drag(&mut harness, PointerButton::Primary, &[(x + 4, 6)]);
        assert!(!harness.state().anim.playing);
        tap(&mut harness, "Previous");
        assert!(harness.state().prefs.onion_previous);
        // Over the frame by default: one ghost, of what differs.
        let ghosts =
            |h: &Harness<'static, App>| h.state().anim.onion.as_ref().map(|(_, g)| g.len());
        assert!(harness.state().prefs.onion_over);
        assert_eq!(ghosts(&harness), Some(1));
        harness.state_mut().prefs.onion_next = true;
        harness.run();
        assert_eq!(ghosts(&harness), Some(2));
        harness.state_mut().prefs.onion_frames = 2;
        harness.run();
        assert_eq!(
            ghosts(&harness),
            Some(2),
            "three frames: two each way still shows each other frame once"
        );
        harness.get_by_label("Onion…").click();
        harness.run();
        harness.get_by_label("Under the frame").click();
        harness.run();
        assert!(!harness.state().prefs.onion_over);
        assert_eq!(
            ghosts(&harness),
            None,
            "under draws straight from the canvas"
        );
        harness.key_press(Key::Escape);
        harness.run();
        harness.state_mut().prefs.onion_over = true;
        harness.state_mut().prefs.onion_frames = 1;
        harness.state_mut().prefs.onion_next = false;
        harness.run();
        tap(&mut harness, "Sheet view");
        assert!(!harness.state().anim.frame_view);

        // Add frame: into the empty slot, then the canvas grows a tile.
        tap(&mut harness, "Add frame");
        assert_eq!(animations(&harness)[0].len(), 4);
        assert_eq!(size(&harness), (32, 8));
        tap(&mut harness, "Add frame");
        assert_eq!(animations(&harness)[0].len(), 5);
        assert_eq!(size(&harness), (40, 8), "a tile wider");
        assert_eq!(harness.state().anim.frame, 4);
        harness.get_by_label_contains("Frame 5 of 5");

        // An agent's rename shows; the window follows it.
        setup(
            &mut harness,
            "set_animation",
            json!({ "name": "Animation 1", "rename": "walk" }),
        );
        assert_eq!(
            harness.state().animation().map(|a| a.name.as_str()),
            Some("walk")
        );

        // Export a GIF from the File menu's dialog, then repeat it.
        let gif = temp_file("walk.gif");
        let _ = std::fs::remove_file(&gif);
        ctrl_shift(&mut harness, Key::G);
        harness.get_by_label("Export animation");
        script(&mut harness, &[Some(&gif)]);
        harness.get_by_label("Animated GIF").click();
        harness.run();
        harness.get_by_label("Export…").click();
        harness.run_steps(4);
        assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));
        std::fs::remove_file(&gif).unwrap();
        ctrl_shift(&mut harness, Key::X);
        assert!(gif.exists(), "Repeat export writes the GIF again");
        std::fs::remove_file(&gif).unwrap();
    }

    #[test]
    fn a_new_animated_sprite_opens_in_frame_view() {
        let (mut harness, _) = open("sprite");
        ctrl(&mut harness, Key::N);
        harness.run();
        tap(&mut harness, "Animated sprite");
        harness.get_by_label("4 frames of 16 × 16, side by side: 64 × 16 pixels");
        harness.get_by_label("Create").click();
        harness.run_steps(4);
        assert_eq!(size(&harness), (64, 16));
        let state = harness.state();
        assert!(state.anim.frame_view, "it opens in frame view");
        assert_eq!(state.anim.frame, 0);
        assert_eq!(state.animation().map(|a| a.len()), Some(4));
        harness.get_by_label_contains("Frame 1 of 4");
    }

    #[test]
    fn pictures_and_gifs_import_as_tiles_and_animations() {
        let (mut harness, _) = open("import");
        let tiles = |h: &Harness<'static, App>| {
            link::lock(&h.state().shared)
                .session
                .document()
                .tiles()
                .len()
        };
        // Two 2x2 tiles, the second the first mirrored.
        let (r, c) = ([200, 40, 40, 255], [0, 0, 0, 0]);
        let rows = [[r, c, c, r], [c, c, c, c]];
        let png = temp_file("mock-up.png");
        let image = ochre_core::Image {
            width: 4,
            height: 2,
            rgba: rows.iter().flatten().flatten().copied().collect(),
        };
        std::fs::write(&png, render::encode_png(&image).unwrap()).unwrap();
        harness.state_mut().form = Some(Form::ImportTiles {
            tile_width: 2,
            tile_height: 2,
            current: false,
        });
        harness.run();
        harness.get_by_label("Import picture as tiles");
        script(&mut harness, &[Some(&png)]);
        harness.get_by_label("Choose picture…").click();
        harness.run_steps(4);
        assert_eq!(size(&harness), (4, 2));
        // ".r/.." is "r./.." mirrored, or turned a quarter: either way one
        // tile, linked turned.
        assert_eq!(tiles(&harness), 1, "the copy links to the first");
        assert_ne!(
            tile_link(&harness, 1).unwrap().orient,
            ochre_core::Orient::IDENTITY
        );

        // The tiles go out for Tiled and as a picture, from the File menu.
        let tmx = temp_file("level.tmx");
        script(&mut harness, &[Some(&tmx)]);
        harness.get_by_label("File").click();
        harness.run();
        harness.get_by_label("Export for Tiled…").click();
        harness.run_steps(4);
        // Tile 0 (gid 1), then tile 0 again with flip flags set.
        let map = std::fs::read_to_string(&tmx).unwrap();
        let row = map.lines().find(|l| l.starts_with("1,")).expect("a row");
        let second: u32 = row
            .trim_end_matches(',')
            .split(',')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(second & 0x1FFF_FFFF, 1, "{map}");
        assert_ne!(second, 1, "turned or mirrored: {map}");
        assert!(tmx.with_extension("tsx").exists());
        let picture = temp_file("tiles.png");
        script(&mut harness, &[Some(&picture)]);
        let ctx = harness.ctx.clone();
        harness.state_mut().act(Action::ExportTileset, None, &ctx);
        harness.run_steps(4);
        assert!(picture.exists());

        // A GIF opens as an animation.
        let gif = temp_file("blink.gif");
        let blank = ochre_core::Image {
            rgba: vec![0; 32],
            ..image.clone()
        };
        let bytes = ochre_core::encode_gif(&[&image, &blank], &[100, 200]).unwrap();
        std::fs::write(&gif, bytes).unwrap();
        script(&mut harness, &[Some(&gif)]);
        ctrl(&mut harness, Key::O);
        harness.run_steps(4);
        assert_eq!(size(&harness), (8, 2));
        let stem = gif.file_stem().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            harness
                .state()
                .animation()
                .map(|a| (a.name.clone(), a.len())),
            Some((stem, 2)),
            "named after the file"
        );
        harness.get_by_label_contains("Frame 1 of 2, 100 ms");
    }

    #[test]
    fn terrain_sets_are_generated_edited_and_painted_in_the_window() {
        let (mut harness, _) = open("terrain");
        harness.state_mut().prefs.dock.tiles_tab = 1;
        let terrains = |h: &Harness<'static, App>| {
            link::lock(&h.state().shared)
                .session
                .document()
                .terrain_sets()
                .to_vec()
        };
        // 24 × 32 in 4 × 4 tiles; the six dual-grid pieces in row 0, in
        // colour 1 where the terrain is.
        setup(
            &mut harness,
            "new_document",
            json!({"width": 24, "height": 32}),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({"tile_width": 4, "tile_height": 4}),
        );
        for (c, mask) in [0u8, 4, 12, 5, 14, 15].into_iter().enumerate() {
            let mut points = Vec::new();
            for (bit, (x0, y0)) in [(1, (0, 0)), (2, (2, 0)), (4, (2, 2)), (8, (0, 2))] {
                if mask & bit != 0 {
                    for y in y0..y0 + 2 {
                        for x in x0..x0 + 2 {
                            points.push([c as i32 * 4 + x, y]);
                        }
                    }
                }
            }
            if !points.is_empty() {
                setup(
                    &mut harness,
                    "pixels",
                    json!({"points": points, "color": 1}),
                );
            }
        }
        harness.get_by_label_contains("No terrain sets yet.");

        // Generate, from the panel's dialog.
        harness.get_by_label("Generate…").click();
        harness.run();
        harness.get_by_label("Generate terrain");
        harness.state_mut().form = Some(Form::GenerateTerrain {
            name: "grass".into(),
            layout: 0,
            terrain: "grass".into(),
            background: "dirt".into(),
            column: 0,
            row: 0,
            lay_out: true,
            place_column: 0,
            place_row: 1,
            extend: false,
        });
        harness.run();
        harness.get_by_label("Generate").click();
        harness.run_steps(3);
        let sets = terrains(&harness);
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].tiles.len(), 16);
        harness.get_by_label("2 grass");
        harness.get_by_label_contains("Corners, 16 tiles.");

        // Dirt below, then the brush (K) paints grass at one corner: its
        // four quarters, one undo step.
        let dirt: Vec<[i32; 2]> = (0..=6)
            .flat_map(|c| (5..=8).map(move |r| [c * 4, r * 4]))
            .collect();
        setup(
            &mut harness,
            "paint_terrain",
            json!({"set": "grass", "terrain": 1, "points": dirt}),
        );
        key(&mut harness, Modifiers::NONE, Key::K);
        assert_eq!(harness.state().tool, Tool::Terrain);
        let depth = undo_depth(&harness);
        // While held, the brush shows the four tiles it will place,
        // and nothing has changed yet.
        let corner = at(&harness, 8, 24);
        harness.hover_at(corner);
        harness.run();
        button(
            &mut harness,
            corner,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.run();
        let preview: Vec<usize> = harness
            .state()
            .terrain
            .preview
            .iter()
            .map(|&(s, _)| s)
            .collect();
        assert_eq!(preview.len(), 4, "{preview:?}");
        assert_eq!(undo_depth(&harness), depth);
        assert_eq!(pixel(&harness, 6, 22), Some(0));
        button(
            &mut harness,
            corner,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        harness.run();
        assert!(
            harness.state().terrain.preview.is_empty(),
            "gone once let go"
        );
        assert_eq!(undo_depth(&harness), depth + 1);
        // The same again by the helper: undo, then drag.
        setup(&mut harness, "undo", json!({}));
        drag(&mut harness, PointerButton::Primary, &[(8, 24)]);
        harness.run();
        assert_eq!(undo_depth(&harness), depth + 1);
        for (x, y) in [(6, 22), (9, 25), (7, 24)] {
            assert_eq!(pixel(&harness, x, y), Some(1), "({x}, {y})");
        }
        assert_eq!(pixel(&harness, 5, 22), Some(0));
        // The right button paints dirt back.
        drag(&mut harness, PointerButton::Secondary, &[(8, 24)]);
        harness.run();
        assert_eq!(pixel(&harness, 6, 22), Some(0));

        // The chosen tile's terrain, place by place.
        harness.state_mut().tiles.chosen = Some(0);
        harness.run();
        harness.get_by_label("Tile 0 in \"grass\"");
        tap(&mut harness, "top left terrain");
        harness.run_steps(2);
        assert_eq!(terrains(&harness)[0].tiles[&0][7], 2);

        // A new set from its dialog, chosen at once; then deleted.
        harness.get_by_label("New set…").click();
        harness.run();
        harness.state_mut().form = Some(Form::AddTerrainSet {
            name: "cliffs".into(),
            kind: 1,
            terrains: "low, high".into(),
        });
        harness.run();
        harness.get_by_label("Make set").click();
        harness.run_steps(3);
        assert_eq!(terrains(&harness).len(), 2);
        assert_eq!(terrains(&harness)[1].kind.name(), "mixed");
        assert_eq!(harness.state().terrain.set, 1);
        harness.get_by_label("2 high");
        harness.get_by_label("Delete set").click();
        harness.run_steps(2);
        assert_eq!(terrains(&harness).len(), 1);
    }

    /// Where tile pixel (x, y) is in the tile editor's middle copy; past
    /// the tile's size it lands in the copies round it.
    fn editor_at(harness: &Harness<'static, App>, x: i32, y: i32) -> Pos2 {
        let (centre, scale) = harness
            .state()
            .tiles
            .editor_view
            .expect("the editor is open");
        centre.min + vec2(x as f32 + 0.5, y as f32 + 0.5) * scale
    }

    /// Presses at the first tile editor point, moves through the rest and
    /// lets go at the last.
    fn editor_drag(harness: &mut Harness<'static, App>, points: &[(i32, i32)]) {
        let first = editor_at(harness, points[0].0, points[0].1);
        harness.hover_at(first);
        harness.run();
        button(
            harness,
            first,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        let mut last = first;
        for &(x, y) in &points[1..] {
            last = editor_at(harness, x, y);
            harness.hover_at(last);
            harness.run();
        }
        button(
            harness,
            last,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
    }

    fn tile_pixel(harness: &Harness<'static, App>, tile: usize, x: usize, y: usize) -> u8 {
        let state = link::lock(&harness.state().shared);
        let doc = state.session.document();
        let w = doc.grid().expect("tiled").tile_width as usize;
        doc.tiles()[tile][y * w + x]
    }

    fn tile_count(harness: &Harness<'static, App>) -> usize {
        link::lock(&harness.state().shared)
            .session
            .document()
            .tiles()
            .len()
    }

    #[test]
    fn the_tiles_panel_makes_draws_copies_moves_and_clears_tiles() {
        let (mut harness, _) = open("tile-panel");
        harness.state_mut().prefs.dock.tiles_tab = 0;
        harness.state_mut().prefs.dock.heights[2] = 300.0;
        setup(
            &mut harness,
            "new_document",
            json!({"width": 32, "height": 8}),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({"tile_width": 8, "tile_height": 8}),
        );
        setup(
            &mut harness,
            "pixels",
            json!({"points": [[0, 0]], "color": 1}),
        );
        setup(&mut harness, "add_tile", json!({"x": 0, "y": 0}));
        harness.run();
        harness.get_by_label("1 tile");

        // New tile: empty and unused, chosen, and open to draw on.
        tap(&mut harness, "New tile");
        assert_eq!(tile_count(&harness), 2);
        assert_eq!(harness.state().tiles.chosen, Some(1));
        assert_eq!(harness.state().tiles.editing, Some(1));
        harness.get_by_label("2 tiles, 1 unused");
        harness.get_by_label("Tile 1, large");

        // A click in the editor draws on the tile: one undo step.
        harness.state_mut().primary = 2;
        harness.run();
        let depth = undo_depth(&harness);
        editor_drag(&mut harness, &[(2, 3)]);
        assert_eq!(tile_pixel(&harness, 1, 2, 3), 2);
        assert_eq!(undo_depth(&harness), depth + 1);

        // A stroke over the tile's right edge carries on at its left edge.
        editor_drag(&mut harness, &[(7, 0), (8, 0), (9, 0)]);
        for x in [7, 0, 1] {
            assert_eq!(tile_pixel(&harness, 1, x, 0), 2, "x {x}");
        }
        assert_eq!(undo_depth(&harness), depth + 2);

        // Fill stays inside the tile and its colour; the picker picks.
        tap(&mut harness, "Tile fill");
        harness.state_mut().primary = 3;
        harness.run();
        editor_drag(&mut harness, &[(5, 5)]);
        assert_eq!(tile_pixel(&harness, 1, 5, 5), 3);
        assert_eq!(tile_pixel(&harness, 1, 2, 3), 2);
        tap(&mut harness, "Tile picker");
        editor_drag(&mut harness, &[(2, 3)]);
        assert_eq!(harness.state().primary, 2);
        tap(&mut harness, "Previous tile");
        assert_eq!(harness.state().tiles.editing, Some(0));
        harness.state_mut().tiles.editing = None;
        harness.run();

        // Duplicate: a copy just after the chosen tile, chosen.
        tap(&mut harness, "Duplicate tile");
        assert_eq!(tile_count(&harness), 3);
        assert_eq!(harness.state().tiles.chosen, Some(1));
        assert_eq!(tile_pixel(&harness, 1, 0, 0), 1);
        assert_eq!(tile_pixel(&harness, 2, 2, 3), 2, "the drawn tile moved up");

        // Dragging tile 0 onto tile 2 moves it there; the slot keeps its
        // picture and the stamp's choice follows.
        let from = harness.get_by_label("Tile 0").rect().center();
        let to = harness.get_by_label("Tile 2").rect().center();
        harness.hover_at(from);
        harness.run();
        button(
            &mut harness,
            from,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(from.lerp(to, 0.5));
        harness.run();
        harness.hover_at(to);
        harness.run();
        button(
            &mut harness,
            to,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(tile_link(&harness, 0).map(|r| r.tile), Some(2));
        assert_eq!(tile_pixel(&harness, 2, 0, 0), 1);
        assert_eq!(harness.state().tiles.chosen, Some(0), "the copy is now 0");

        // The clear stamp empties a slot: its pixels and its link.
        tap(&mut harness, "Clear stamp");
        assert!(harness.state().tiles.clear);
        assert_eq!(harness.state().tool, Tool::Stamp);
        click(&mut harness, 1, 1, Modifiers::NONE);
        assert_eq!(tile_link(&harness, 0), None);
        assert_eq!(pixel(&harness, 0, 0), Some(0));
        harness.get_by_label("3 tiles, 3 unused");

        // Choosing a tile goes back to stamping it.
        tap(&mut harness, "Tile 2");
        assert_eq!(harness.state().tiles.chosen, Some(2));
        assert!(!harness.state().tiles.clear);

        // Larger thumbnails, and one column of them.
        tap(&mut harness, "Larger tiles");
        assert_eq!(harness.state().prefs.tile_thumbnail, 48);
        harness.state_mut().prefs.tile_columns = 1;
        harness.run();
        let (a, b) = (
            harness.get_by_label("Tile 0").rect(),
            harness.get_by_label("Tile 1").rect(),
        );
        assert!(b.min.y > a.max.y, "one column: {a:?} then {b:?}");
        assert_eq!(a.width(), 48.0 + 4.0);
    }

    /// A point on pixel edges on screen: (2, 2) is the top-left corner of
    /// pixel (2, 2).
    fn edge(harness: &Harness<'static, App>, x: f32, y: f32) -> Pos2 {
        let app = harness.state();
        let scale = app.canvas_rect.width() / app.size[0] as f32;
        app.canvas_rect.min + vec2(x, y) * scale
    }

    /// Presses at screen point `from`, moves through `to` and lets go.
    fn drag_screen(harness: &mut Harness<'static, App>, from: Pos2, to: &[Pos2]) {
        harness.hover_at(from);
        harness.run();
        button(harness, from, PointerButton::Primary, true, Modifiers::NONE);
        for &p in to {
            harness.hover_at(p);
            harness.run();
        }
        let last = *to.last().unwrap_or(&from);
        button(
            harness,
            last,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
    }

    #[test]
    fn free_transform_scales_turns_and_puts_back() {
        let (mut harness, _) = open("free");
        setup(
            &mut harness,
            "new_document",
            json!({"width": 16, "height": 16}),
        );
        setup(
            &mut harness,
            "rect",
            json!({"x": 4, "y": 4, "width": 2, "height": 2, "color": 1, "filled": true}),
        );
        setup(
            &mut harness,
            "pixels",
            json!({"points": [[5, 5]], "color": 2}),
        );
        setup(
            &mut harness,
            "select_rect",
            json!({"x": 4, "y": 4, "width": 2, "height": 2}),
        );
        harness.run();
        let before = (0..16).map(|y| row(&harness, y, 0..16)).collect::<Vec<_>>();

        // Ctrl+T shows the box and its numbers.
        ctrl(&mut harness, Key::T);
        assert!(harness.state().free.is_some());
        harness.get_by_label("Transform width");
        harness.get_by_label("Transform angle");

        // The bottom-right handle dragged two pixels out: twice the size,
        // the top-left corner staying put.
        let depth = undo_depth(&harness);
        let from = edge(&harness, 6.0, 6.0);
        let to = edge(&harness, 8.0, 8.0);
        let mid = edge(&harness, 7.0, 7.0);
        drag_screen(&mut harness, from, &[mid, to]);
        let t = harness.state().free.expect("still showing").t;
        assert!(
            (t.scale_x - 2.0).abs() < 0.01 && (t.scale_y - 2.0).abs() < 0.01,
            "{t:?}"
        );
        assert_eq!(row(&harness, 4, 3..9), "011110");
        assert_eq!(row(&harness, 7, 3..9), "011220");
        // Dragging inside moves it.
        let (a, b) = (edge(&harness, 5.5, 5.5), edge(&harness, 6.5, 5.5));
        drag_screen(&mut harness, a, &[b]);
        assert_eq!(row(&harness, 4, 3..10), "0011110");
        // Enter applies it as one undo step, and the box goes.
        key(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.state().free.is_none());
        assert_eq!(undo_depth(&harness), depth + 1);
        assert_eq!(row(&harness, 7, 3..10), "0011220");

        // Turning: drag round outside the box, then Esc puts it back.
        ctrl(&mut harness, Key::Z);
        assert_eq!(
            (0..16).map(|y| row(&harness, y, 0..16)).collect::<Vec<_>>(),
            before
        );
        ctrl(&mut harness, Key::T);
        let right = edge(&harness, 12.0, 5.0);
        let below = edge(&harness, 5.0, 12.0);
        let half = right.lerp(below, 0.5);
        drag_screen(&mut harness, right, &[half, below]);
        let t = harness.state().free.expect("still showing").t;
        assert!((t.angle - 90.0).abs() < 1.0, "{t:?}");
        // Shift+H mirrors the box rather than the picture.
        key(&mut harness, Modifiers::SHIFT, Key::H);
        assert!(harness.state().free.expect("showing").t.scale_x < 0.0);
        key(&mut harness, Modifiers::NONE, Key::Escape);
        assert!(harness.state().free.is_none());
        assert_eq!(
            (0..16).map(|y| row(&harness, y, 0..16)).collect::<Vec<_>>(),
            before
        );
    }

    #[test]
    fn the_stamp_paints_a_weighted_random_mix() {
        let (mut harness, _) = open("random");
        harness.state_mut().prefs.dock.tiles_tab = 0;
        // 32 × 8 in 8 × 8 tiles; tile 0 has one pixel, tile 1 is filled.
        setup(
            &mut harness,
            "new_document",
            json!({"width": 32, "height": 8}),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({"tile_width": 8, "tile_height": 8}),
        );
        setup(
            &mut harness,
            "pixels",
            json!({"points": [[0, 0]], "color": 1}),
        );
        setup(&mut harness, "add_tile", json!({"x": 0, "y": 0}));
        setup(
            &mut harness,
            "rect",
            json!({"x": 8, "y": 0, "width": 8, "height": 8, "color": 2, "filled": true}),
        );
        setup(&mut harness, "add_tile", json!({"x": 8, "y": 0}));

        // Ctrl+click puts tiles in the mix and picks the stamp.
        harness.get_by_label("Tile 1").scroll_to_me();
        harness.run();
        harness
            .get_by_label("Tile 0")
            .click_modifiers(Modifiers::COMMAND);
        harness.run();
        harness
            .get_by_label("Tile 1")
            .click_modifiers(Modifiers::COMMAND);
        harness.run();
        assert_eq!(harness.state().tiles.random, [(0, 1), (1, 1)]);
        assert_eq!(harness.state().tool, Tool::Stamp);
        harness.get_by_label("Weight of tile 0");
        harness.get_by_label_contains("Random: 2 tiles");
        harness.state_mut().tiles.random[1].1 = 3;
        tap(&mut harness, "Turn");
        assert!(harness.state().tiles.random_turn);
        // The document keeps the mix, so undo and saving reach it.
        let kept = harness.state().info.tiles.mix.clone().expect("kept");
        assert_eq!(kept.tiles.text(), "0, 1:3");
        assert!(kept.turn && !kept.mirror);

        // A drag over the two empty slots: both linked to a tile of the
        // mix, one undo step.
        let depth = undo_depth(&harness);
        drag(&mut harness, PointerButton::Primary, &[(17, 1), (25, 1)]);
        harness.run();
        assert_eq!(undo_depth(&harness), depth + 1);
        for slot in [2, 3] {
            let link = tile_link(&harness, slot).expect("painted");
            assert!(link.tile <= 1, "slot {slot}: {link:?}");
        }
        harness.get_by_label_contains("at random from 0, 1:3 (seed ");

        // Taking tiles out, then clearing, goes back to the chosen tile.
        tap(&mut harness, "Take tile 0 out of the mix");
        assert_eq!(harness.state().tiles.random, [(1, 3)]);
        tap(&mut harness, "Clear mix");
        assert!(harness.state().tiles.random.is_empty());
        assert!(harness.state().info.tiles.mix.is_none());
        // Undo brings the last mix back into the panel.
        harness.state_mut().command("undo", json!({})).unwrap();
        harness.run();
        assert_eq!(harness.state().tiles.random, [(1, 3)]);
    }

    #[test]
    fn resize_tiles_keeps_the_tiles_from_the_dialog() {
        let (mut harness, _) = open("resize-tiles");
        setup(
            &mut harness,
            "new_document",
            json!({"width": 16, "height": 8}),
        );
        // Not tiled: the item is there but does nothing.
        harness.get_by_label("Image").click();
        harness.run_steps(4);
        harness.get_by_label("Resize tiles…").click();
        harness.run_steps(4);
        assert!(harness.state().form.is_none());

        setup(
            &mut harness,
            "set_tile_grid",
            json!({"tile_width": 8, "tile_height": 8}),
        );
        setup(
            &mut harness,
            "rect",
            json!({"x": 0, "y": 0, "width": 8, "height": 8, "color": 1, "filled": true}),
        );
        setup(&mut harness, "add_tile", json!({"x": 0, "y": 0}));
        setup(
            &mut harness,
            "place_tile",
            json!({"tile": 0, "x": 8, "y": 0}),
        );
        harness.get_by_label("Tiles").click();
        harness.run_steps(4);
        harness.get_by_label("Resize tiles…").click();
        harness.run_steps(4);
        harness.get_by_label("Resize tiles");
        assert_eq!(
            harness.state().form,
            Some(Form::ResizeTiles {
                width: 8,
                height: 8,
                scale: false,
                anchor: 4
            })
        );
        harness.state_mut().form = Some(Form::ResizeTiles {
            width: 16,
            height: 12,
            scale: true,
            anchor: 4,
        });
        harness.run_steps(2);
        harness.get_by_label(
            "From 8 × 8 to 16 × 12: still 2 × 1 tiles, 32 × 12 pixels; every tile and link is kept",
        );
        harness.get_by_label("Resize").click();
        harness.run_steps(4);
        assert!(harness.state().form.is_none());
        assert_eq!(size(&harness), (32, 12));
        assert_eq!(last_step(&harness).as_deref(), Some("Resize tiles"));
        {
            let shared = link::lock(&harness.state().shared);
            let d = shared.session.document();
            assert_eq!(d.tiles().len(), 1);
            assert!(d.layers()[0].slot(1).is_some(), "the link is kept");
            assert!(d.pixels().iter().all(|&p| p == 1), "scaled to fill");
        }
        ctrl(&mut harness, Key::Z);
        assert_eq!(size(&harness), (16, 8));
    }

    #[test]
    fn the_other_button_cancels_a_stroke_and_a_double_click_selects_a_tile() {
        let (mut harness, _) = open("settings-parity");
        setup(
            &mut harness,
            "new_document",
            json!({"width": 16, "height": 16}),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({"tile_width": 8, "tile_height": 8}),
        );
        harness.state_mut().select(Tool::Pen);
        harness.state_mut().settings.pen.size = 1;
        harness.run();
        let depth = undo_depth(&harness);

        // Drawing with the left button, then pressing the right, takes the
        // stroke back; letting go draws nothing more.
        let start = at(&harness, 1, 1);
        harness.hover_at(start);
        harness.run();
        button(
            &mut harness,
            start,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.hover_at(at(&harness, 5, 1));
        harness.run();
        assert_ne!(pixel(&harness, 3, 1), Some(0));
        let end = at(&harness, 5, 1);
        button(
            &mut harness,
            end,
            PointerButton::Secondary,
            true,
            Modifiers::NONE,
        );
        assert_eq!(row(&harness, 1, 0..8), "00000000");
        button(
            &mut harness,
            end,
            PointerButton::Secondary,
            false,
            Modifiers::NONE,
        );
        button(
            &mut harness,
            end,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        assert_eq!(row(&harness, 1, 0..8), "00000000");
        assert_eq!(undo_depth(&harness), depth);

        // With the setting off, the stroke goes on.
        harness.state_mut().prefs.other_button_cancels = false;
        drag(&mut harness, PointerButton::Primary, &[(1, 2), (3, 2)]);
        assert_eq!(row(&harness, 2, 0..5), "01110");

        // A double click with the selection tool selects the tile under it.
        harness.state_mut().select(Tool::Select);
        harness.run();
        click(&mut harness, 10, 3, Modifiers::NONE);
        assert_eq!(selected(&harness), None);
        click(&mut harness, 12, 5, Modifiers::NONE);
        assert_eq!(
            selected(&harness).map(|(_, b)| (b.x, b.y, b.width, b.height)),
            Some((8, 0, 8, 8))
        );
        // Off, two clicks select nothing.
        harness.state_mut().prefs.double_click_tile = false;
        click(&mut harness, 2, 10, Modifiers::NONE);
        click(&mut harness, 2, 10, Modifiers::NONE);
        assert_eq!(selected(&harness), None);

        // The brush limit caps ] and the size bar.
        harness.state_mut().select(Tool::Pen);
        harness.state_mut().prefs.brush_limit = 8;
        harness.state_mut().settings.pen.size = 7;
        harness.run();
        harness.key_press(egui::Key::CloseBracket);
        harness.run();
        harness.key_press(egui::Key::CloseBracket);
        harness.run();
        assert_eq!(harness.state().settings.pen.size, 8);
        harness.get_by_label_contains("1 to 8 (Settings)");
    }

    #[test]
    fn agents_read_and_change_the_window_settings_and_keys() {
        let (mut harness, file) = open("settings-commands");
        let keys = temp_file("settings-keys.txt");
        link::lock(&harness.state().shared).keys_file = Some(keys.clone());
        harness.state_mut().keymap_file = Some(keys.clone());
        harness.run();
        // The window starts where a headless session does.
        assert_eq!(
            harness.state().settings_map(),
            ochre_core::settings::defaults()
        );

        let mut link = Link::find(&file).unwrap();
        let settings = |link: &mut Link| {
            let reply = link.call("settings", &Map::new()).unwrap();
            let text = reply["content"][0]["text"].as_str().unwrap().to_owned();
            serde_json::from_str::<Value>(&text).unwrap()["data"].clone()
        };
        call(
            &mut link,
            "set_settings",
            json!({"pen_size": 5, "grid": false, "tool": "fill", "info_tab": "agent", "texture_dither": "checker"}),
        );
        harness.run();
        {
            let app = harness.state();
            assert_eq!(app.settings.pen.size, 5);
            assert!(!app.prefs.grid);
            assert_eq!(app.tool, Tool::Fill);
            assert_eq!(app.prefs.dock.info_tab, 1);
            assert!(app.settings.texture.dither.is_some());
        }
        // Not an undo step, not an unsaved change.
        assert_eq!(undo_depth(&harness), 0);
        assert!(
            !link::lock(&harness.state().shared)
                .session
                .has_unsaved_changes()
        );

        // A change made in the window is what agents read.
        harness.state_mut().prefs.seamless = true;
        harness.state_mut().settings.eraser.size = 9;
        harness.run();
        let now = settings(&mut link);
        assert_eq!(
            (&now["seamless"], &now["eraser_size"]),
            (&json!(true), &json!(9))
        );
        assert_eq!(now["pen_size"], 5);

        // A shortcut set by an agent works in the window at once.
        call(&mut link, "set_key", json!({"keys": "F6", "to": "timings"}));
        harness.run();
        assert!(
            keymap::active()
                .bindings
                .iter()
                .any(|b| b.key == egui::Key::F6
                    && b.target == keymap::Target::Action(Action::ToggleStats))
        );
        assert!(
            std::fs::read_to_string(&keys)
                .unwrap()
                .contains("F6 = timings")
        );
        let _ = std::fs::remove_file(keys);
    }

    // Faults found by a review before the first release.

    #[test]
    fn delete_with_a_group_chosen_deletes_the_group_and_keeps_its_layers() {
        let (mut harness, _) = open("delete-group");
        harness.run();
        tap(&mut harness, "New layer");
        tap(&mut harness, "New group");
        tap(&mut harness, "Group row Group 1");
        assert!(harness.query_by_label("Delete layer").is_none());
        tap(&mut harness, "Delete group, keeping its layers");
        let counts = |h: &Harness<'static, App>| {
            let i = &h.state().info;
            (i.layers.len(), i.groups.len())
        };
        assert_eq!(counts(&harness), (2, 0));
        assert_eq!(harness.state().selected_group, None);
        harness.get_by_label("Delete layer");

        // From the Layer menu, for the group the current layer is in.
        tap(&mut harness, "New group");
        assert_eq!(counts(&harness), (2, 1));
        harness.get_by_label("Layer").click();
        harness.run_steps(4);
        harness
            .get_by_label("Delete group, keeping its layers")
            .click();
        harness.run_steps(4);
        assert_eq!(counts(&harness), (2, 0));
    }

    #[test]
    fn a_reference_that_goes_while_being_moved_gives_the_mouse_back() {
        let (mut harness, file) = open("reference-gone");
        let png = temp_file("reference-gone.png");
        let red = ochre_core::Image {
            width: 4,
            height: 4,
            rgba: [0xd0, 0x20, 0x20, 0xff].repeat(16),
        };
        std::fs::write(&png, ochre_core::render::encode_png(&red).unwrap()).unwrap();
        let mut link = Link::find(&file).unwrap();
        call(
            &mut link,
            "set_reference",
            json!({ "path": png.display().to_string(), "opacity": 100 }),
        );
        let _ = std::fs::remove_file(&png);
        harness.run();

        // Opening the Reference tab changes nothing.
        let steps = undo_depth(&harness);
        harness.state_mut().prefs.dock.info_tab = 2;
        harness.run();
        assert_eq!(
            harness.state().info.reference.as_ref().map(|r| r.opacity),
            Some(100)
        );
        assert_eq!(undo_depth(&harness), steps);

        tap(&mut harness, "Move reference");
        assert!(harness.state().moving_reference);
        call(&mut link, "clear_reference", json!({}));
        harness.run();
        assert!(!harness.state().moving_reference);
        drag(&mut harness, PointerButton::Primary, &[(1, 1), (3, 1)]);
        assert_eq!(row(&harness, 1, 0..5), "01110");
    }

    #[test]
    fn fill_keeps_in_the_tile_when_asked() {
        let (mut harness, _) = open("fill-in-tile");
        setup(
            &mut harness,
            "new_document",
            json!({ "width": 16, "height": 8 }),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({ "tile_width": 8, "tile_height": 8 }),
        );
        harness.key_press(Key::G);
        harness.run();
        tap(&mut harness, "Keep in tile");
        harness.state_mut().primary = 5;
        click(&mut harness, 2, 2, Modifiers::NONE);
        assert_eq!(row(&harness, 4, 0..16), "5555555500000000");
        tap(&mut harness, "Keep in tile");
        click(&mut harness, 10, 2, Modifiers::NONE);
        assert_eq!(row(&harness, 4, 0..16), "5555555555555555");
    }

    #[test]
    fn the_history_panel_stays_where_it_is_scrolled() {
        let (mut harness, file) = open("history-scroll");
        let mut link = Link::find(&file).unwrap();
        for i in 0..30 {
            call(
                &mut link,
                "pixels",
                json!({ "points": [[i, 1]], "color": 1 }),
            );
        }
        harness.state_mut().prefs.dock.layers_tab = 1;
        harness.run();
        let start = |h: &Harness<'static, App>| h.get_by_label("Start").rect().center().y;
        let at_the_end = start(&harness);
        harness.get_by_label("Start").scroll_to_me();
        harness.run();
        let scrolled = start(&harness);
        assert!(scrolled > at_the_end + 100.0, "{at_the_end} {scrolled}");
        harness.run_steps(10);
        assert_eq!(start(&harness), scrolled);
        // A new step comes into view.
        call(
            &mut link,
            "pixels",
            json!({ "points": [[1, 5]], "color": 1 }),
        );
        harness.run();
        assert!(start(&harness) < scrolled - 100.0);
    }

    #[test]
    fn the_tile_editor_shows_erasing_and_fills_once_a_press() {
        let (mut harness, _) = open("tile-editor-erase");
        setup(
            &mut harness,
            "new_document",
            json!({ "width": 8, "height": 8 }),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({ "tile_width": 8, "tile_height": 8 }),
        );
        setup(
            &mut harness,
            "rect",
            json!({ "x": 0, "y": 0, "width": 8, "height": 8, "color": 1, "filled": true }),
        );
        setup(&mut harness, "add_tile", json!({ "x": 0, "y": 0 }));
        harness.state_mut().tiles.editing = Some(0);
        harness.run();
        tap(&mut harness, "Tile eraser");
        let p = editor_at(&harness, 2, 3);
        let size = harness.state().tiles.editor_view.unwrap().1;
        let checker = harness.state().checker.id();
        // Pieces of checkerboard the size of one pixel, at that pixel.
        let see_through = |h: &Harness<'static, App>| {
            h.output()
                .shapes
                .iter()
                .filter(|s| {
                    let r = s.shape.visual_bounding_rect();
                    s.shape.texture_id() == checker
                        && r.contains(p)
                        && (r.width() - size).abs() < 0.5
                })
                .count()
        };
        harness.hover_at(p);
        harness.run();
        assert_eq!(see_through(&harness), 0);
        button(
            &mut harness,
            p,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(see_through(&harness), 1);
        assert_eq!(tile_pixel(&harness, 0, 2, 3), 1, "not sent yet");
        button(
            &mut harness,
            p,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(tile_pixel(&harness, 0, 2, 3), 0);

        // Held down while an agent changes the tile, Fill does not fill
        // again.
        tap(&mut harness, "Tile fill");
        harness.state_mut().primary = 4;
        let p = editor_at(&harness, 6, 6);
        harness.hover_at(p);
        harness.run();
        button(
            &mut harness,
            p,
            PointerButton::Primary,
            true,
            Modifiers::NONE,
        );
        harness.run();
        assert_eq!(tile_pixel(&harness, 0, 6, 6), 4);
        setup(
            &mut harness,
            "tile_pixels",
            json!({ "tile": 0, "points": [[6, 6]], "color": 2 }),
        );
        harness.run_steps(3);
        assert_eq!(tile_pixel(&harness, 0, 6, 6), 2);
        button(
            &mut harness,
            p,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        );
    }

    #[test]
    fn a_frame_time_stays_with_its_frame_and_esc_keeps_the_name() {
        let (mut harness, _) = open("frame-time");
        setup(
            &mut harness,
            "new_document",
            json!({ "width": 32, "height": 8 }),
        );
        setup(
            &mut harness,
            "set_tile_grid",
            json!({ "tile_width": 8, "tile_height": 8 }),
        );
        setup(
            &mut harness,
            "add_animation",
            json!({ "name": "walk", "x": 0, "y": 0, "frames": 4 }),
        );
        harness.run();
        // Typed for frame 1, then frame 2 is chosen before it is let go.
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "Frame time")
            .click();
        harness.run();
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.event(Event::Text("250".into()));
        harness.run();
        harness.state_mut().go_to_frame(1);
        harness.run();
        assert_eq!(
            harness.state().info.animations[0].times,
            [250, 100, 100, 100]
        );

        let name = |h: &Harness<'static, App>| h.state().info.animations[0].name.clone();
        let type_name = |h: &mut Harness<'static, App>, key: Key| {
            h.get_by_label("Animation name").click();
            h.run();
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(Event::Text("run".into()));
            h.run();
            h.key_press(key);
            h.run();
        };
        type_name(&mut harness, Key::Escape);
        assert_eq!(name(&harness), "walk");
        type_name(&mut harness, Key::Enter);
        assert_eq!(name(&harness), "run");
    }

    #[test]
    fn zoom_from_the_menu_keeps_the_middle_as_the_keys_do() {
        let (mut harness, _) = open("menu-zoom");
        harness.run();
        let middle = |h: &Harness<'static, App>| h.state().canvas_rect.center();
        // Off centre, so the canvas's middle is not the panel's.
        harness.state_mut().offset += vec2(60.0, 40.0);
        harness.run();
        let (offset, zoom) = (harness.state().offset, harness.state().zoom);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Minus);
        harness.run();
        let by_key = middle(&harness);
        harness.state_mut().offset = offset;
        harness.state_mut().zoom = zoom;
        harness.run();
        harness.get_by_label("View").click();
        harness.run_steps(4);
        harness.get_by_label_contains("Zoom out").click();
        harness.run_steps(6);
        assert!(harness.state().zoom < zoom);
        assert!((middle(&harness) - by_key).length() < 0.5);
    }

    #[test]
    fn the_colour_editor_follows_its_colour() {
        let (mut harness, file) = open("editor-follows");
        harness.run();
        let mut link = Link::find(&file).unwrap();
        harness.state_mut().open_editor(6);
        harness.run();
        let editing = |h: &Harness<'static, App>| h.state().editor.as_ref().map(|e| e.index);
        call(&mut link, "move_color", json!({ "from": 6, "to": 2 }));
        harness.run();
        assert_eq!(editing(&harness), Some(2));
        // Its colour gone, it closes and says so.
        call(
            &mut link,
            "set_color",
            json!({ "index": 2, "hex": "#010203" }),
        );
        harness.run();
        assert_eq!(editing(&harness), None);
        assert!(notice(&harness).unwrap().0.contains("editor closed"));
    }

    #[test]
    fn an_agent_chooses_a_colour_it_just_added() {
        let (mut harness, file) = open("new-colour-chosen");
        harness.run();
        let mut link = Link::find(&file).unwrap();
        let n = harness.state().info.palette.len();
        call(&mut link, "add_color", json!({ "hex": "#123456" }));
        call(&mut link, "set_settings", json!({ "primary_color": n }));
        harness.run();
        assert_eq!(harness.state().primary as usize, n);
    }
}
