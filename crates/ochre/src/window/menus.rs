//! The menu bar, the window's own dialogs, and the file actions behind
//! them. Every menu item is a keymap action, so it shows the same shortcut
//! the key runs; whatever changes the document runs a registry command.

use std::path::PathBuf;

use eframe::egui::{self, Color32, Id, Rect, Sense, StrokeKind, ViewportCommand, vec2};
use ochre_core::command::{self, Effect};
use ochre_core::render::MAX_ZOOM;
use ochre_core::tiles::MAX_TILE_SIDE;
use ochre_core::{ANCHORS, MAX_SIDE, Outcome, PRESETS};
use serde_json::{Map, Value, json};

use super::animation::AnimExport;
use super::{App, FAILED};
use crate::files::Kind;
use crate::keymap::{self, Action, HELD, Target};
use crate::link::{self, Dirty};
use crate::prefs::Theme;

/// Something that would throw away unsaved changes, waiting for the owner
/// to say what to do about them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Pending {
    CloseWindow,
    New {
        width: u32,
        height: u32,
        preset: &'static str,
        /// Tile width and height, for a tiled document.
        tiles: Option<(u32, u32)>,
        /// An animated sprite's frame count: it opens in frame view.
        frames: Option<u32>,
    },
    Open(PathBuf),
    CloseDocument,
    /// A command that replaces the document, with its arguments as JSON.
    Replace {
        name: &'static str,
        args: String,
    },
}

/// A dialog of the window's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// A plain picture `width` by `height`, or `tiled`: `across` by `down`
    /// tiles of `tile_width` by `tile_height`, or (with `frames`) an
    /// animated sprite: that many frames of the tile size in a row.
    New {
        width: u32,
        height: u32,
        preset: usize,
        tiled: bool,
        tile_width: u32,
        tile_height: u32,
        across: u32,
        down: u32,
        frames: Option<u32>,
    },
    /// Cut the canvas into tiles of this size, or (not `tiled`) stop.
    TileGrid {
        tiled: bool,
        width: u32,
        height: u32,
    },
    Resize {
        width: u32,
        height: u32,
        anchor: usize,
    },
    /// Colours from the primary to the secondary: `steps` of them, hue
    /// shifted by `hue_shift` (0 to 100).
    Gradient {
        steps: u32,
        hue_shift: u32,
    },
    /// Change the tile size, keeping the tiles: their pixels `scale`d, or
    /// kept their size and placed by `anchor`.
    ResizeTiles {
        width: u32,
        height: u32,
        scale: bool,
        anchor: usize,
    },
    Export {
        scale: u32,
        hidden_layers: bool,
        selection: bool,
    },
    /// Export an animation: `name` indexes the document's animations;
    /// `all` puts every animation in a sheet.
    ExportAnimation {
        what: AnimExport,
        name: usize,
        all: bool,
        scale: u32,
        /// A sheet's columns, 0 for one row per animation.
        columns: u32,
        /// Open the folder in the file manager afterwards.
        open_after: bool,
    },
    /// Import a picture as tiles of this size, its colours its own or
    /// matched to the current palette.
    ImportTiles {
        tile_width: u32,
        tile_height: u32,
        current: bool,
    },
    /// Make a terrain set: `kind` indexes `terrain::KINDS`; `terrains` is
    /// the names, separated by commas.
    AddTerrainSet {
        name: String,
        kind: usize,
        terrains: String,
    },
    /// Generate a terrain set from six pieces starting at slot (`column`,
    /// `row`); `layout` indexes `terrain::LAYOUTS`. With `lay_out`, the
    /// tiles go into slots from (`place_column`, `place_row`).
    GenerateTerrain {
        name: String,
        layout: usize,
        terrain: String,
        background: String,
        column: u32,
        row: u32,
        lay_out: bool,
        place_column: u32,
        place_row: u32,
        /// Add the tiles to the set called `name` instead.
        extend: bool,
    },
    Shortcuts,
    About,
}

/// A system file dialog, opened at the end of the frame (it needs the
/// window's handle, which only the frame has).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Open,
    /// Save under a new name, then carry on with `then` if given.
    SaveAs {
        then: Option<Pending>,
    },
    Export {
        scale: u32,
        hidden_layers: bool,
        selection: bool,
    },
    ImportPalette,
    ExportPalette,
    PreviewSwap,
    LoadReference,
    ExportAnimation {
        what: AnimExport,
        name: Option<String>,
        scale: u32,
        columns: u32,
        open_after: bool,
    },
    ImportTiles {
        tile_width: u32,
        tile_height: u32,
        current: bool,
    },
    ImportTileset,
    ExportTiled,
    ExportTileset,
}

/// The last export, for Repeat export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LastExport {
    pub path: PathBuf,
    pub scale: u32,
    pub hidden_layers: bool,
    pub selection: bool,
    /// An animation export: what was written, and of which animation
    /// (none: every animation, in a sheet).
    pub animation: Option<LastAnimation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LastAnimation {
    pub what: AnimExport,
    pub name: Option<String>,
}

/// Commands that change only the selection, not what the canvas shows.
const SELECTION_ONLY: [&str; 5] = [
    "select_rect",
    "select_color",
    "select_all",
    "select_none",
    "invert_selection",
];

/// What the New dialog's palette choices are called.
use super::palette::preset_label;

impl App {
    /// Runs a registry command from the window and reports it in the
    /// status bar. Commands that edit the document take over from an agent
    /// mid-transaction, as drawing does.
    pub(super) fn command(&mut self, name: &str, args: Value) -> Result<Outcome, String> {
        self.end_live();
        let args = match args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        let edits = command::spec(name).is_some_and(|s| s.effect == Effect::EditsDocument);
        let ran = {
            let mut state = link::lock(&self.shared);
            if edits && let Some(transaction) = state.session.take_over() {
                state.taken_over = Some(transaction);
            }
            let ran = state.session.run(name, &args).map_err(|e| e.to_string());
            if edits && !SELECTION_ONLY.contains(&name) {
                state.dirty.add(Dirty::All);
            }
            state.revision += 1;
            ran
        };
        self.tell(match &ran {
            Ok(outcome) => (outcome.summary.clone(), true),
            Err(e) => (e.clone(), false),
        });
        ran
    }

    /// Does `pending` now, or asks first if there are unsaved changes.
    pub(super) fn guard(&mut self, pending: Pending, ctx: &egui::Context) {
        self.end_live();
        // New and Open add a tab, so nothing is lost.
        if matches!(pending, Pending::New { .. } | Pending::Open(_)) {
            self.perform(pending, ctx);
            return;
        }
        // Ask the session, not the copy: an agent may have saved meanwhile.
        // Closing the window asks about each unsaved tab in turn.
        let unsaved = if pending == Pending::CloseWindow {
            self.front_unsaved_tab()
        } else {
            link::lock(&self.shared).session.has_unsaved_changes()
        };
        if unsaved {
            self.save_error = None;
            self.pending = Some(pending);
        } else {
            self.perform(pending, ctx);
        }
    }

    fn perform(&mut self, pending: Pending, ctx: &egui::Context) {
        self.pending = None;
        match pending {
            Pending::CloseWindow => {
                if self.close_window_step(ctx) {
                    self.may_close = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            Pending::New {
                width,
                height,
                preset,
                tiles,
                frames,
            } => {
                let mut args = json!({ "width": width, "height": height, "preset": preset });
                if let Some((tw, th)) = tiles {
                    args["tile_width"] = tw.into();
                    args["tile_height"] = th.into();
                }
                if let Some(n) = frames {
                    args["frames"] = n.into();
                }
                if let Ok((_, id)) = self.open_tab("new_document", args)
                    && frames.is_some()
                {
                    let view = self.fresh_view(id);
                    self.views.entry(id).or_insert(view).anim.open_in_frame_view = true;
                }
            }
            Pending::Open(path) => self.open_path(&path),
            Pending::Replace { name, args } => {
                let args = serde_json::from_str(&args).unwrap_or(Value::Null);
                let _ = self.command(name, args);
            }
            Pending::CloseDocument => self.close_tab(),
        }
    }

    /// Runs a menu item or shortcut that belongs to this module.
    pub(super) fn file_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::New => {
                let [width, height] = self.size;
                let grid = self.info.tiles.grid;
                let (tile_width, tile_height) =
                    grid.map_or((16, 16), |g| (g.tile_width, g.tile_height));
                self.form = Some(Form::New {
                    width,
                    height,
                    preset: 0,
                    tiled: grid.is_some(),
                    tile_width,
                    tile_height,
                    across: (width / tile_width).max(1),
                    down: (height / tile_height).max(1),
                    frames: None,
                });
            }
            Action::Open => self.requests.push(Request::Open),
            Action::ImportTiles => {
                let (tile_width, tile_height) = self
                    .info
                    .tiles
                    .grid
                    .map_or((16, 16), |g| (g.tile_width, g.tile_height));
                self.form = Some(Form::ImportTiles {
                    tile_width,
                    tile_height,
                    current: false,
                });
            }
            Action::ImportTileset => {
                if self.tiled() {
                    self.requests.push(Request::ImportTileset);
                }
            }
            Action::ExportTiled => {
                if !self.info.tiles.tiles.is_empty() {
                    self.requests.push(Request::ExportTiled);
                }
            }
            Action::ExportTileset => {
                if !self.info.tiles.tiles.is_empty() {
                    self.requests.push(Request::ExportTileset);
                }
            }
            Action::Save => {
                if self.info.path.is_some() {
                    let _ = self.command("save", json!({}));
                } else {
                    self.requests.push(Request::SaveAs { then: None });
                }
            }
            Action::SaveAs => self.requests.push(Request::SaveAs { then: None }),
            Action::CloseDocument => self.guard(Pending::CloseDocument, ctx),
            Action::NextTab => self.step_tab(true),
            Action::PreviousTab => self.step_tab(false),
            Action::Export => self.form = Some(self.export_form(false)),
            Action::ExportSelection => self.form = Some(self.export_form(true)),
            Action::RepeatExport => match self.last_export.clone() {
                Some(LastExport {
                    path,
                    scale,
                    animation: Some(a),
                    ..
                }) => {
                    let path = path.display().to_string();
                    let _ = self.command(
                        a.what.command(),
                        a.what
                            .args(&path, a.name.as_deref(), scale, self.prefs.sheet_columns),
                    );
                }
                Some(last) => {
                    let _ = self.command(
                        "export_png",
                        json!({
                            "path": last.path.display().to_string(),
                            "scale": last.scale,
                            "hidden_layers": last.hidden_layers,
                            "selection": last.selection,
                        }),
                    );
                }
                None => self.form = Some(self.export_form(false)),
            },
            Action::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Action::ResizeCanvas => {
                let [width, height] = self.size;
                self.form = Some(Form::Resize {
                    width,
                    height,
                    anchor: 4,
                });
            }
            Action::DuplicateDocument => {
                let _ = self.command("duplicate_document", json!({}));
            }
            Action::AddLayer => {
                let _ = self.command("add_layer", json!({}));
            }
            Action::DuplicateLayer => {
                let _ = self.command("duplicate_layer", json!({}));
            }
            // With a group chosen no layer is, so Delete means the group.
            Action::DeleteLayer if self.selected_group.is_some() => self.delete_group(),
            Action::DeleteLayer => {
                let _ = self.command("delete_layer", json!({}));
            }
            Action::DeleteGroup => self.delete_group(),
            Action::MergeDown => {
                let _ = self.command("merge_down", json!({}));
            }
            Action::MergeDownKeepLinks => {
                let _ = self.command("merge_down", json!({ "keep_links": true }));
            }
            Action::AddGroup => {
                let _ = self.command("add_group", json!({}));
            }
            Action::LeaveGroup => {
                let _ = self.command("set_layer", json!({ "group": -1 }));
            }
            Action::LayerUp | Action::LayerDown => {
                let current = self.info.current;
                let to = if action == Action::LayerUp {
                    current + 1
                } else {
                    current.wrapping_sub(1)
                };
                if to < self.info.layers.len() {
                    let _ = self.command("move_layer", json!({ "to": to }));
                }
            }
            Action::Shortcuts => self.form = Some(Form::Shortcuts),
            Action::About => self.form = Some(Form::About),
            _ => {}
        }
    }

    fn export_form(&self, selection: bool) -> Form {
        let last = self.last_export.as_ref();
        Form::Export {
            scale: last.map_or(1, |l| l.scale),
            hidden_layers: last.is_some_and(|l| l.hidden_layers),
            selection: selection && self.info.selected.is_some(),
        }
    }

    /// Whether a dialog of the window's own is open, so keys and the mouse
    /// leave the canvas alone.
    pub(super) fn dialog_open(&self) -> bool {
        self.form.is_some()
            || self.pending.is_some()
            || self.editor.is_some()
            || self.delete_ask.is_some()
    }

    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let mut open_recent = None;
        let selected = self.info.selected.is_some();
        let floating = self.info.floating.is_some();
        // A menu item that switches something on and off shows which.
        let ticked = |ui: &mut egui::Ui,
                      action: Action,
                      enabled: bool,
                      on: Option<bool>,
                      chosen: &mut Option<Action>| {
            let mut button = match on {
                Some(on) => egui::Button::new(action.label()).selected(on),
                None => egui::Button::new(action.label()),
            };
            if let Some(keys) = keymap::shortcut(action) {
                button = button.shortcut_text(keys);
            }
            if ui.add_enabled(enabled, button).clicked() {
                *chosen = Some(action);
                ui.close();
            }
        };
        let item =
            |ui: &mut egui::Ui, action: Action, enabled: bool, chosen: &mut Option<Action>| {
                ticked(ui, action, enabled, None, chosen)
            };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                item(ui, Action::New, true, &mut chosen);
                item(ui, Action::Open, true, &mut chosen);
                ui.menu_button("Open recent", |ui| {
                    if self.recent.list().is_empty() {
                        ui.weak("Nothing yet");
                    }
                    for path in self.recent.list() {
                        let name = path.file_name().map_or_else(
                            || path.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        if ui
                            .button(name)
                            .on_hover_text(path.display().to_string())
                            .clicked()
                        {
                            open_recent = Some(path.clone());
                            ui.close();
                        }
                    }
                });
                item(ui, Action::ImportTiles, true, &mut chosen);
                item(ui, Action::ImportTileset, self.tiled(), &mut chosen);
                ui.separator();
                item(ui, Action::Save, true, &mut chosen);
                item(ui, Action::SaveAs, true, &mut chosen);
                item(ui, Action::CloseDocument, true, &mut chosen);
                ui.separator();
                item(ui, Action::Export, true, &mut chosen);
                item(ui, Action::ExportSelection, selected, &mut chosen);
                let animated = !self.info.animations.is_empty();
                item(ui, Action::ExportAnimation, animated, &mut chosen);
                let has_tiles = !self.info.tiles.tiles.is_empty();
                item(ui, Action::ExportTileset, has_tiles, &mut chosen);
                item(ui, Action::ExportTiled, has_tiles, &mut chosen);
                item(ui, Action::RepeatExport, true, &mut chosen);
                ui.separator();
                item(ui, Action::Quit, true, &mut chosen);
            });
            ui.menu_button("Edit", |ui| {
                // Undo and Redo name the step they take.
                for (action, next) in [
                    (Action::Undo, &self.info.undo),
                    (Action::Redo, &self.info.redo),
                ] {
                    let text = match next {
                        Some(step) => format!("{} {}", action.label(), step.to_lowercase()),
                        None => action.label().to_owned(),
                    };
                    let mut button = egui::Button::new(text);
                    if let Some(keys) = keymap::shortcut(action) {
                        button = button.shortcut_text(keys);
                    }
                    if ui.add_enabled(next.is_some(), button).clicked() {
                        chosen = Some(action);
                        ui.close();
                    }
                }
                ui.separator();
                item(ui, Action::Cut, true, &mut chosen);
                item(ui, Action::Copy, true, &mut chosen);
                item(ui, Action::CopyMerged, true, &mut chosen);
                item(ui, Action::Paste, true, &mut chosen);
                item(ui, Action::Clear, selected, &mut chosen);
            });
            ui.menu_button("Select", |ui| {
                item(ui, Action::SelectAll, true, &mut chosen);
                item(ui, Action::SelectNone, selected, &mut chosen);
                item(ui, Action::InvertSelection, true, &mut chosen);
                ui.separator();
                item(ui, Action::PutDown, floating, &mut chosen);
            });
            ui.menu_button("Image", |ui| {
                item(ui, Action::ResizeCanvas, true, &mut chosen);
                let tiled = self.info.tiles.grid.is_some();
                item(ui, Action::ResizeTiles, tiled, &mut chosen);
                item(ui, Action::CropToSelection, selected, &mut chosen);
                item(ui, Action::DuplicateDocument, true, &mut chosen);
                ui.separator();
                item(ui, Action::FlipHorizontal, true, &mut chosen);
                item(ui, Action::FlipVertical, true, &mut chosen);
                item(ui, Action::Rotate, true, &mut chosen);
                item(ui, Action::FreeTransform, true, &mut chosen);
                ui.separator();
                let has = self.info.reference.is_some();
                item(ui, Action::LoadReference, true, &mut chosen);
                let shown = self.info.reference.as_ref().is_some_and(|r| r.visible);
                ticked(ui, Action::ToggleReference, has, Some(shown), &mut chosen);
                item(ui, Action::FitReference, has, &mut chosen);
                let moving = self.moving_reference;
                ticked(ui, Action::MoveReference, has, Some(moving), &mut chosen);
                item(ui, Action::ClearReference, has, &mut chosen);
            });
            ui.menu_button("Layer", |ui| {
                let (current, count) = (self.info.current, self.info.layers.len());
                let deletes_layer = count > 1 && self.selected_group.is_none();
                item(ui, Action::AddLayer, true, &mut chosen);
                item(ui, Action::DuplicateLayer, true, &mut chosen);
                item(ui, Action::DeleteLayer, deletes_layer, &mut chosen);
                item(ui, Action::MergeDown, current > 0, &mut chosen);
                let tiled = self.info.tiles.grid.is_some();
                item(
                    ui,
                    Action::MergeDownKeepLinks,
                    tiled && current > 0,
                    &mut chosen,
                );
                item(ui, Action::LayerUp, current + 1 < count, &mut chosen);
                item(ui, Action::LayerDown, current > 0, &mut chosen);
                ui.separator();
                item(ui, Action::AddGroup, true, &mut chosen);
                let group = self.group_to_delete().is_some();
                item(ui, Action::DeleteGroup, group, &mut chosen);
                let grouped = self
                    .info
                    .layers
                    .get(current)
                    .is_some_and(|l| l.group.is_some());
                item(ui, Action::LeaveGroup, grouped, &mut chosen);
            });
            ui.menu_button("Tiles", |ui| {
                let tiled = self.info.tiles.grid.is_some();
                item(ui, Action::TileGrid, true, &mut chosen);
                item(ui, Action::ResizeTiles, tiled, &mut chosen);
                ui.separator();
                item(ui, Action::Stamp, tiled, &mut chosen);
                item(ui, Action::TileOffset, tiled, &mut chosen);
                item(ui, Action::TerrainBrush, tiled, &mut chosen);
                item(ui, Action::AddTileHere, tiled, &mut chosen);
                item(ui, Action::AddAllTiles, tiled, &mut chosen);
                item(ui, Action::ImportTileset, tiled, &mut chosen);
                ui.separator();
                item(ui, Action::MergeDuplicateTiles, tiled, &mut chosen);
                item(ui, Action::RemoveUnusedTiles, tiled, &mut chosen);
                item(ui, Action::RelinkTiles, tiled, &mut chosen);
                ui.separator();
                let (grid, numbers, seamless) = (
                    self.prefs.tile_grid,
                    self.prefs.tile_numbers,
                    self.prefs.seamless,
                );
                ticked(ui, Action::ShowTileGrid, tiled, Some(grid), &mut chosen);
                ticked(
                    ui,
                    Action::ShowTileNumbers,
                    tiled,
                    Some(numbers),
                    &mut chosen,
                );
                ticked(
                    ui,
                    Action::SeamlessPreview,
                    tiled,
                    Some(seamless),
                    &mut chosen,
                );
            });
            ui.menu_button("Animation", |ui| {
                let tiled = self.info.tiles.grid.is_some();
                let has = self.animation().is_some();
                let frames = self.animation().map_or(0, |a| a.len());
                item(ui, Action::AddAnimation, tiled, &mut chosen);
                ui.separator();
                // Enter plays when no pixels are being moved.
                let mut play = egui::Button::new(Action::PlayPause.label());
                if let Some(keys) = keymap::shortcut(Action::PlayPause)
                    .or_else(|| keymap::shortcut(Action::PutDown))
                {
                    play = play.shortcut_text(keys);
                }
                if ui.add_enabled(has, play).clicked() {
                    chosen = Some(Action::PlayPause);
                    ui.close();
                }
                item(ui, Action::PreviousFrame, has, &mut chosen);
                item(ui, Action::NextFrame, has, &mut chosen);
                item(ui, Action::FirstFrame, has, &mut chosen);
                ui.separator();
                item(ui, Action::InsertFrame, has, &mut chosen);
                item(ui, Action::DuplicateFrame, has, &mut chosen);
                item(ui, Action::DeleteFrame, frames > 1, &mut chosen);
                item(ui, Action::CopyFrame, has, &mut chosen);
                item(ui, Action::PasteFrame, has, &mut chosen);
                ui.separator();
                let (edit, previous, next) = (
                    self.anim.frame_view,
                    self.prefs.onion_previous,
                    self.prefs.onion_next,
                );
                ticked(ui, Action::FrameEdit, has, Some(edit), &mut chosen);
                ticked(ui, Action::OnionPrevious, has, Some(previous), &mut chosen);
                ticked(ui, Action::OnionNext, has, Some(next), &mut chosen);
                ui.separator();
                item(ui, Action::ExportAnimation, has, &mut chosen);
            });
            ui.menu_button("Colour", |ui| {
                let count = self.info.colors.len();
                let swapping = self.swap.is_some();
                item(ui, Action::SwapColors, true, &mut chosen);
                item(ui, Action::EditColor, true, &mut chosen);
                item(ui, Action::AddColor, count < 256, &mut chosen);
                item(ui, Action::DeleteColor, count > 1, &mut chosen);
                item(
                    ui,
                    Action::ReplaceColor,
                    self.primary != self.secondary,
                    &mut chosen,
                );
                ui.separator();
                item(
                    ui,
                    Action::AddGradient,
                    self.primary != self.secondary && count < 256,
                    &mut chosen,
                );
                item(
                    ui,
                    Action::MarkRamp,
                    self.primary != self.secondary,
                    &mut chosen,
                );
                item(
                    ui,
                    Action::UnmarkRamp,
                    !self.info.ramps.is_empty(),
                    &mut chosen,
                );
                ui.separator();
                item(ui, Action::SortByHue, true, &mut chosen);
                item(ui, Action::SortByLightness, true, &mut chosen);
                item(ui, Action::MergeDuplicateColors, true, &mut chosen);
                ui.separator();
                ui.menu_button("Load preset", |ui| self.preset_items(ui));
                item(ui, Action::ImportPalette, true, &mut chosen);
                item(ui, Action::ExportPalette, true, &mut chosen);
                ui.separator();
                item(ui, Action::PreviewSwap, true, &mut chosen);
                item(ui, Action::StopSwap, swapping, &mut chosen);
            });
            ui.menu_button("View", |ui| {
                item(ui, Action::ZoomIn, true, &mut chosen);
                item(ui, Action::ZoomOut, true, &mut chosen);
                item(ui, Action::Fit, true, &mut chosen);
                item(ui, Action::ActualSize, true, &mut chosen);
                ui.separator();
                let stats = self.show_stats;
                ticked(ui, Action::ToggleStats, true, Some(stats), &mut chosen);
                ui.menu_button("Theme", |ui| {
                    let theme = self.prefs.theme;
                    for (action, t) in [
                        (Action::ThemeDark, Theme::Dark),
                        (Action::ThemeLight, Theme::Light),
                        (Action::ThemeSystem, Theme::System),
                    ] {
                        ticked(ui, action, true, Some(theme == t), &mut chosen);
                    }
                });
                ui.separator();
                item(ui, Action::NextTab, self.info.tabs.len() > 1, &mut chosen);
                item(
                    ui,
                    Action::PreviousTab,
                    self.info.tabs.len() > 1,
                    &mut chosen,
                );
                ui.menu_button("Documents", |ui| {
                    let tabs = self.info.tabs.clone();
                    for (k, (_, name, unsaved)) in tabs.iter().enumerate() {
                        let text = if *unsaved {
                            format!("{name} •")
                        } else {
                            name.clone()
                        };
                        if ui.radio(k == self.info.front_tab, text).clicked() {
                            self.switch_tab(k);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                item(ui, Action::Settings, true, &mut chosen);
            });
            ui.menu_button("Help", |ui| {
                item(ui, Action::Shortcuts, true, &mut chosen);
                item(ui, Action::About, true, &mut chosen);
            });
        });
        let ctx = ui.ctx().clone();
        if let Some(action) = chosen {
            // The canvas's panel, as for keys, so both zoom about its middle.
            let view =
                (self.view_rect.is_positive()).then(|| (self.view_rect, ctx.pixels_per_point()));
            self.act(action, view, &ctx);
        }
        if let Some(path) = open_recent {
            self.guard(Pending::Open(path), &ctx);
        }
    }

    /// The question about unsaved changes, and the window's own dialogs.
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(pending) = self.pending.clone() {
            self.unsaved_dialog(ctx, pending);
        } else if let Some(form) = self.form.clone() {
            self.form_dialog(ctx, form);
        }
    }

    fn unsaved_dialog(&mut self, ctx: &egui::Context, pending: Pending) {
        let closing = pending == Pending::CloseWindow;
        let has_path = self.info.path.is_some();
        let mut choice = None;
        let modal = egui::Modal::new(Id::unique("ochre-unsaved")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.heading(if closing {
                "Close without saving?"
            } else {
                "Discard unsaved changes?"
            });
            ui.label(format!(
                "The changes to {} since it was last saved will be lost.",
                self.info.name
            ));
            if let Some(e) = &self.save_error {
                ui.colored_label(FAILED, e);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let save = match (has_path, closing) {
                    (true, true) => "Save and close",
                    (true, false) => "Save first",
                    (false, _) => "Save as…",
                };
                if ui
                    .button(save)
                    .on_hover_text("Save the changes, then carry on")
                    .clicked()
                {
                    choice = Some(0);
                }
                let discard = if closing {
                    "Close without saving"
                } else {
                    "Discard changes"
                };
                if ui
                    .button(discard)
                    .on_hover_text("The changes since the last save are lost")
                    .clicked()
                {
                    choice = Some(1);
                }
                if ui
                    .button("Cancel")
                    .on_hover_text("Esc: go back to the document")
                    .clicked()
                {
                    choice = Some(2);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(2);
        }
        match choice {
            Some(0) if has_path => match self.command("save", json!({})) {
                Ok(_) => self.perform(pending, ctx),
                Err(e) => self.save_error = Some(e),
            },
            Some(0) => {
                self.pending = None;
                self.requests.push(Request::SaveAs {
                    then: Some(pending),
                });
            }
            Some(1) => self.perform(pending, ctx),
            Some(_) => {
                self.pending = None;
                self.save_error = None;
            }
            None => {}
        }
    }

    fn form_dialog(&mut self, ctx: &egui::Context, mut form: Form) {
        let mut done = false;
        let mut confirmed = false;
        let chosen_set = self
            .info
            .terrains
            .get(self.terrain.set)
            .map(|s| s.name.clone());
        let modal = egui::Modal::new(Id::unique("ochre-form")).show(ctx, |ui| {
            ui.set_min_width(300.0);
            match &mut form {
                Form::New {
                    width,
                    height,
                    preset,
                    tiled,
                    tile_width,
                    tile_height,
                    across,
                    down,
                    frames,
                } => {
                    ui.heading("New document");
                    ui.horizontal(|ui| {
                        let (picture, grid, sprite) = (
                            !*tiled && frames.is_none(),
                            *tiled && frames.is_none(),
                            frames.is_some(),
                        );
                        if ui
                            .selectable_label(picture, "Picture")
                            .on_hover_text("A plain picture of any size.")
                            .clicked()
                        {
                            (*tiled, *frames) = (false, None);
                        }
                        if ui
                            .selectable_label(grid, "Tiled")
                            .on_hover_text("A grid of tiles: repeated tiles are drawn once, and editing one changes every copy.")
                            .clicked()
                        {
                            (*tiled, *frames) = (true, None);
                        }
                        if ui
                            .selectable_label(sprite, "Animated sprite")
                            .on_hover_text("Frames of one size, drawn one at a time with onion skins; opens in frame view.")
                            .clicked()
                        {
                            (*tiled, *frames) = (true, Some(frames.unwrap_or(4)));
                        }
                    });
                    if let Some(n) = frames {
                        ui.horizontal(|ui| {
                            let named = |name: &'static str| {
                                move || egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name)
                            };
                            ui.label("Frame width");
                            ui.add(egui::DragValue::new(tile_width).range(1..=MAX_TILE_SIDE))
                                .widget_info(named("Frame width"));
                            ui.label("height");
                            ui.add(egui::DragValue::new(tile_height).range(1..=MAX_TILE_SIDE))
                                .widget_info(named("Frame height"));
                        });
                        ui.horizontal(|ui| {
                            let most = (MAX_SIDE / *tile_width).clamp(1, 4096);
                            ui.label("Frames");
                            ui.add(egui::DragValue::new(n).range(1..=most))
                                .on_hover_text("More can be added at any time; the canvas grows to fit.")
                                .widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Frames")
                                });
                        });
                        *n = (*n).clamp(1, (MAX_SIDE / *tile_width).max(1));
                        (*across, *down) = (*n, 1);
                        *width = *n * *tile_width;
                        *height = *tile_height;
                    } else if *tiled {
                        tile_fields(ui, tile_width, tile_height);
                        ui.horizontal(|ui| {
                            let most = |side: u32| (MAX_SIDE / side).max(1);
                            ui.label("Tiles across");
                            ui.add(egui::DragValue::new(across).range(1..=most(*tile_width)));
                            ui.label("down");
                            ui.add(egui::DragValue::new(down).range(1..=most(*tile_height)));
                        });
                        *across = (*across).clamp(1, (MAX_SIDE / *tile_width).max(1));
                        *down = (*down).clamp(1, (MAX_SIDE / *tile_height).max(1));
                        *width = *across * *tile_width;
                        *height = *down * *tile_height;
                    } else {
                        size_fields(ui, width, height);
                    }
                    ui.horizontal(|ui| {
                        ui.label("Palette");
                        egui::ComboBox::from_id_salt("ochre-new-palette")
                            .selected_text(preset_label(PRESETS[*preset]))
                            .show_ui(ui, |ui| {
                                for (i, name) in PRESETS.iter().enumerate() {
                                    ui.selectable_value(preset, i, preset_label(name));
                                }
                            })
                            .response
                            .widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Palette")
                            });
                    });
                    if let Some(n) = frames {
                        ui.weak(format!(
                            "{n} frames of {tile_width} × {tile_height}, side by side: {width} × {height} pixels"
                        ));
                    } else if *tiled {
                        ui.weak(format!(
                            "{across} × {down} tiles of {tile_width} × {tile_height}: {width} × {height} pixels"
                        ));
                    } else {
                        ui.weak(format!(
                            "{width} × {height} pixels, {} in all",
                            group(*width as u64 * *height as u64)
                        ));
                    }
                    confirmed = buttons(ui, "Create", &mut done);
                }
                Form::TileGrid {
                    tiled,
                    width,
                    height,
                } => {
                    ui.heading("Tile grid");
                    ui.checkbox(tiled, "Cut the canvas into tiles")
                        .on_hover_text("Off: a plain picture again; the pixels stay.");
                    ui.add_enabled_ui(*tiled, |ui| tile_fields(ui, width, height));
                    let [w, h] = self.size;
                    if *tiled {
                        let fits = w % *width == 0 && h % *height == 0;
                        if fits {
                            ui.weak(format!(
                                "{} × {} tiles; changing the size here empties the tileset (Resize tiles keeps it)",
                                w / *width,
                                h / *height
                            ));
                        } else {
                            ui.colored_label(
                                FAILED,
                                format!("{w} × {h} is not a whole number of these tiles"),
                            );
                        }
                    } else {
                        ui.weak("The tileset and every link to it go; the pixels stay");
                    }
                    confirmed = buttons(ui, "Apply", &mut done);
                }
                Form::Gradient { steps, hue_shift } => {
                    ui.heading("Gradient");
                    let colors = &self.info.colors;
                    let (from, to) = (
                        colors.get(self.primary as usize).copied(),
                        colors.get(self.secondary as usize).copied(),
                    );
                    ui.add(egui::Slider::new(steps, 1..=ochre_core::MAX_GRADIENT_STEPS).text("Colours between"));
                    ui.add(egui::Slider::new(hue_shift, 0..=100).suffix("%").text("Hue shift"))
                        .on_hover_text("Bend the ramp as pixel artists do: shadows toward blue-violet, lights toward yellow");
                    if let (Some(a), Some(b)) = (from, to) {
                        let mids = ochre_core::gradient(a, b, *steps, *hue_shift);
                        let row: Vec<_> = std::iter::once(a).chain(mids).chain([b]).collect();
                        let size = egui::vec2(ui.available_width().min(320.0), 22.0);
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let w = rect.width() / row.len() as f32;
                        for (k, c) in row.iter().enumerate() {
                            let cell = egui::Rect::from_min_size(
                                rect.min + egui::vec2(k as f32 * w, 0.0),
                                egui::vec2(w, rect.height()),
                            );
                            ui.painter().rect_filled(
                                cell,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a),
                            );
                        }
                        ui.weak(format!(
                            "From colour {} to colour {}. The new colours go beside colour {}, darkest first, and the run becomes a ramp",
                            self.primary, self.secondary, self.primary
                        ));
                    }
                    confirmed = buttons(ui, "Add", &mut done);
                }
                Form::Resize {
                    width,
                    height,
                    anchor,
                } => {
                    ui.heading("Resize canvas");
                    size_fields(ui, width, height);
                    ui.horizontal(|ui| {
                        ui.label("Anchor");
                        anchor_grid(ui, anchor);
                    });
                    let [w, h] = self.size;
                    ui.weak(format!(
                        "From {w} × {h} to {width} × {height}; new pixels are colour 0"
                    ));
                    confirmed = buttons(ui, "Resize", &mut done);
                }
                Form::ResizeTiles {
                    width,
                    height,
                    scale,
                    anchor,
                } => {
                    ui.heading("Resize tiles");
                    tile_fields(ui, width, height);
                    ui.horizontal(|ui| {
                        ui.radio_value(scale, false, "Keep the pixels' size")
                            .on_hover_text("Pad each tile with colour 0, or cut it, round the anchor.");
                        ui.radio_value(scale, true, "Scale the pixels")
                            .on_hover_text("Stretch each tile to the new size, nearest pixel: no new colours.");
                    });
                    ui.add_enabled_ui(!*scale, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Anchor");
                            anchor_grid(ui, anchor);
                        });
                    });
                    let [w, h] = self.size;
                    if let Some(g) = self.info.tiles.grid {
                        let (across, down) = (w / g.tile_width, h / g.tile_height);
                        let (nw, nh) = (across * *width, down * *height);
                        if nw > MAX_SIDE || nh > MAX_SIDE {
                            ui.colored_label(
                                FAILED,
                                format!("{nw} × {nh} pixels is too large; the most is {MAX_SIDE} a side"),
                            );
                        } else {
                            ui.weak(format!(
                                "From {} × {} to {width} × {height}: still {across} × {down} tiles, {nw} × {nh} pixels; every tile and link is kept",
                                g.tile_width, g.tile_height
                            ));
                        }
                    }
                    confirmed = buttons(ui, "Resize", &mut done);
                }
                Form::Export {
                    scale,
                    hidden_layers,
                    selection,
                } => {
                    ui.heading("Export image");
                    ui.horizontal(|ui| {
                        ui.label("Scale");
                        ui.add(egui::DragValue::new(scale).range(1..=MAX_ZOOM).suffix("×"))
                            .on_hover_text("Each pixel becomes a square this many pixels across.");
                    });
                    ui.checkbox(hidden_layers, "Include hidden layers")
                        .on_hover_text("Draw hidden layers too, as if they were shown.");
                    let bounds = self.info.selected.map(|(_, b)| b);
                    ui.add_enabled(
                        bounds.is_some(),
                        egui::Checkbox::new(selection, "Selection only"),
                    )
                    .on_hover_text("Only the selected pixels, within the rectangle around them.")
                    .on_disabled_hover_text("Nothing is selected.");
                    let [w, h] = match bounds {
                        Some(b) if *selection => [b.width, b.height],
                        _ => self.size,
                    };
                    ui.weak(format!("A PNG of {} × {} pixels", w * *scale, h * *scale));
                    confirmed = buttons(ui, "Export…", &mut done);
                }
                Form::ExportAnimation {
                    what,
                    name,
                    all,
                    scale,
                    columns,
                    open_after,
                } => {
                    ui.heading("Export animation");
                    for kind in AnimExport::ALL {
                        ui.radio_value(what, kind, kind.label());
                    }
                    let names = &self.info.animations;
                    let sheet = *what == AnimExport::Sheet;
                    if sheet {
                        ui.checkbox(all, "Every animation, one row each");
                    }
                    ui.add_enabled_ui(!(sheet && *all), |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Animation");
                            let shown = names.get(*name).map_or("", |a| a.name.as_str());
                            egui::ComboBox::from_id_salt("ochre-export-animation")
                                .selected_text(shown)
                                .show_ui(ui, |ui| {
                                    for (i, a) in names.iter().enumerate() {
                                        ui.selectable_value(name, i, &a.name);
                                    }
                                })
                                .response
                                .widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::ComboBox,
                                        true,
                                        "Animation to export",
                                    )
                                });
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Scale");
                        ui.add(egui::DragValue::new(scale).range(1..=MAX_ZOOM).suffix("×"))
                            .on_hover_text("Each pixel becomes a square this many pixels across.");
                    });
                    if sheet {
                        ui.horizontal(|ui| {
                            let mut wrap = *columns > 0;
                            if ui
                                .checkbox(&mut wrap, "Wrap after")
                                .on_hover_text("Each animation's frames go on along the next row after this many; otherwise each animation is one row")
                                .changed()
                            {
                                *columns = if wrap { 4 } else { 0 };
                            }
                            ui.add_enabled_ui(wrap, |ui| {
                                // Off, it shows what turning it on gives.
                                let mut shown = if wrap { *columns } else { 4 };
                                let field = ui.add(
                                    egui::DragValue::new(&mut shown)
                                        .range(1..=crate::prefs::MAX_SHEET_COLUMNS)
                                        .suffix(" columns"),
                                );
                                field.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::SpinButton,
                                        true,
                                        "Sheet columns",
                                    )
                                });
                                if wrap {
                                    *columns = shown;
                                }
                            });
                        });
                    }
                    ui.checkbox(open_after, "Open the folder afterwards");
                    if let Some(grid) = self.info.tiles.grid {
                        ui.weak(format!(
                            "Frames of {} × {} pixels",
                            grid.tile_width * *scale,
                            grid.tile_height * *scale
                        ));
                    }
                    confirmed = buttons(ui, "Export…", &mut done);
                }
                Form::ImportTiles {
                    tile_width,
                    tile_height,
                    current,
                } => {
                    ui.heading("Import picture as tiles");
                    ui.label("A new tiled document: each different tile once, repeats and turned or mirrored copies linked to it.");
                    tile_fields(ui, tile_width, tile_height);
                    ui.checkbox(current, "Match colours to the current palette")
                        .on_hover_text("Otherwise the picture's own colours become the palette.");
                    confirmed = buttons(ui, "Choose picture…", &mut done);
                }
                Form::AddTerrainSet {
                    name,
                    kind,
                    terrains,
                } => {
                    super::terrain::add_set_fields(ui, name, kind, terrains);
                    confirmed = buttons(ui, "Make set", &mut done);
                }
                Form::GenerateTerrain {
                    name,
                    layout,
                    terrain,
                    background,
                    column,
                    row,
                    lay_out,
                    place_column,
                    place_row,
                    extend,
                } => {
                    super::terrain::generate_fields(
                        ui,
                        (name, extend, chosen_set.as_deref()),
                        layout,
                        terrain,
                        background,
                        (column, row),
                        lay_out,
                        (place_column, place_row),
                    );
                    confirmed = buttons(ui, "Generate", &mut done);
                }
                Form::Shortcuts => {
                    ui.heading("Keyboard shortcuts");
                    egui::ScrollArea::vertical()
                        .max_height(420.0)
                        .show(ui, shortcut_list);
                    done = ui.button("Close").clicked();
                }
                Form::About => {
                    ui.heading("Ochre");
                    ui.label(format!(
                        "A pixel art editor, version {}.",
                        env!("CARGO_PKG_VERSION")
                    ));
                    ui.label("Agents draw in this window through Ochre's MCP server.");
                    done = ui.button("Close").clicked();
                }
            }
        });
        if modal.should_close() {
            done = true;
        }
        if confirmed {
            match form {
                Form::New {
                    width,
                    height,
                    preset,
                    tiled,
                    tile_width,
                    tile_height,
                    frames,
                    ..
                } => {
                    self.form = None;
                    self.guard(
                        Pending::New {
                            width,
                            height,
                            preset: PRESETS[preset],
                            tiles: tiled.then_some((tile_width, tile_height)),
                            frames,
                        },
                        ctx,
                    );
                    return;
                }
                Form::TileGrid {
                    tiled,
                    width,
                    height,
                } => {
                    let args = if tiled {
                        json!({ "tile_width": width, "tile_height": height })
                    } else {
                        json!({})
                    };
                    let _ = self.command("set_tile_grid", args);
                }
                Form::Gradient { steps, hue_shift } => {
                    let (from, to) = (self.primary, self.secondary);
                    self.last_gradient = (steps, hue_shift);
                    self.keep_colors_through(|app| {
                        app.command(
                            "add_gradient",
                            json!({ "from": from, "to": to, "steps": steps, "hue_shift": hue_shift }),
                        )
                    });
                }
                Form::Resize {
                    width,
                    height,
                    anchor,
                } => {
                    let _ = self.command(
                        "resize_canvas",
                        json!({ "width": width, "height": height, "anchor": ANCHORS[anchor] }),
                    );
                }
                Form::ResizeTiles {
                    width,
                    height,
                    scale,
                    anchor,
                } => {
                    let _ = self.command(
                        "resize_tiles",
                        json!({
                            "tile_width": width,
                            "tile_height": height,
                            "content": if scale { "scale" } else { "keep" },
                            "anchor": ANCHORS[anchor],
                        }),
                    );
                }
                Form::Export {
                    scale,
                    hidden_layers,
                    selection,
                } => self.requests.push(Request::Export {
                    scale,
                    hidden_layers,
                    selection,
                }),
                Form::ExportAnimation {
                    what,
                    name,
                    all,
                    scale,
                    columns,
                    open_after,
                } => {
                    let name = (!(what == AnimExport::Sheet && all))
                        .then(|| self.info.animations.get(name).map(|a| a.name.clone()))
                        .flatten();
                    if what == AnimExport::Sheet {
                        self.prefs.sheet_columns = columns;
                    }
                    self.prefs.open_after_export = open_after;
                    self.requests.push(Request::ExportAnimation {
                        what,
                        name,
                        scale,
                        columns,
                        open_after,
                    });
                }
                Form::ImportTiles {
                    tile_width,
                    tile_height,
                    current,
                } => self.requests.push(Request::ImportTiles {
                    tile_width,
                    tile_height,
                    current,
                }),
                Form::AddTerrainSet { .. } | Form::GenerateTerrain { .. } => {
                    self.confirm_terrain_form(&form);
                }
                Form::Shortcuts | Form::About => {}
            }
            done = true;
        }
        self.form = if done { None } else { Some(form) };
    }

    /// Opens the system file dialogs asked for this frame.
    pub(super) fn file_dialogs(&mut self, frame: &eframe::Frame, ctx: &egui::Context) {
        for request in std::mem::take(&mut self.requests) {
            let folder = self
                .info
                .path
                .as_deref()
                .or(self.recent.list().first().map(PathBuf::as_path))
                .and_then(|p| p.parent())
                .map(PathBuf::from);
            match request {
                Request::Open => {
                    if let Some(path) = self.asker.open(frame, folder.as_deref()) {
                        self.guard(Pending::Open(path), ctx);
                    }
                }
                Request::SaveAs { then } => {
                    let name = self.info.file_name.clone();
                    let path =
                        self.asker
                            .save(frame, Kind::Document, "Save as", &name, folder.as_deref());
                    let Some(path) = path else { continue };
                    let saved = self.command("save", json!({ "path": path.display().to_string() }));
                    if let (Ok(_), Some(then)) = (saved, then) {
                        self.perform(then, ctx);
                    }
                }
                Request::Export {
                    scale,
                    hidden_layers,
                    selection,
                } => {
                    let name = match &self.last_export {
                        Some(last) => last
                            .path
                            .file_name()
                            .map_or("image.png".into(), |n| n.to_string_lossy().into_owned()),
                        None => {
                            let stem = self.info.file_name.trim_end_matches(".ochre");
                            format!("{stem}.png")
                        }
                    };
                    let folder = self
                        .last_export
                        .as_ref()
                        .and_then(|l| l.path.parent().map(PathBuf::from))
                        .or(folder);
                    let path = self.asker.save(
                        frame,
                        Kind::Image,
                        "Export image",
                        &name,
                        folder.as_deref(),
                    );
                    let Some(path) = path else { continue };
                    let exported = self.command(
                        "export_png",
                        json!({
                            "path": path.display().to_string(),
                            "scale": scale,
                            "hidden_layers": hidden_layers,
                            "selection": selection,
                        }),
                    );
                    if exported.is_ok() {
                        self.last_export = Some(LastExport {
                            path,
                            scale,
                            hidden_layers,
                            selection,
                            animation: None,
                        });
                    }
                }
                Request::ImportPalette => {
                    let path = self.asker.open_kind(
                        frame,
                        Kind::Palette,
                        "Import palette",
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        let _ = self.command(
                            "import_palette",
                            json!({ "path": path.display().to_string(), "remap": true }),
                        );
                    }
                }
                Request::ExportPalette => {
                    let stem = self.info.file_name.trim_end_matches(".ochre").to_owned();
                    let name = format!("{stem} palette.hex");
                    let path = self.asker.save(
                        frame,
                        Kind::Palette,
                        "Export palette",
                        &name,
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        let _ = self.command(
                            "export_palette",
                            json!({ "path": path.display().to_string() }),
                        );
                    }
                }
                Request::LoadReference => {
                    let path = self.asker.open_kind(
                        frame,
                        Kind::Image,
                        "Load reference image",
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        let _ = self.command(
                            "set_reference",
                            json!({ "path": path.display().to_string() }),
                        );
                    }
                }
                Request::ExportAnimation {
                    what,
                    name,
                    scale,
                    columns,
                    open_after,
                } => {
                    let stem = name.clone().unwrap_or_else(|| {
                        self.info.file_name.trim_end_matches(".ochre").to_owned()
                    });
                    let folder = self
                        .last_export
                        .as_ref()
                        .and_then(|l| l.path.parent().map(PathBuf::from))
                        .or_else(|| self.prefs.export_folder.clone())
                        .or(folder);
                    let path = match what {
                        AnimExport::Sheet => self.asker.save(
                            frame,
                            Kind::Image,
                            "Export sprite sheet",
                            &format!("{stem}.png"),
                            folder.as_deref(),
                        ),
                        AnimExport::Gif => self.asker.save(
                            frame,
                            Kind::Gif,
                            "Export GIF",
                            &format!("{stem}.gif"),
                            folder.as_deref(),
                        ),
                        AnimExport::Frames => self.asker.folder(
                            frame,
                            "Export frames into a folder",
                            folder.as_deref(),
                        ),
                    };
                    let Some(path) = path else { continue };
                    let shown = path.display().to_string();
                    let exported = self.command(
                        what.command(),
                        what.args(&shown, name.as_deref(), scale, columns),
                    );
                    if exported.is_ok() {
                        // Frames are written into the chosen folder itself.
                        let written = if what == AnimExport::Frames {
                            Some(path.clone())
                        } else {
                            path.parent().map(PathBuf::from)
                        };
                        if let Some(dir) = written {
                            if open_after {
                                super::panels::open_folder(&dir);
                            }
                            self.prefs.export_folder = Some(dir);
                            self.save_prefs();
                        }
                        // For frames, the path is their folder.
                        self.last_export = Some(LastExport {
                            path,
                            scale,
                            hidden_layers: false,
                            selection: false,
                            animation: Some(LastAnimation { what, name }),
                        });
                    }
                }
                Request::ImportTiles {
                    tile_width,
                    tile_height,
                    current,
                } => {
                    let path = self.asker.open_kind(
                        frame,
                        Kind::Image,
                        "Import picture as tiles",
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        let args = json!({
                            "path": path.display().to_string(),
                            "tile_width": tile_width,
                            "tile_height": tile_height,
                            "colors": if current { "current" } else { "own" },
                        });
                        self.guard(
                            Pending::Replace {
                                name: "import_tiles",
                                args: args.to_string(),
                            },
                            ctx,
                        );
                    }
                }
                Request::ImportTileset => {
                    let path = self.asker.open_kind(
                        frame,
                        Kind::Tiles,
                        "Import tiles from a tileset picture or an Ochre document",
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        let _ = self.command(
                            "import_tileset",
                            json!({ "path": path.display().to_string() }),
                        );
                    }
                }
                Request::ExportTiled | Request::ExportTileset => {
                    let tiled = request == Request::ExportTiled;
                    let stem = self.info.file_name.trim_end_matches(".ochre").to_owned();
                    let path = if tiled {
                        self.asker.save(
                            frame,
                            Kind::Tiled,
                            "Export for Tiled",
                            &format!("{stem}.tmx"),
                            folder.as_deref(),
                        )
                    } else {
                        self.asker.save(
                            frame,
                            Kind::Image,
                            "Export tileset picture",
                            &format!("{stem}-tiles.png"),
                            folder.as_deref(),
                        )
                    };
                    if let Some(path) = path {
                        let path = path.display().to_string();
                        let _ = if tiled {
                            self.command("export_tiled", json!({ "path": path }))
                        } else {
                            self.command("export_tileset", json!({ "path": path }))
                        };
                    }
                }
                Request::PreviewSwap => {
                    let path = self.asker.open_kind(
                        frame,
                        Kind::Palette,
                        "Preview palette swap",
                        folder.as_deref(),
                    );
                    if let Some(path) = path {
                        self.preview_swap(&path);
                    }
                }
            }
        }
    }
}

fn size_fields(ui: &mut egui::Ui, width: &mut u32, height: &mut u32) {
    ui.horizontal(|ui| {
        let tip = format!("In pixels, 1 to {MAX_SIDE}. Drag or type.");
        ui.label("Width");
        ui.add(egui::DragValue::new(width).range(1..=MAX_SIDE))
            .on_hover_text(&tip);
        ui.label("Height");
        ui.add(egui::DragValue::new(height).range(1..=MAX_SIDE))
            .on_hover_text(&tip);
    });
}

fn tile_fields(ui: &mut egui::Ui, width: &mut u32, height: &mut u32) {
    ui.horizontal(|ui| {
        let tip = format!("In pixels, 1 to {MAX_TILE_SIDE}.");
        ui.label("Tile width");
        ui.add(egui::DragValue::new(width).range(1..=MAX_TILE_SIDE))
            .on_hover_text(&tip);
        ui.label("height");
        ui.add(egui::DragValue::new(height).range(1..=MAX_TILE_SIDE))
            .on_hover_text(&tip);
    });
}

/// OK and Cancel; returns whether OK was chosen (Enter chooses it too).
fn buttons(ui: &mut egui::Ui, ok: &str, cancelled: &mut bool) -> bool {
    ui.add_space(8.0);
    let mut confirmed = ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.horizontal(|ui| {
        confirmed |= ui.button(ok).on_hover_text("Enter").clicked();
        *cancelled |= ui.button("Cancel").on_hover_text("Esc").clicked();
    });
    confirmed
}

/// Nine squares; the chosen one is filled.
fn anchor_grid(ui: &mut egui::Ui, anchor: &mut usize) {
    const CELL: f32 = 18.0;
    let (rect, _) =
        ui.allocate_exact_size(vec2(CELL * 3.0 + 4.0, CELL * 3.0 + 4.0), Sense::hover());
    for (i, name) in ANCHORS.iter().enumerate() {
        let min = rect.min + vec2((i % 3) as f32 * (CELL + 2.0), (i / 3) as f32 * (CELL + 2.0));
        let cell = Rect::from_min_size(min, vec2(CELL, CELL));
        let response = ui
            .interact(
                cell,
                ui.scope_id().with(("ochre-anchor", i)),
                Sense::click(),
            )
            .on_hover_text(name.replace('_', " "));
        if response.clicked() {
            *anchor = i;
        }
        let visuals = ui.visuals();
        let fill = if *anchor == i {
            visuals.selection.bg_fill
        } else if response.hovered() {
            visuals.widgets.hovered.bg_fill
        } else {
            visuals.widgets.inactive.bg_fill
        };
        ui.painter().rect_filled(cell, 2, fill);
        ui.painter()
            .rect_stroke(cell, 2, (1.0, Color32::from_gray(120)), StrokeKind::Inside);
    }
}

/// Every shortcut in use, then the keys held with the mouse, then the
/// actions without a key, with the names the keymap file uses.
fn shortcut_list(ui: &mut egui::Ui) {
    let keymap = keymap::active();
    // Each target once, with all its keys, in the order first bound.
    let mut rows: Vec<(Target, Vec<String>)> = Vec::new();
    for b in &keymap.bindings {
        match rows.iter_mut().find(|(t, _)| *t == b.target) {
            Some((_, keys)) => keys.push(b.keys()),
            None => rows.push((b.target.clone(), vec![b.keys()])),
        }
    }
    let name = |t: &Target| match t {
        Target::Action(a) => a.id().to_owned(),
        Target::Command { name, .. } => format!("run {name}"),
    };
    egui::Grid::new("ochre-shortcuts")
        .striped(true)
        .show(ui, |ui| {
            for (target, keys) in &rows {
                ui.label(target.describe());
                ui.label(keys.join(", "));
                ui.weak(name(target));
                ui.end_row();
            }
            for (keys, what) in HELD {
                ui.label(*what);
                ui.label(*keys);
                ui.end_row();
            }
            for action in Action::ALL {
                if !rows.iter().any(|(t, _)| *t == Target::Action(*action)) {
                    ui.label(action.label());
                    ui.weak("no key");
                    ui.weak(action.id());
                    ui.end_row();
                }
            }
        });
}

/// 1234567 as "1,234,567".
fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_are_grouped() {
        assert_eq!(super::group(7), "7");
        assert_eq!(super::group(1024), "1,024");
        assert_eq!(super::group(16_777_216), "16,777,216");
    }
}
