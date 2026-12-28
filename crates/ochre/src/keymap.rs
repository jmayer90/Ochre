//! The window's keyboard shortcuts.
//!
//! Keys follow common drawing software. The
//! built-in table, [`DEFAULTS`], can be changed by a text file the owner
//! edits (`keys.txt` in the settings folder): each line binds keys
//! to an action or to any registry command, so a key can run what an agent
//! can. The table in use drives both what a key does and what tooltips say,
//! so the two cannot disagree. Keys held while using the mouse (Space or H
//! to pan, Z to zoom, Alt to pick a colour) are described in [`HELD`].

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use eframe::egui::{Event, InputState, Key, Modifiers};
use ochre_core::{Command, Outcome};
use serde_json::{Map, Value, json};

/// Declares the actions with their names in the keymap file and their
/// labels in menus and the shortcut list.
macro_rules! actions {
    ($($action:ident = $id:literal, $label:literal;)*) => {
        /// Something a shortcut or menu item does.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Action {
            $($action,)*
        }

        impl Action {
            /// Every action, in menu order.
            pub const ALL: &[Action] = &[$(Action::$action,)*];

            /// What the action is called in the keymap file.
            pub fn id(self) -> &'static str {
                match self {
                    $(Action::$action => $id,)*
                }
            }

            /// What the action is called in menus and the shortcut list.
            pub fn label(self) -> &'static str {
                match self {
                    $(Action::$action => $label,)*
                }
            }

            pub fn from_id(id: &str) -> Option<Action> {
                Self::ALL.iter().copied().find(|a| a.id() == id)
            }
        }
    };
}

actions! {
    Pen = "pen", "Pen";
    PenMode = "next_pen_mode", "Next pen mode";
    Eraser = "eraser", "Eraser";
    Shapes = "shape_tool", "Shape tool";
    NextShape = "next_shape", "Next shape";
    Fill = "fill", "Fill";
    Picker = "colour_picker", "Colour picker";
    Select = "select", "Select";
    Wand = "magic_wand", "Magic wand";
    Move = "move", "Move";
    Stamp = "tile_stamp", "Tile stamp";
    TileOffset = "tile_offset", "Tile offset";
    Cancel = "cancel", "Cancel";
    PutDown = "put_down", "Put down moved pixels";
    NudgeLeft = "nudge_left", "Nudge left";
    NudgeRight = "nudge_right", "Nudge right";
    NudgeUp = "nudge_up", "Nudge up";
    NudgeDown = "nudge_down", "Nudge down";
    NudgeLeftTen = "nudge_left_ten", "Nudge left ten";
    NudgeRightTen = "nudge_right_ten", "Nudge right ten";
    NudgeUpTen = "nudge_up_ten", "Nudge up ten";
    NudgeDownTen = "nudge_down_ten", "Nudge down ten";
    SelectAll = "select_all", "Select all";
    SelectNone = "select_none", "Select nothing";
    InvertSelection = "invert_selection", "Invert selection";
    Cut = "cut", "Cut";
    Copy = "copy", "Copy";
    CopyMerged = "copy_merged", "Copy merged";
    Paste = "paste", "Paste";
    Clear = "clear", "Clear";
    FlipHorizontal = "flip_horizontal", "Flip horizontally";
    FlipVertical = "flip_vertical", "Flip vertically";
    Rotate = "rotate", "Rotate clockwise";
    FreeTransform = "free_transform", "Free transform";
    CropToSelection = "crop_to_selection", "Crop to selection";
    ExportSelection = "export_selection", "Export selection…";
    SwapColors = "swap_colours", "Swap colours";
    EditColor = "edit_colour", "Edit colour…";
    AddColor = "add_colour", "Add colour";
    DeleteColor = "delete_colour", "Delete colour";
    MarkRamp = "mark_ramp", "Mark ramp (primary to secondary)";
    AddGradient = "add_gradient", "Gradient from primary to secondary…";
    UnmarkRamp = "unmark_ramp", "Unmark ramp";
    ReplaceColor = "replace_colour", "Replace primary with secondary";
    SortByHue = "sort_by_hue", "Sort by hue";
    SortByLightness = "sort_by_lightness", "Sort by lightness";
    MergeDuplicateColors = "merge_duplicate_colours", "Merge duplicate colours";
    ImportPalette = "import_palette", "Import palette…";
    ExportPalette = "export_palette", "Export palette…";
    PreviewSwap = "preview_swap", "Preview palette swap…";
    StopSwap = "stop_swap", "Stop swap preview";
    BrushSmaller = "brush_smaller", "Smaller brush";
    BrushBigger = "brush_bigger", "Bigger brush";
    Undo = "undo", "Undo";
    Redo = "redo", "Redo";
    ZoomIn = "zoom_in", "Zoom in";
    ZoomOut = "zoom_out", "Zoom out";
    Fit = "fit_in_window", "Fit in window";
    ActualSize = "actual_size", "Actual size";
    ToggleStats = "timings", "Timings";
    ThemeDark = "theme_dark", "Dark theme";
    ThemeLight = "theme_light", "Light theme";
    ThemeSystem = "theme_system", "Theme from the system";
    New = "new_document", "New…";
    Open = "open_document", "Open…";
    Save = "save", "Save";
    SaveAs = "save_as", "Save as…";
    CloseDocument = "close_document", "Close document";
    NextTab = "next_document", "Next document tab";
    PreviousTab = "previous_document", "Previous document tab";
    Export = "export_image", "Export image…";
    RepeatExport = "repeat_export", "Repeat export";
    Quit = "quit", "Quit";
    ResizeCanvas = "resize_canvas", "Resize canvas…";
    DuplicateDocument = "duplicate_document", "Duplicate document";
    AddLayer = "new_layer", "New layer";
    DuplicateLayer = "duplicate_layer", "Duplicate layer";
    DeleteLayer = "delete_layer", "Delete layer";
    MergeDown = "merge_down", "Merge down";
    MergeDownKeepLinks = "merge_down_keep_links", "Merge down, keeping tile links";
    AddGroup = "add_group", "New group";
    DeleteGroup = "delete_group", "Delete group, keeping its layers";
    LeaveGroup = "leave_group", "Take layer out of its group";
    LayerUp = "layer_up", "Move layer up";
    LayerDown = "layer_down", "Move layer down";
    LoadReference = "load_reference", "Load reference image…";
    ToggleReference = "toggle_reference", "Show reference";
    FitReference = "fit_reference", "Fit reference to canvas";
    MoveReference = "move_reference", "Move reference with the mouse";
    ClearReference = "remove_reference", "Remove reference";
    TileGrid = "tile_grid", "Tile grid…";
    ResizeTiles = "resize_tiles", "Resize tiles…";
    AddTileHere = "add_tile_here", "Add the slot under the pointer to the tileset";
    AddAllTiles = "add_all_tiles", "Add every slot to the tileset";
    MergeDuplicateTiles = "merge_duplicate_tiles", "Merge duplicate tiles";
    RemoveUnusedTiles = "remove_unused_tiles", "Remove unused tiles";
    RelinkTiles = "relink_tiles", "Relink slots to matching tiles";
    ShowTileGrid = "show_tile_grid", "Show tile grid";
    ShowTileNumbers = "show_tile_numbers", "Show tile numbers";
    SeamlessPreview = "seamless_preview", "Seamless preview";
    MirrorLeftRight = "mirror_left_right", "Left and right";
    MirrorTopBottom = "mirror_top_bottom", "Top and bottom";
    MirrorDiagonal = "mirror_diagonal", "Diagonal, down to the right";
    MirrorAntidiagonal = "mirror_antidiagonal", "Diagonal, up to the right";
    MirrorPerTile = "mirror_per_tile", "Per tile";
    MoveAxes = "move_mirror_axes", "Move the axes with the mouse";
    CentreAxes = "centre_mirror_axes", "Put the axes in the middle";
    AddAnimation = "add_animation", "Add animation (drag across slots)";
    PlayPause = "play_pause", "Play or pause";
    PreviousFrame = "previous_frame", "Previous frame";
    NextFrame = "next_frame", "Next frame";
    FirstFrame = "first_frame", "First frame";
    InsertFrame = "insert_frame", "Insert frame";
    DuplicateFrame = "duplicate_frame", "Duplicate frame";
    DeleteFrame = "delete_frame", "Delete frame";
    CopyFrame = "copy_frame", "Copy frame";
    PasteFrame = "paste_frame", "Paste frame over this one";
    FrameEdit = "frame_edit", "Frame view";
    OnionPrevious = "onion_skin_previous", "Onion skin: previous frame";
    OnionNext = "onion_skin_next", "Onion skin: next frame";
    ExportAnimation = "export_animation", "Export animation…";
    ImportTiles = "import_tiles", "Import picture as tiles…";
    ImportTileset = "import_tileset", "Import tileset from picture or document…";
    ExportTiled = "export_tiled", "Export for Tiled…";
    ExportTileset = "export_tileset", "Export tileset picture…";
    TerrainBrush = "terrain_brush", "Terrain brush";
    Shortcuts = "keyboard_shortcuts", "Keyboard shortcuts";
    Settings = "settings", "Settings…";
    About = "about", "About Ochre";
}

/// One shortcut: a key with exactly these modifiers.
pub struct Binding {
    pub action: Action,
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
}

const fn key(action: Action, key: Key) -> Binding {
    Binding {
        action,
        key,
        ctrl: false,
        shift: false,
    }
}

const fn ctrl(action: Action, key: Key) -> Binding {
    Binding {
        action,
        key,
        ctrl: true,
        shift: false,
    }
}

const fn shift(action: Action, key: Key) -> Binding {
    Binding {
        action,
        key,
        ctrl: false,
        shift: true,
    }
}

const fn ctrl_shift(action: Action, key: Key) -> Binding {
    Binding {
        action,
        key,
        ctrl: true,
        shift: true,
    }
}

/// The built-in shortcuts. The first binding for an action is the one
/// tooltips show.
pub const DEFAULTS: &[Binding] = &[
    key(Action::Pen, Key::B),
    shift(Action::PenMode, Key::B),
    key(Action::Eraser, Key::E),
    key(Action::Shapes, Key::U),
    shift(Action::NextShape, Key::U),
    key(Action::Fill, Key::G),
    key(Action::Picker, Key::I),
    key(Action::Select, Key::M),
    key(Action::Wand, Key::W),
    key(Action::Move, Key::V),
    key(Action::Stamp, Key::S),
    key(Action::TileOffset, Key::O),
    key(Action::TerrainBrush, Key::K),
    key(Action::AddTileHere, Key::T),
    key(Action::Cancel, Key::Escape),
    key(Action::PutDown, Key::Enter),
    key(Action::NudgeLeft, Key::ArrowLeft),
    key(Action::NudgeRight, Key::ArrowRight),
    key(Action::NudgeUp, Key::ArrowUp),
    key(Action::NudgeDown, Key::ArrowDown),
    shift(Action::NudgeLeftTen, Key::ArrowLeft),
    shift(Action::NudgeRightTen, Key::ArrowRight),
    shift(Action::NudgeUpTen, Key::ArrowUp),
    shift(Action::NudgeDownTen, Key::ArrowDown),
    ctrl(Action::SelectAll, Key::A),
    ctrl(Action::SelectNone, Key::D),
    ctrl_shift(Action::InvertSelection, Key::I),
    ctrl(Action::Cut, Key::X),
    ctrl(Action::Copy, Key::C),
    ctrl_shift(Action::CopyMerged, Key::C),
    ctrl(Action::Paste, Key::V),
    key(Action::Clear, Key::Delete),
    shift(Action::FlipHorizontal, Key::H),
    shift(Action::FlipVertical, Key::V),
    shift(Action::Rotate, Key::R),
    ctrl(Action::FreeTransform, Key::T),
    key(Action::SwapColors, Key::X),
    key(Action::BrushSmaller, Key::OpenBracket),
    key(Action::BrushBigger, Key::CloseBracket),
    ctrl(Action::Undo, Key::Z),
    ctrl_shift(Action::Redo, Key::Z),
    ctrl(Action::Redo, Key::Y),
    ctrl(Action::ZoomIn, Key::Equals),
    ctrl(Action::ZoomIn, Key::Plus),
    ctrl_shift(Action::ZoomIn, Key::Equals),
    ctrl(Action::ZoomOut, Key::Minus),
    ctrl(Action::Fit, Key::Num0),
    ctrl(Action::ActualSize, Key::Num1),
    key(Action::ToggleStats, Key::F3),
    ctrl(Action::New, Key::N),
    ctrl(Action::Open, Key::O),
    ctrl(Action::Save, Key::S),
    ctrl_shift(Action::SaveAs, Key::S),
    ctrl(Action::CloseDocument, Key::W),
    ctrl(Action::NextTab, Key::Tab),
    ctrl_shift(Action::PreviousTab, Key::Tab),
    ctrl_shift(Action::Export, Key::E),
    ctrl_shift(Action::ExportSelection, Key::R),
    ctrl_shift(Action::RepeatExport, Key::X),
    ctrl(Action::Quit, Key::Q),
    ctrl_shift(Action::AddLayer, Key::N),
    ctrl(Action::DuplicateLayer, Key::J),
    ctrl(Action::MergeDown, Key::E),
    ctrl(Action::AddGroup, Key::G),
    ctrl(Action::LayerUp, Key::CloseBracket),
    ctrl(Action::LayerDown, Key::OpenBracket),
    key(Action::PreviousFrame, Key::Comma),
    key(Action::NextFrame, Key::Period),
    ctrl_shift(Action::ExportAnimation, Key::G),
    key(Action::Shortcuts, Key::F1),
    ctrl(Action::Settings, Key::Comma),
];

/// Keys held while using the mouse, for tooltips and help.
pub const HELD: &[(&str, &str)] = &[
    (
        "Space or H",
        "hold and drag to pan; the middle button pans too",
    ),
    (
        "Z",
        "click to zoom in, Alt-click to zoom out; drag sideways to zoom",
    ),
    (
        "Alt",
        "pick a colour with the pen, eraser or fill; draw shapes from the middle",
    ),
];

/// What a key does: one of the window's actions, or a registry command.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Action(Action),
    Command {
        name: String,
        args: Map<String, Value>,
    },
}

impl Target {
    /// How the shortcut list describes it.
    pub fn describe(&self) -> String {
        match self {
            Target::Action(a) => a.label().to_owned(),
            Target::Command { name, args } if args.is_empty() => format!("Run {name}"),
            Target::Command { name, args } => {
                format!("Run {name} {}", Value::Object(args.clone()))
            }
        }
    }
}

/// One shortcut in use.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub target: Target,
}

impl Bound {
    fn same_keys(&self, other: &Bound) -> bool {
        self.key == other.key && self.ctrl == other.ctrl && self.shift == other.shift
    }

    /// The keys as people write them, such as "Ctrl+Z".
    pub fn keys(&self) -> String {
        keys_text(self.key, self.ctrl, self.shift)
    }
}

/// The shortcuts in use: the built-in ones, changed by the keymap file.
#[derive(Clone, Debug)]
pub struct Keymap {
    pub bindings: Vec<Bound>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            bindings: DEFAULTS
                .iter()
                .map(|b| Bound {
                    key: b.key,
                    ctrl: b.ctrl,
                    shift: b.shift,
                    target: Target::Action(b.action),
                })
                .collect(),
        }
    }
}

/// The keymap file's opening comment.
const FILE_HEAD: &str = "\
# Ochre's keyboard shortcuts. Edit this file, then choose Reload keys in
# Settings (or restart Ochre). A line Ochre cannot read is reported and
# skipped; the rest still work.
#
# One shortcut a line:   keys = what they do
#   keys:   Ctrl, Shift and a key joined with +, such as Ctrl+Shift+Z, F5,
#           [, Left or Delete. Alt is not used: it picks colours.
#   what:   an action's name (listed at the end), or \"run\" and a command
#           with its arguments as JSON, the way an agent runs it:
#             Ctrl+Shift+H = run flip {\"direction\": \"horizontal\"}
#             F6 = run set_layer {\"opacity\": 128}
#
# An action named here keeps only the keys given here; to take all of an
# action's keys away, write:   timings = none
# Actions not named here keep their built-in keys.
";

/// The keymap file Ochre writes the first time: the built-in shortcuts,
/// and the actions that have none, to copy from.
pub fn default_file() -> String {
    let mut text = String::from(FILE_HEAD);
    text.push('\n');
    for b in Keymap::default().bindings {
        if let Target::Action(a) = b.target {
            text.push_str(&format!("{} = {}\n", b.keys(), a.id()));
        }
    }
    text.push_str("\n# Actions without a key:\n");
    for a in Action::ALL {
        if shortcut_in(&Keymap::default(), *a).is_none() {
            text.push_str(&format!("#   {}  ({})\n", a.id(), a.label()));
        }
    }
    text
}

impl Keymap {
    /// The built-in shortcuts changed by a keymap file's text. Returns the
    /// keymap and a message for each line that was skipped.
    pub fn parse(text: &str) -> (Keymap, Vec<String>) {
        let mut problems = Vec::new();
        let mut added: Vec<Bound> = Vec::new();
        let mut named: Vec<Action> = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut fail = |e: String| problems.push(format!("line {}: {e}", n + 1));
            let Some((left, right)) = split_line(line) else {
                fail(format!("\"{line}\" has no \"=\""));
                continue;
            };
            let (left, right) = (left.trim(), right.trim());
            if right == "none" {
                match Action::from_id(left) {
                    Some(a) => named.push(a),
                    None => fail(format!("there is no action called \"{left}\"")),
                }
                continue;
            }
            let (key, ctrl, shift) = match parse_keys(left) {
                Ok(k) => k,
                Err(e) => {
                    fail(e);
                    continue;
                }
            };
            let target = match parse_target(right) {
                Ok(t) => t,
                Err(e) => {
                    fail(e);
                    continue;
                }
            };
            let bound = Bound {
                key,
                ctrl,
                shift,
                target,
            };
            if let Some(before) = added.iter().find(|b| b.same_keys(&bound)) {
                fail(format!(
                    "{} is already given to {}",
                    bound.keys(),
                    before.target.describe()
                ));
                continue;
            }
            if let Target::Action(a) = bound.target {
                named.push(a);
            }
            added.push(bound);
        }
        let mut keymap = Keymap::default();
        keymap.bindings.retain(|b| {
            !matches!(b.target, Target::Action(a) if named.contains(&a))
                && !added.iter().any(|n| n.same_keys(b))
        });
        // The file's lines first, so its keys are the ones tooltips show.
        added.append(&mut keymap.bindings);
        keymap.bindings = added;
        (keymap, problems)
    }

    /// Reads the keymap file at `path`, writing the built-in one there
    /// first if there is none. A file that cannot be read leaves the
    /// built-in shortcuts, with the reason.
    pub fn load(path: &Path) -> (Keymap, Vec<String>) {
        if !path.exists() {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, default_file());
        }
        match std::fs::read_to_string(path) {
            Ok(text) => Keymap::parse(crate::files::without_bom(&text)),
            Err(e) => (
                Keymap::default(),
                vec![format!("could not read {}: {e}", path.display())],
            ),
        }
    }

    fn find(&self, key: Key, m: Modifiers) -> Option<&Target> {
        if m.alt {
            return None;
        }
        self.bindings
            .iter()
            .find(|b| b.key == key && b.ctrl == m.command && b.shift == m.shift)
            .map(|b| &b.target)
    }
}

/// Splits a line at its "=", which is not the "=" key itself (as in
/// "Ctrl+= = zoom_in").
fn split_line(line: &str) -> Option<(&str, &str)> {
    line.match_indices('=').find_map(|(i, _)| {
        let left = line[..i].trim();
        // "Ctrl+" waits for its key; "+" and "Ctrl++" have one.
        let waiting =
            left.len() > 1 && left.ends_with('+') && !left[..left.len() - 1].ends_with('+');
        (!left.is_empty() && !waiting).then(|| (left, &line[i + 1..]))
    })
}

/// "Ctrl+Shift+Z" as a key and its modifiers.
fn parse_keys(text: &str) -> Result<(Key, bool, bool), String> {
    let (mut ctrl, mut shift) = (false, false);
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    // "Ctrl++" is Ctrl and the plus key.
    let (mods, last) = match parts.as_slice() {
        [.., a, b] if a.is_empty() && b.is_empty() => (&parts[..parts.len() - 2], "+"),
        [mods @ .., last] => (mods, *last),
        [] => return Err("no keys given".into()),
    };
    for m in mods {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => ctrl = true,
            "shift" => shift = true,
            "alt" | "option" => {
                return Err(format!("\"{text}\": Alt is not used; it picks colours"));
            }
            _ => return Err(format!("\"{text}\": \"{m}\" is not Ctrl or Shift")),
        }
    }
    let key = key_from_name(last).ok_or_else(|| format!("\"{last}\" is not a key Ochre knows"))?;
    Ok((key, ctrl, shift))
}

fn key_from_name(name: &str) -> Option<Key> {
    let spelled = match name.to_ascii_lowercase().as_str() {
        "left" => Some(Key::ArrowLeft),
        "right" => Some(Key::ArrowRight),
        "up" => Some(Key::ArrowUp),
        "down" => Some(Key::ArrowDown),
        "esc" => Some(Key::Escape),
        "del" => Some(Key::Delete),
        "pgup" => Some(Key::PageUp),
        "pgdn" => Some(Key::PageDown),
        _ => None,
    };
    spelled
        .or_else(|| Key::from_name(name))
        .or_else(|| Key::from_name(&name.to_ascii_uppercase()))
}

/// The right side of a line: an action's name or "run" and a command.
fn parse_target(text: &str) -> Result<Target, String> {
    if let Some(rest) = text.strip_prefix("run ") {
        let rest = rest.trim();
        let (name, args) = match rest.split_once(char::is_whitespace) {
            Some((name, args)) => (name, args.trim()),
            None => (rest, ""),
        };
        let args = if args.is_empty() {
            Map::new()
        } else {
            match serde_json::from_str::<Value>(args) {
                Ok(Value::Object(map)) => map,
                Ok(_) => return Err(format!("{name}: the arguments must be a JSON object")),
                Err(e) => return Err(format!("{name}: the arguments are not JSON: {e}")),
            }
        };
        Command::parse(name, &args).map_err(|e| e.to_string())?;
        return Ok(Target::Command {
            name: name.to_owned(),
            args,
        });
    }
    Action::from_id(text)
        .map(Target::Action)
        .ok_or_else(|| format!("there is no action called \"{text}\""))
}

/// Where `keys` and `set_key` find the keymap file outside the window:
/// `OCHRE_KEYS_FILE`, or `keys.txt` in the settings folder.
pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("OCHRE_KEYS_FILE")
        .map(PathBuf::from)
        .or_else(|| crate::files::settings_dir().map(|d| d.join("keys.txt")))
}

/// Answers the `keys` and `set_key` commands from the keymap file at
/// `path`; `None` for any other command.
pub fn run_command(
    name: &str,
    args: &Map<String, Value>,
    path: Option<&Path>,
) -> Option<Result<Outcome, String>> {
    if name != "keys" && name != "set_key" {
        return None;
    }
    let ran = Command::parse(name, args)
        .map_err(|e| e.to_string())
        .and_then(|command| {
            let path = path.ok_or_else(|| {
                format!("{name}: there is no settings folder for the keymap file")
            })?;
            match command {
                Command::SetKey { keys, to } => set_key(path, &keys, &to),
                _ => Ok(list_keys(path)),
            }
        });
    Some(ran)
}

/// What a shortcut does, as the keymap file writes it.
fn written(target: &Target) -> String {
    match target {
        Target::Action(a) => a.id().to_owned(),
        Target::Command { name, args } if args.is_empty() => format!("run {name}"),
        Target::Command { name, args } => format!("run {name} {}", Value::Object(args.clone())),
    }
}

/// The `keys` command: every shortcut in use, the actions without one,
/// and the file's lines that were skipped.
fn list_keys(path: &Path) -> Outcome {
    let (keymap, problems) = Keymap::load(path);
    let keys: Vec<Value> = keymap
        .bindings
        .iter()
        .map(|b| json!({ "keys": b.keys(), "does": written(&b.target) }))
        .collect();
    let unbound: Vec<&str> = Action::ALL
        .iter()
        .filter(|a| shortcut_in(&keymap, **a).is_none())
        .map(|a| a.id())
        .collect();
    let mut summary = format!(
        "{} shortcuts from {}: {}",
        keys.len(),
        path.display(),
        keymap
            .bindings
            .iter()
            .map(|b| format!("{} = {}", b.keys(), written(&b.target)))
            .collect::<Vec<_>>()
            .join("; ")
    );
    if !problems.is_empty() {
        summary.push_str(&format!("; {} line(s) skipped", problems.len()));
    }
    Outcome {
        summary,
        data: Some(json!({
            "file": path.display().to_string(),
            "keys": keys,
            "actions_without_keys": unbound,
            "skipped": problems,
        })),
        ..Outcome::default()
    }
}

/// Which of the file's lines (keys, what they do) a change keeps.
type Keep = Box<dyn Fn(&str, &str) -> bool>;

/// The `set_key` command: writes `keys = to` into the keymap file in place
/// of any line using those keys (or `to = none`), as if edited by hand.
fn set_key(path: &Path, keys: &str, to: &str) -> Result<Outcome, String> {
    let (keys, to) = (keys.trim(), to.trim());
    let text = match std::fs::read_to_string(path) {
        Ok(text) => crate::files::without_bom(&text).to_owned(),
        Err(_) => default_file(),
    };
    let line_parts = |line: &str| {
        let line = line.trim();
        (!line.is_empty() && !line.starts_with('#'))
            .then(|| split_line(line))
            .flatten()
            .map(|(l, r)| (l.trim().to_owned(), r.trim().to_owned()))
    };
    let (new_line, keep): (String, Keep) = if keys.eq_ignore_ascii_case("none") {
        let action = Action::from_id(to)
                .ok_or_else(|| format!("set_key: \"none\" takes an action's keys away, and there is no action called \"{to}\""))?;
        let id = action.id();
        (
            format!("{id} = none"),
            // Its other lines go too, or they would keep keys.
            Box::new(move |l: &str, r: &str| l != id && r != id),
        )
    } else {
        let (key, ctrl, shift) = parse_keys(keys).map_err(|e| format!("set_key: {e}"))?;
        let target = parse_target(to).map_err(|e| format!("set_key: {e}"))?;
        let id = match target {
            Target::Action(a) => Some(a.id()),
            Target::Command { .. } => None,
        };
        (
            format!("{} = {to}", keys_text(key, ctrl, shift)),
            Box::new(move |l: &str, r: &str| {
                parse_keys(l).ok() != Some((key, ctrl, shift)) && !(r == "none" && Some(l) == id)
            }),
        )
    };
    let mut out: Vec<&str> = text
        .lines()
        .filter(|line| line_parts(line).is_none_or(|(l, r)| keep(&l, &r)))
        .collect();
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.push(&new_line);
    let written = out.join(
        "
",
    ) + "
";
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, &written)
        .map_err(|e| format!("set_key: could not write {}: {e}", path.display()))?;
    let (_, problems) = Keymap::parse(&written);
    let mut summary = format!("Wrote \"{new_line}\" to {}", path.display());
    if !problems.is_empty() {
        summary.push_str(&format!(
            "; {} other line(s) of the file are skipped: {}",
            problems.len(),
            problems.join("; ")
        ));
    }
    Ok(Outcome {
        summary,
        data: Some(json!({ "file": path.display().to_string(), "line": new_line })),
        ..Outcome::default()
    })
}

thread_local! {
    /// The keymap in use. Per thread: the window runs on one, and each
    /// test has its own.
    static ACTIVE: RefCell<Keymap> = RefCell::new(Keymap::default());
}

/// Puts `keymap` in use.
pub fn install(keymap: Keymap) {
    ACTIVE.with(|k| *k.borrow_mut() = keymap);
}

/// The shortcuts in use, for the shortcut list.
pub fn active() -> Keymap {
    ACTIVE.with(|k| k.borrow().clone())
}

/// What the shortcuts pressed this frame do, in order.
pub fn pressed(input: &InputState) -> Vec<Target> {
    ACTIVE.with(|k| {
        let k = k.borrow();
        input
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => k.find(*key, *modifiers).cloned(),
                _ => None,
            })
            .collect()
    })
}

/// The shortcut for `action` as people write it, such as "Ctrl+Z".
pub fn shortcut(action: Action) -> Option<String> {
    ACTIVE.with(|k| shortcut_in(&k.borrow(), action))
}

fn shortcut_in(keymap: &Keymap, action: Action) -> Option<String> {
    keymap
        .bindings
        .iter()
        .find(|b| b.target == Target::Action(action))
        .map(Bound::keys)
}

fn keys_text(key: Key, ctrl: bool, shift: bool) -> String {
    let mut text = String::new();
    if ctrl {
        text.push_str("Ctrl+");
    }
    if shift {
        text.push_str("Shift+");
    }
    text.push_str(key_name(key));
    text
}

/// A key as people write it. Arrows are spelled out: not every font has
/// the arrow symbols.
fn key_name(key: Key) -> &'static str {
    match key {
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::Escape => "Esc",
        Key::Enter => "Enter",
        Key::Delete => "Delete",
        _ => key.symbol_or_name(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(key: Key, m: Modifiers) -> Option<Action> {
        match Keymap::default().find(key, m) {
            Some(Target::Action(a)) => Some(*a),
            _ => None,
        }
    }

    #[test]
    fn no_key_does_two_things() {
        for (i, a) in DEFAULTS.iter().enumerate() {
            for b in &DEFAULTS[i + 1..] {
                assert!(
                    !(a.key == b.key && a.ctrl == b.ctrl && a.shift == b.shift),
                    "{:?} and {:?} share a key",
                    a.action,
                    b.action
                );
            }
        }
    }

    #[test]
    fn action_names_are_unique_and_found() {
        for (i, a) in Action::ALL.iter().enumerate() {
            assert_eq!(Action::from_id(a.id()), Some(*a));
            assert!(Action::ALL[i + 1..].iter().all(|b| b.id() != a.id()));
        }
    }

    #[test]
    fn modifiers_must_match_exactly() {
        assert_eq!(find(Key::Z, Modifiers::COMMAND), Some(Action::Undo));
        let ctrl_shift = Modifiers::COMMAND | Modifiers::SHIFT;
        assert_eq!(find(Key::Z, ctrl_shift), Some(Action::Redo));
        assert_eq!(
            find(Key::Z, Modifiers::NONE),
            None,
            "Z alone is held to zoom"
        );
        assert_eq!(find(Key::B, Modifiers::COMMAND), None);
        assert_eq!(shortcut(Action::Undo).as_deref(), Some("Ctrl+Z"));
        assert_eq!(shortcut(Action::BrushBigger).as_deref(), Some("]"));
        assert_eq!(shortcut(Action::SaveAs).as_deref(), Some("Ctrl+Shift+S"));
        assert_eq!(shortcut(Action::DeleteLayer), None);
        assert_eq!(
            find(Key::ArrowLeft, Modifiers::SHIFT),
            Some(Action::NudgeLeftTen)
        );
        assert_eq!(find(Key::V, Modifiers::COMMAND), Some(Action::Paste));
        assert_eq!(
            shortcut(Action::NudgeLeftTen).as_deref(),
            Some("Shift+Left")
        );
    }

    #[test]
    fn the_written_file_reads_back_as_the_built_in_keys() {
        let (keymap, problems) = Keymap::parse(&default_file());
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(keymap.bindings.len(), Keymap::default().bindings.len());
        for b in Keymap::default().bindings {
            assert!(keymap.bindings.contains(&b), "{} lost", b.keys());
        }
    }

    #[test]
    fn the_file_changes_keys_and_reports_bad_lines() {
        let text = "\
# a comment
Ctrl+U = undo
F5 = run flip {\"direction\": \"horizontal\"}
Shift+F5 = run info
timings = none
Ctrl+Alt+K = undo
Ctrl+Q = sharpen
Hyper+Q = save
Ctrl+Shift+Q = run flip {\"direction\": \"sideways\"}
F7 = run smudge
Ctrl+U = redo
B = eraser
oops
";
        let (keymap, problems) = Keymap::parse(text);
        install(keymap.clone());
        assert_eq!(problems.len(), 7, "{problems:#?}");
        assert!(problems[0].starts_with("line 6:") && problems[0].contains("Alt"));
        assert!(problems[1].contains("no action called \"sharpen\""));
        assert!(problems[2].contains("\"Hyper\" is not Ctrl or Shift"));
        assert!(problems[3].contains("sideways"), "{}", problems[3]);
        assert!(problems[4].contains("smudge"));
        assert!(problems[5].contains("Ctrl+U is already given to Undo"));
        assert!(problems[6].contains("has no \"=\""));

        // Undo has only the file's key now; Redo keeps its built-in ones.
        assert_eq!(shortcut(Action::Undo).as_deref(), Some("Ctrl+U"));
        assert_eq!(keymap.find(Key::Z, Modifiers::COMMAND), None);
        let redo = Target::Action(Action::Redo);
        assert_eq!(keymap.find(Key::Y, Modifiers::COMMAND), Some(&redo));
        assert_eq!(shortcut(Action::ToggleStats), None);
        // B was the pen's: the file gives it to the eraser, and the pen
        // keeps none, while the eraser keeps E too.
        assert_eq!(shortcut(Action::Pen), None);
        let eraser = Target::Action(Action::Eraser);
        assert_eq!(keymap.find(Key::B, Modifiers::NONE), Some(&eraser));
        assert_eq!(keymap.find(Key::E, Modifiers::NONE), None);
        let Some(Target::Command { name, args }) = keymap.find(Key::F5, Modifiers::NONE) else {
            panic!("F5 runs a command");
        };
        assert_eq!(name, "flip");
        assert_eq!(args["direction"], "horizontal");
        install(Keymap::default());
    }

    #[test]
    fn keys_are_read_as_people_write_them() {
        assert_eq!(parse_keys("Ctrl+Shift+Z"), Ok((Key::Z, true, true)));
        assert_eq!(parse_keys("ctrl+z"), Ok((Key::Z, true, false)));
        assert_eq!(parse_keys("Left"), Ok((Key::ArrowLeft, false, false)));
        assert_eq!(parse_keys("Esc"), Ok((Key::Escape, false, false)));
        assert_eq!(parse_keys("]"), Ok((Key::CloseBracket, false, false)));
        assert_eq!(parse_keys("Ctrl++"), Ok((Key::Plus, true, false)));
        assert_eq!(parse_keys("F12"), Ok((Key::F12, false, false)));
        assert!(parse_keys("Ctrl+").is_err());
        assert_eq!(split_line("Ctrl+= = zoom_in"), Some(("Ctrl+=", " zoom_in")));
        assert_eq!(split_line("= = zoom_in"), Some(("=", " zoom_in")));
        assert_eq!(split_line("F5 = run a {\"b\": \"=\"}").unwrap().0, "F5");
    }

    #[test]
    fn agents_list_and_change_shortcuts_in_the_keymap_file() {
        let dir = std::env::temp_dir().join(format!("ochre-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("keys.txt");
        let run = |name: &str, args: Value| {
            run_command(name, args.as_object().unwrap(), Some(&file)).unwrap()
        };

        // Listing writes the built-in file first, as the window does.
        let listed = run("keys", json!({})).unwrap().data.unwrap();
        assert!(file.exists());
        let has = |data: &Value, keys: &str, does: &str| {
            data["keys"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k["keys"] == keys && k["does"] == does)
        };
        assert!(has(&listed, "Ctrl+Z", "undo"));
        assert!(
            listed["actions_without_keys"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a == "timings")
                == shortcut_in(&Keymap::default(), Action::ToggleStats).is_none()
        );

        // Bind a key to an action, then the same key to a command.
        run("set_key", json!({"keys": "F6", "to": "timings"})).unwrap();
        assert!(has(
            &run("keys", json!({})).unwrap().data.unwrap(),
            "F6",
            "timings"
        ));
        run(
            "set_key",
            json!({"keys": "f6", "to": "run flip {\"direction\": \"horizontal\"}"}),
        )
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            text.lines().filter(|l| l.starts_with("F6 =")).count(),
            1,
            "{text}"
        );
        let (keymap, problems) = Keymap::load(&file);
        assert!(problems.is_empty(), "{problems:?}");
        assert!(matches!(
            keymap.find(Key::F6, Modifiers::NONE),
            Some(Target::Command { name, .. }) if name == "flip"
        ));

        // Take all of an action's keys away.
        run("set_key", json!({"keys": "none", "to": "undo"})).unwrap();
        let (keymap, _) = Keymap::load(&file);
        assert_eq!(shortcut_in(&keymap, Action::Undo), None);
        // ...and give it one back.
        run("set_key", json!({"keys": "Ctrl+Z", "to": "undo"})).unwrap();
        let (keymap, _) = Keymap::load(&file);
        assert_eq!(
            shortcut_in(&keymap, Action::Undo).as_deref(),
            Some("Ctrl+Z")
        );
        assert!(
            !std::fs::read_to_string(&file)
                .unwrap()
                .contains("undo = none")
        );

        // Mistakes change nothing.
        let before = std::fs::read_to_string(&file).unwrap();
        for (args, says) in [
            (json!({"keys": "Ctrl+Banana", "to": "undo"}), "Banana"),
            (
                json!({"keys": "F7", "to": "fly"}),
                "no action called \"fly\"",
            ),
            (
                json!({"keys": "none", "to": "fly"}),
                "no action called \"fly\"",
            ),
            (json!({"keys": "F7", "to": "run nothing"}), "nothing"),
        ] {
            let e = run("set_key", args).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
        assert!(run_command("info", &Map::new(), Some(&file)).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
