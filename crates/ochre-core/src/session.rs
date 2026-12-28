//! A session: one open document, its undo history, and the commands that
//! act on them.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::command::{self, Command, Effect, Ink, MAX_READ, VIEW_AFTER};
use crate::document::{Blend, Canvas, Layer, LayerProps, MAX_LAYERS, Reference};
use crate::history::{History, Op, PixelChange, SlotChange, Step};
use crate::render::{self, Backdrop, Image, RenderOptions};
use crate::selection::{Clip, Mask};
use crate::shapes::{self, PathEvent, PixelPath, Point};
use crate::symmetry::{Mirror, Symmetry};
use crate::texture::Texture;
use crate::tiles::{Orient, TileMode};
use crate::transform::{self, FreeTransform, Smooth};
use crate::{Bounds, Document, Error, MAX_COLORS, Palette, Rgba};
use crate::{file, palette_file};

mod animation;
mod groups;
mod import;
mod terrain;
mod tiled;
mod tiles;
pub use animation::{AnimationChange, FrameClip, FrameEdit};
pub use import::Colors;
pub use tiles::{OffsetTarget, SlotRegion};

/// The view size `view` aims for when no zoom is given.
const AUTO_VIEW_FIT: u32 = 512;

/// The animation a new animated sprite starts with.
pub const SPRITE_ANIMATION: &str = "Animation 1";

/// What an edit did to the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Pixels whose colour changed.
    pub changed: usize,
    /// Pixels the command covered that lie outside the canvas.
    pub outside: usize,
    /// The smallest rectangle holding every changed pixel.
    pub bounds: Option<Bounds>,
}

/// The result of running a command.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// One line saying what happened, for people and agents.
    pub summary: String,
    /// Set by commands that edit pixels.
    pub change: Option<Change>,
    /// Structured results, from queries such as `info`.
    pub data: Option<Value>,
    /// A picture, from `view`.
    pub image: Option<Image>,
    /// An animated GIF's bytes, from `view_animation`.
    pub gif: Option<Vec<u8>>,
}

impl Outcome {
    fn text(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            ..Self::default()
        }
    }

    /// The outcome as JSON, without the image's pixels.
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "ok": true, "summary": self.summary });
        if let Some(c) = &self.change {
            out["changed"] = json!(c.changed);
            out["outside"] = json!(c.outside);
            out["bounds"] = c.bounds.map_or(Value::Null, bounds_json);
        }
        if let Some(d) = &self.data {
            out["data"] = d.clone();
        }
        if let Some(img) = &self.image {
            out["image"] = json!({ "width": img.width, "height": img.height });
        }
        if let Some(gif) = &self.gif {
            out["gif"] = json!({ "bytes": gif.len() });
        }
        out
    }
}

fn bounds_json(b: Bounds) -> Value {
    json!({ "x": b.x, "y": b.y, "width": b.width, "height": b.height })
}

/// An edit by hand that is on the canvas but not yet an undo step.
#[derive(Debug)]
struct Live {
    label: String,
    ink: Ink,
    layer: usize,
    kind: LiveKind,
    /// Pixels of other slots showing the same tile, changed to follow the
    /// edit, with their values before.
    mirrored: HashMap<(u16, u32), u8>,
    /// Where a stroke's pixels are mirrored to, with symmetry on.
    mirror: Option<Mirror>,
    /// For the stroke and each mirrored copy, the tile it stays inside,
    /// with `in_tile`.
    clips: Vec<Option<Bounds>>,
}

#[derive(Debug)]
enum LiveKind {
    /// A stroke drawn a mouse sample at a time. `touched` holds each pixel
    /// it touched: its value before the stroke, and how many of the
    /// stroke's dabs cover it now (pixel-perfect takes dabs off again).
    Stroke {
        tip: Vec<Point>,
        path: PixelPath,
        touched: HashMap<u32, (u8, u32)>,
    },
    /// A drawing command shown while the mouse drags, replaced on each
    /// move. `changed` holds each pixel it changed with its value before;
    /// `marked` has a bit set for each of those pixels.
    Preview {
        changed: Vec<(u32, u8)>,
        marked: Vec<u64>,
    },
    /// Pixels lifted off the layer (moving) or pasted, shown at an offset
    /// from where they started until committed or cancelled.
    Float(Box<Float>),
    /// A layer's settings changed by hand (an opacity slider being
    /// dragged), with its settings before.
    Props(Box<LayerProps>),
}

/// What `set_layer` changes; `None` leaves it as it is.
#[derive(Debug, Default)]
struct LayerChange {
    name: Option<String>,
    visible: Option<bool>,
    opacity: Option<u8>,
    blend: Option<Blend>,
    solo: Option<bool>,
    mute: Option<bool>,
    group: Option<Option<u16>>,
}

#[derive(Debug)]
struct Float {
    clip: Clip,
    offset: (i32, i32),
    /// Pixels set to colour 0 by lifting, with their values before.
    lifted: Vec<(u32, u8)>,
    /// Pixels the clip covers now, with their values before it did.
    stamped: Vec<(u32, u8)>,
    selection_before: Option<Arc<Mask>>,
    /// Whether the selection follows the clip (not when a whole layer
    /// with nothing selected is moved).
    selects: bool,
    /// Once scaled or turned freely: the clip as it was before, which
    /// every free transform starts again from, so nothing is lost by
    /// scaling down and up again.
    free: Option<Box<FreeSource>>,
}

#[derive(Debug)]
struct FreeSource {
    clip: Clip,
    /// The clip enlarged for turning, made the first time it turns by an
    /// angle that is not a right angle.
    smooth: Option<Smooth>,
}

/// Where floating pixels come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloatSource {
    /// The selected pixels of the current layer, or the whole layer.
    Lift,
    /// The clipboard, at this place (or where it was copied from).
    Paste { x: Option<i32>, y: Option<i32> },
}

/// One open document and its history.
#[derive(Debug)]
pub struct Session {
    doc: Document,
    history: History,
    /// Where the document was last opened from or saved to.
    path: Option<PathBuf>,
    /// For a document not yet saved: a name to show and to suggest when
    /// saving, such as the PNG it came from.
    untitled: Option<String>,
    /// Whether anything changed since the last open, save or new document.
    unsaved: bool,
    /// An edit being made by hand, if any.
    live: Option<Live>,
    /// What `copy` took, and the palette it was taken with.
    clipboard: Option<(Clip, Palette)>,
    /// What `copy_frame` took.
    frame_clip: Option<animation::FrameClip>,
    /// What drawing on a linked slot does to its tile.
    tile_mode: TileMode,
    /// While set, an edit to a linked slot unlinks it rather than changing
    /// its tile: for merging layers and reshaping.
    unlink_changed: bool,
    /// Slot links to change along with the next step: the links of a layer
    /// flipped or turned whole.
    pending_slots: Option<Vec<SlotChange>>,
    /// What the last step did to tiles, for its summary.
    followed: Option<String>,
    /// The editor's settings (`crate::settings`), and how many times
    /// `set_settings` changed them.
    settings: Map<String, Value>,
    settings_revision: u64,
}

/// A session's clipboards: pixels from `copy` (with the palette they were
/// taken with) and a frame from `copy_frame`.
#[derive(Clone, Debug, Default)]
pub struct Clipboards {
    pixels: Option<(Clip, Palette)>,
    frame: Option<animation::FrameClip>,
}

impl Default for Session {
    /// A 32 by 32 canvas on the starter palette.
    fn default() -> Self {
        Self::new(Document::new(32, 32, Palette::starter()).expect("valid default size"))
    }
}

impl Session {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            history: History::default(),
            path: None,
            untitled: None,
            unsaved: false,
            live: None,
            clipboard: None,
            frame_clip: None,
            tile_mode: TileMode::default(),
            unlink_changed: false,
            pending_slots: None,
            followed: None,
            settings: crate::settings::defaults(),
            settings_revision: 0,
        }
    }

    /// The editor's settings, every one (`crate::settings::SETTINGS`).
    pub fn settings(&self) -> &Map<String, Value> {
        &self.settings
    }

    /// Changes each time `set_settings` runs, so the window can tell an
    /// agent's change from its own.
    pub fn settings_revision(&self) -> u64 {
        self.settings_revision
    }

    /// Replaces the settings with the window's own, without counting it as
    /// a change: the window keeps the session's copy current for agents.
    pub fn put_settings(&mut self, settings: Map<String, Value>) {
        self.settings = settings;
    }

    /// A session for a document recovered after a crash: it saves to
    /// `path` (the file it was opened from, if any) and counts as unsaved.
    pub fn recovered(doc: Document, path: Option<PathBuf>, name: Option<String>) -> Self {
        Self {
            path,
            untitled: name,
            unsaved: true,
            ..Self::new(doc)
        }
    }

    /// The document's name: its file's name, or for a document not saved
    /// yet a suggested name ("Untitled" if there is none).
    pub fn name(&self) -> String {
        match (&self.path, &self.untitled) {
            (Some(p), _) => p
                .file_name()
                .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into()),
            (None, Some(name)) => name.clone(),
            (None, None) => "Untitled".into(),
        }
    }

    /// The name to suggest when saving: the document's name with `.ochre`.
    pub fn file_name(&self) -> String {
        let name = self.name();
        let stem = std::path::Path::new(&name)
            .file_stem()
            .map_or(name.clone(), |s| s.to_string_lossy().into_owned());
        format!("{stem}.ochre")
    }

    /// Where the document was last opened from or saved to.
    pub fn path(&self) -> Option<&std::path::Path> {
        self.path.as_deref()
    }

    /// Whether anything changed since the last open, save or new document.
    pub fn has_unsaved_changes(&self) -> bool {
        self.unsaved
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn history(&self) -> &History {
        &self.history
    }

    /// What `copy` and `copy_frame` hold, to carry to another document.
    pub fn clipboards(&self) -> Clipboards {
        Clipboards {
            pixels: self.clipboard.clone(),
            frame: self.frame_clip.clone(),
        }
    }

    pub fn set_clipboards(&mut self, clipboards: Clipboards) {
        self.clipboard = clipboards.pixels;
        self.frame_clip = clipboards.frame;
    }

    /// Parses and runs a command given by name with JSON arguments.
    ///
    /// Commands that edit the document also accept `"view": true`, which
    /// puts a view of the whole canvas after the change in the outcome's
    /// image.
    pub fn run(&mut self, name: &str, args: &Map<String, Value>) -> Result<Outcome, Error> {
        let edits = command::spec(name).is_some_and(|s| s.effect == Effect::EditsDocument);
        if !(edits && args.contains_key(VIEW_AFTER)) {
            return self.execute(Command::parse(name, args)?);
        }
        let mut args = args.clone();
        let view = match args.remove(VIEW_AFTER) {
            Some(Value::Bool(b)) => b,
            Some(Value::Null) | None => false,
            Some(other) => {
                return Err(Error::invalid(format!(
                    "{name}: \"{VIEW_AFTER}\" must be true or false, not {other}"
                )));
            }
        };
        let mut outcome = self.execute(Command::parse(name, &args)?)?;
        if view {
            outcome.image = self.view(None, None, false, None, true)?.image;
        }
        Ok(outcome)
    }

    /// Runs a parsed command. Any command that may change something ends
    /// a stroke being drawn by hand first, so the stroke stays one step.
    pub fn execute(&mut self, command: Command) -> Result<Outcome, Error> {
        if command::spec(command.name()).is_some_and(|s| s.effect != Effect::ReadOnly) {
            self.commit_live();
        }
        if let Some((points, ink, label)) = command.coverage() {
            let start = command.start();
            return self.paint(label, points, ink, start);
        }
        match command {
            Command::NewDocument {
                width,
                height,
                palette,
                preset,
                tiles,
                frames,
            } => self.new_document(width, height, palette, preset, tiles, frames),
            Command::ResizeCanvas {
                width,
                height,
                anchor,
            } => self.resize_canvas(width, height, anchor),
            Command::DuplicateDocument => self.duplicate_document(),
            Command::Settings => Ok(Outcome {
                summary: format!("The editor's {} settings", self.settings.len()),
                data: Some(Value::Object(self.settings.clone())),
                ..Outcome::default()
            }),
            Command::SetSettings(mut values) => {
                crate::settings::fit_brushes(&self.settings, &mut values)?;
                let said: Vec<String> = values.iter().map(|(k, v)| format!("{k} {v}")).collect();
                self.settings.extend(values);
                self.settings_revision += 1;
                Ok(Outcome::text(format!("Settings: {}", said.join(", "))))
            }
            Command::Keys | Command::SetKey { .. } => Err(Error::state(
                "keyboard shortcuts belong to the Ochre program (ochre mcp, ochre run or the window), not this library session".to_owned(),
            )),
            Command::SwitchDocument { .. } => Err(Error::state(
                "switch_document needs the Ochre window, which keeps documents in tabs; this session holds one document".to_owned(),
            )),
            Command::SetPalette {
                colors,
                preset,
                remap,
            } => {
                let palette = match (colors, preset) {
                    (Some(c), _) => Palette::new(c)?,
                    (None, Some(name)) => Palette::preset(name).expect("checked against PRESETS"),
                    (None, None) => unreachable!("parsing needs one"),
                };
                self.replace_palette("Set palette", palette, remap)
            }
            Command::ImportPalette { path, remap } => {
                let colors = palette_file::read(std::path::Path::new(&path))?;
                self.replace_palette("Import palette", Palette::new(colors)?, remap)
            }
            Command::ExportPalette { path } => {
                palette_file::write(self.doc.palette(), std::path::Path::new(&path))?;
                Ok(Outcome::text(format!(
                    "Palette written to {path}: {} colours",
                    self.doc.palette().len()
                )))
            }
            Command::AddColor { color, at } => self.add_color(color, at),
            Command::DeleteColor {
                index,
                replace_with,
            } => self.delete_color(index, replace_with),
            Command::MoveColor { from, to } => self.move_color(from, to),
            Command::ReplaceColor { from, to } => self.replace_color(from, to),
            Command::SortPalette { by_hue, from, to } => self.sort_palette(by_hue, from, to),
            Command::MergeDuplicateColors => self.merge_duplicate_colors(),
            Command::AddGradient {
                from,
                to,
                steps,
                hue_shift,
            } => self.add_gradient(from, to, steps, hue_shift),
            Command::SetRamp { from, to, on } => {
                let mut palette = self.doc.palette().clone();
                palette.set_ramp(from, to, on)?;
                let (lo, hi) = (from.min(to), from.max(to));
                let summary = if palette == *self.doc.palette() {
                    "Ramps: nothing changed".to_owned()
                } else if on {
                    format!("Colours {lo} to {hi} marked as a ramp")
                } else {
                    format!("Ramps touching colours {lo} to {hi} unmarked")
                };
                self.change_palette(if on { "Mark ramp" } else { "Unmark ramp" }, |p| {
                    *p = palette
                })?;
                Ok(Outcome::text(self.note_transaction(summary)))
            }
            Command::SetColor { index, color } => {
                self.doc.palette().check_index(index)?;
                self.change_palette("Set colour", |p| {
                    p.set(index, color).expect("index checked");
                })?;
                Ok(Outcome::text(self.note_transaction(format!(
                    "Colour {index} set to {}",
                    color.to_hex()
                ))))
            }
            Command::Pixels { .. }
            | Command::Shade { .. }
            | Command::Stroke { .. }
            | Command::Line { .. }
            | Command::Rect { .. }
            | Command::Ellipse { .. } => unreachable!("drawing commands are handled above"),
            Command::Fill {
                x,
                y,
                color,
                contiguous,
                in_tile,
                texture,
            } => self.fill(x, y, color, contiguous, in_tile, texture),
            Command::SetTileGrid { size } => self.set_tile_grid(size),
            Command::ResizeTiles {
                width,
                height,
                scale,
                anchor,
            } => self.resize_tiles(width, height, scale, anchor),
            Command::SetTileMode { mode } => Ok(self.set_tile_mode(mode)),
            Command::SetSymmetry {
                left_right,
                top_bottom,
                diagonal,
                antidiagonal,
                centre,
                middle,
                per_tile,
            } => {
                let now = self.doc.symmetry();
                let wanted = Symmetry {
                    left_right: left_right.unwrap_or(now.left_right),
                    top_bottom: top_bottom.unwrap_or(now.top_bottom),
                    diagonal: diagonal.unwrap_or(now.diagonal),
                    antidiagonal: antidiagonal.unwrap_or(now.antidiagonal),
                    centre: if middle { None } else { centre.or(now.centre) },
                    per_tile: per_tile.unwrap_or(now.per_tile),
                };
                self.set_symmetry(wanted)
            }
            Command::AddTile { x, y, layer, reuse } => self.add_tile(x, y, layer, reuse),
            Command::AddTiles {
                region,
                layer,
                empty,
            } => self.add_tiles(
                region.map_or(SlotRegion::All, SlotRegion::Rect),
                layer,
                empty,
            ),
            Command::PlaceTile {
                tile,
                x,
                y,
                orient,
                layer,
            } => self.place_tile(tile, x, y, orient, layer),
            Command::UnlinkTiles { region, layer } => self.unlink_tiles(region, layer),
            Command::PaintTiles {
                tiles,
                points,
                seed,
                turn,
                mirror,
                layer,
            } => self.paint_tiles(tiles.as_deref(), &points, seed, (turn, mirror), layer),
            Command::SetTileMix {
                tiles,
                clear,
                turn,
                mirror,
            } => self.set_tile_mix(tiles.as_deref(), clear, (turn, mirror)),
            Command::DeleteTile { tile } => self.delete_tile(tile),
            Command::NewTile => self.new_tile(),
            Command::DuplicateTile { tile } => self.duplicate_tile(tile),
            Command::MoveTile { from, to } => self.move_tile(from, to),
            Command::TilePixels {
                tile,
                points,
                color,
            } => self.tile_pixels(tile, &points, color),
            Command::OffsetTile { target, dx, dy } => self.offset_tile(target, dx, dy),
            Command::MergeDuplicateTiles => self.merge_duplicate_tiles(),
            Command::RemoveUnusedTiles => self.remove_unused_tiles(),
            Command::RelinkTiles { layer, empty } => self.relink_tiles(layer, empty),
            Command::ViewTiles {
                tile,
                repeat,
                columns,
                zoom,
            } => self.view_tiles(tile, repeat, columns, zoom),
            Command::AddAnimation {
                name,
                x,
                y,
                frames,
                frame_time,
                speed,
                direction,
            } => self.add_animation(&name, (x, y), frames, frame_time, speed, direction),
            Command::SetAnimation { name, change } => self.set_animation(&name, change),
            Command::DeleteAnimation { name } => self.delete_animation(&name),
            Command::EditFrames { name, edit } => self.edit_frames(&name, edit),
            Command::ViewAnimation { name, zoom, gif } => self.view_animation(&name, zoom, gif),
            Command::ExportGif { path, name, scale } => self.export_gif(&path, &name, scale),
            Command::ExportFrames {
                folder,
                name,
                scale,
            } => self.export_frames(&folder, &name, scale),
            Command::ImportTiles {
                path,
                tile_width,
                tile_height,
                colors,
                empty,
            } => self.import_tiles(&path, (tile_width, tile_height), colors, empty),
            Command::ImportGif { path, name, colors } => {
                self.import_gif(&path, name.as_deref(), colors)
            }
            Command::ImportTileset { path, reuse } => self.import_tileset(&path, reuse),
            Command::ExportTiled { path } => self.export_tiled(&path),
            Command::AddTerrainSet {
                name,
                kind,
                terrains,
            } => self.add_terrain_set(&name, kind, &terrains),
            Command::DeleteTerrainSet { set } => self.delete_terrain_set(&set),
            Command::SetTerrainTile { set, tile, places } => {
                self.set_terrain_tile(&set, tile, places)
            }
            Command::GenerateTerrain {
                name,
                layout,
                x,
                y,
                terrain,
                background,
                place,
                extend,
            } => self.generate_terrain(
                &name,
                layout,
                (x, y),
                (terrain.as_deref(), background.as_deref()),
                place,
                extend,
            ),
            Command::PaintTerrain {
                set,
                terrain,
                points,
                layer,
            } => self.paint_terrain(&set, terrain, &points, layer),
            Command::ExportTileset {
                path,
                columns,
                scale,
            } => self.export_tileset(&path, columns, scale),
            Command::ExportSheet {
                path,
                name,
                scale,
                columns,
            } => self.export_sheet(&path, name.as_deref(), scale, columns),
            Command::CopyFrame { name, frame } => self.copy_frame(&name, frame),
            Command::PasteFrame { name, frame } => self.paste_frame(&name, frame),
            Command::Undo { steps } => self.step_history(steps, true),
            Command::Redo { steps } => self.step_history(steps, false),
            Command::History => {
                let h = &self.history;
                Ok(Outcome {
                    summary: format!(
                        "{} undo steps, {} redo steps",
                        h.undo_depth(),
                        h.redo_depth()
                    ),
                    data: Some(json!({
                        "undo": h.undo_labels().collect::<Vec<_>>(),
                        "redo": h.redo_labels().collect::<Vec<_>>(),
                        "transaction": h.open_transaction(),
                    })),
                    ..Outcome::default()
                })
            }
            Command::BeginTransaction { name } => {
                self.history.begin(&name)?;
                Ok(Outcome::text(format!("Transaction \"{name}\" begun")))
            }
            Command::EndTransaction => {
                let (name, edits, kept) = self.history.end()?;
                Ok(Outcome::text(if kept {
                    format!("Transaction \"{name}\" ended: {edits} edits, one undo step")
                } else {
                    format!("Transaction \"{name}\" ended: nothing changed, no undo step")
                }))
            }
            Command::Info => Ok(self.info()),
            Command::Pick {
                x,
                y,
                all_layers,
                reference,
            } => self.pick(x, y, all_layers, reference),
            Command::SetReference {
                path,
                x,
                y,
                scale,
                opacity,
                above,
                visible,
                fit,
            } => {
                let place = ReferenceChange {
                    x,
                    y,
                    scale,
                    opacity,
                    above,
                    visible,
                    fit,
                };
                self.set_reference(path.as_deref(), place)
            }
            Command::ClearReference => {
                let before = self
                    .doc
                    .reference()
                    .cloned()
                    .ok_or_else(|| Error::state("clear_reference: there is no reference"))?;
                self.apply(
                    "Clear reference",
                    vec![Op::Reference(Box::new([Some(before), None]))],
                );
                Ok(Outcome::text(
                    self.note_transaction("Reference removed".into()),
                ))
            }
            Command::ReadPixels { region } => self.read_pixels(region),
            Command::View {
                zoom,
                region,
                grid,
                palette,
                reference,
            } => self.view(zoom, region, grid, palette.as_deref(), reference),
            Command::ViewScene {
                condition,
                project,
                region,
            } => self.view_scene(condition, project.as_deref(), region),
            Command::ExportPng {
                path,
                scale,
                hidden_layers,
                selection,
            } => self.export_png(&path, scale, hidden_layers, selection),
            Command::SelectRect { rect, mode } => {
                let mask = Mask::rect(self.doc.width(), self.doc.height(), rect);
                self.select("Select rectangle", mask, mode)
            }
            Command::SelectColor {
                x,
                y,
                contiguous,
                mode,
            } => {
                let mask = self.color_mask(x, y, contiguous)?;
                self.select("Select colour", mask, mode)
            }
            Command::SelectAll => {
                let all = Mask::full(self.doc.width(), self.doc.height());
                self.set_selection("Select all", Some(all))
            }
            Command::SelectNone => self.set_selection("Select none", None),
            Command::InvertSelection => {
                let inverted = match self.doc.selection() {
                    Some(m) => {
                        let mut m = m.clone();
                        m.invert();
                        m
                    }
                    None => Mask::full(self.doc.width(), self.doc.height()),
                };
                self.set_selection("Invert selection", Some(inverted))
            }
            Command::MoveSelection { dx, dy } => {
                self.float_begin(FloatSource::Lift)?;
                self.float_to(dx, dy);
                Ok(self.commit_live().expect("a float is live"))
            }
            Command::Flip { vertical } => {
                if vertical {
                    self.transform("Flip vertically", Clip::flip_vertical)
                } else {
                    self.transform("Flip horizontally", Clip::flip_horizontal)
                }
            }
            Command::Rotate => self.transform("Rotate", Clip::rotate_clockwise),
            Command::Transform {
                scale_x,
                scale_y,
                angle,
                pivot,
                shift,
            } => self.free_transform(scale_x, scale_y, angle, pivot, shift),
            Command::Copy { merged } => self.copy(merged),
            Command::Cut => {
                self.copy(false)?;
                self.clear("Cut")
            }
            Command::Paste { x, y } => {
                let (_, note) = self.float_paste(x, y)?;
                let mut outcome = self.commit_live().expect("a float is live");
                outcome.summary.push_str(&note);
                Ok(outcome)
            }
            Command::Clear => self.clear("Clear"),
            Command::CropToSelection => self.crop_to_selection(),
            Command::AddLayer { name } => self.add_layer(name),
            Command::DeleteLayer { layer } => self.delete_layer(layer),
            Command::DuplicateLayer { layer } => self.duplicate_layer(layer),
            Command::MergeDown { layer, keep_links } => self.merge_down(layer, keep_links),
            Command::AddGroup { name, layer } => self.add_group(name, layer),
            Command::SetGroup {
                group,
                name,
                visible,
                opacity,
                solo,
                mute,
                open,
            } => self.set_group(
                group,
                groups::GroupChange {
                    name,
                    visible,
                    opacity,
                    solo,
                    mute,
                    open,
                },
            ),
            Command::DeleteGroup { group } => self.delete_group(group),
            Command::MoveLayer { layer, to } => self.move_layer(layer, to),
            Command::SelectLayer { layer } => {
                self.doc.check_layer(layer)?;
                self.doc.set_current(layer);
                Ok(Outcome::text(format!(
                    "Layer {layer} \"{}\" is now current",
                    self.doc.layers()[layer].props.name
                )))
            }
            Command::SetLayer {
                layer,
                name,
                visible,
                opacity,
                blend,
                solo,
                mute,
                group,
            } => self.set_layer(
                layer,
                LayerChange {
                    name,
                    visible,
                    opacity,
                    blend,
                    solo,
                    mute,
                    group,
                },
            ),
            Command::Save { path } => self.save(path),
            Command::Open { path } => self.open(&path),
        }
    }

    /// Starts a stroke drawn by hand at `at`, on the current layer, and
    /// draws its first dab at once. The stroke is one undo step called
    /// `label` once [`Self::commit_live`] (or any other edit) ends it.
    /// Returns where the canvas changed.
    pub fn stroke_begin(
        &mut self,
        label: &str,
        at: Point,
        ink: Ink,
        pixel_perfect: bool,
    ) -> Result<Vec<Bounds>, Error> {
        self.commit_live();
        self.check_ink(&ink)?;
        let (mirror, clips) = self.mirror_and_clips(&ink, Some(at));
        let size = ink.size.clamp(1, shapes::MAX_BRUSH);
        self.live = Some(Live {
            label: label.to_owned(),
            ink,
            layer: self.doc.current_layer(),
            kind: LiveKind::Stroke {
                tip: shapes::tip(size, ink.shape),
                path: PixelPath::new(pixel_perfect && size == 1),
                touched: HashMap::new(),
            },
            mirrored: HashMap::new(),
            mirror,
            clips,
        });
        Ok(self.stroke_to(at))
    }

    /// Continues the stroke being drawn to `to`, joined by a straight line.
    /// Returns where the canvas changed: nothing if no stroke is being drawn.
    pub fn stroke_to(&mut self, to: Point) -> Vec<Bounds> {
        let Some(live) = self.live.as_mut() else {
            return Vec::new();
        };
        let LiveKind::Stroke { tip, path, touched } = &mut live.kind else {
            return Vec::new();
        };
        let texture = live.ink.texture;
        let mut canvas = LiveCanvas::new(&mut self.doc, live.layer, live.ink, touched);
        canvas.mirror = live.mirror.as_ref();
        canvas.clips = &live.clips;
        path.extend_to(to, |event| match event {
            PathEvent::Added(p) => {
                let p = texture.scattered(p);
                tip.iter().for_each(|d| canvas.add((p.0 + d.0, p.1 + d.1)))
            }
            PathEvent::Removed(p) => {
                let p = texture.scattered(p);
                tip.iter()
                    .for_each(|d| canvas.remove((p.0 + d.0, p.1 + d.1)))
            }
        });
        let mut rects = canvas.damage.rects();
        if !rects.is_empty() {
            self.unsaved = true;
            let w = self.doc.width();
            let changed: Vec<u32> = rects
                .iter()
                .flat_map(|r| {
                    (r.y..r.y + r.height as i32).flat_map(move |y| {
                        (r.x..r.x + r.width as i32).map(move |x| y as u32 * w + x as u32)
                    })
                })
                .collect();
            rects.extend(self.mirror_live(changed));
        }
        rects
    }

    /// Where the stroke being drawn has reached, if one is.
    pub fn stroke_at(&self) -> Option<Point> {
        match &self.live.as_ref()?.kind {
            LiveKind::Stroke { path, .. } => path.last(),
            LiveKind::Preview { .. } | LiveKind::Float(_) | LiveKind::Props(_) => None,
        }
    }

    /// Shows what a drawing command would do, on the canvas, in place of the
    /// last preview: a shape following the mouse. It becomes one undo step,
    /// exactly as if the command had run, when [`Self::commit_live`] (or any
    /// other edit) ends it. Returns where the canvas changed since the last
    /// preview, which is little when a shape moves a little.
    pub fn preview(&mut self, command: &Command) -> Result<Vec<Bounds>, Error> {
        let (points, ink, label) = command
            .coverage()
            .ok_or_else(|| Error::invalid(format!("{} does not draw", command.name())))?;
        self.check_ink(&ink)?;
        let continuing = self.live.as_ref().is_some_and(|l| {
            matches!(l.kind, LiveKind::Preview { .. }) && l.layer == self.doc.current_layer()
        });
        if !continuing {
            self.commit_live();
            let cells = self.doc.pixels().len();
            self.live = Some(Live {
                label: String::new(),
                ink,
                layer: self.doc.current_layer(),
                kind: LiveKind::Preview {
                    changed: Vec::new(),
                    marked: vec![0; cells.div_ceil(64)],
                },
                mirrored: HashMap::new(),
                mirror: None,
                clips: Vec::new(),
            });
        }
        let (w, h) = (self.doc.width() as i32, self.doc.height() as i32);
        let placed = self.mirrored_points(points, &ink, command.start());
        let live = self.live.as_mut().expect("just made");
        let shown = live.ink.color;
        live.label = label.to_owned();
        live.ink = ink;
        let LiveKind::Preview { changed, marked } = &mut live.kind else {
            unreachable!("checked above")
        };
        let (pixels, mask) = self.doc.layer_and_selection_mut(live.layer);
        let is_marked = |marked: &[u64], i: usize| marked[i / 64] & (1 << (i % 64)) != 0;
        let mut damage = Damage::default();

        // Put back the last preview, still marked, then draw the new one.
        let before = std::mem::take(changed);
        for &(i, value) in &before {
            pixels[i as usize] = value;
        }
        for ((x, y), clip) in placed {
            if x < 0 || y < 0 || x >= w || y >= h || !inside(clip, x, y) {
                continue;
            }
            let i = (y * w + x) as usize;
            let now = pixels[i];
            if now == ink.color
                || ink.only.is_some_and(|o| o != now)
                || mask.is_some_and(|m| !m.has(i))
            {
                continue;
            }
            pixels[i] = ink.color;
            changed.push((i as u32, now));
            // A pixel the last preview showed in this colour has not changed.
            if !is_marked(marked, i) || shown != ink.color {
                damage.add(x, y);
            }
        }
        // Pixels of the last preview that now show something else.
        for &(i, _) in &before {
            let i = i as usize;
            if pixels[i] != shown {
                damage.add(i as i32 % w, i as i32 / w);
            }
            marked[i / 64] &= !(1 << (i % 64));
        }
        for &(i, _) in changed.iter() {
            marked[i as usize / 64] |= 1 << (i % 64);
        }
        let rects = damage.rects();
        if !rects.is_empty() {
            self.unsaved = true;
        }
        Ok(rects)
    }

    /// Abandons the edit being made by hand, putting the canvas back as it
    /// was. Returns where the canvas changed.
    pub fn cancel_live(&mut self) -> Vec<Bounds> {
        let Some(live) = self.live.take() else {
            return Vec::new();
        };
        let live = match live.kind {
            LiveKind::Float(float) => return self.cancel_float(live.layer, *float),
            LiveKind::Props(before) => {
                self.doc.layer_mut(live.layer).props = *before;
                return vec![self.whole()];
            }
            _ => live,
        };
        let w = self.doc.width() as i32;
        let pixels = self.doc.layer_mut(live.layer).pixels_mut();
        let mut damage = Damage::default();
        let mut put_back = |i: u32, value: u8| {
            if pixels[i as usize] != value {
                pixels[i as usize] = value;
                damage.add(i as i32 % w, i as i32 / w);
            }
        };
        match live.kind {
            LiveKind::Stroke { touched, .. } => {
                touched.into_iter().for_each(|(i, (v, _))| put_back(i, v))
            }
            LiveKind::Preview { changed, .. } => {
                changed.into_iter().for_each(|(i, v)| put_back(i, v))
            }
            LiveKind::Float(_) | LiveKind::Props(_) => unreachable!("handled above"),
        }
        // Then the slots that followed it, which hold the first values.
        for ((l, i), v) in live.mirrored {
            let pixels = self.doc.layer_mut(l as usize).pixels_mut();
            if pixels[i as usize] != v {
                pixels[i as usize] = v;
                damage.add(i as i32 % w, i as i32 / w);
            }
        }
        damage.rects()
    }

    /// Ends the edit being made by hand, recording it as one undo step.
    /// Returns what it did, or `None` if none was being made.
    pub fn commit_live(&mut self) -> Option<Outcome> {
        let mut live = self.live.take()?;
        let mut mirrored = std::mem::take(&mut live.mirrored);
        let befores: Vec<(u32, u8)> = match live.kind {
            LiveKind::Stroke { touched, .. } => {
                touched.into_iter().map(|(i, (v, _))| (i, v)).collect()
            }
            LiveKind::Preview { changed, .. } => changed,
            LiveKind::Float(float) => {
                return Some(self.commit_float(&live.label, live.layer, *float));
            }
            LiveKind::Props(before) => {
                let after = self.doc.layers()[live.layer].props.clone();
                return Some(self.record_props(live.layer, *before, after));
            }
        };
        let pixels = self.doc.layers()[live.layer].pixels();
        let layer = live.layer as u16;
        let mut changes: Vec<PixelChange> = befores
            .into_iter()
            .map(|(i, before)| {
                // A pixel that followed another slot before the stroke
                // reached it was this before the edit.
                (i, mirrored.remove(&(layer, i)).unwrap_or(before))
            })
            .filter(|&(i, before)| pixels[i as usize] != before)
            .map(|(i, before)| PixelChange {
                index: i,
                layer,
                before,
                after: pixels[i as usize],
            })
            .collect();
        changes.sort_unstable_by_key(|c| c.index);
        let w = self.doc.width();
        let mut area = Area::default();
        for c in &changes {
            area.add((c.index % w) as i32, (c.index / w) as i32);
        }
        let change = Change {
            changed: changes.len(),
            outside: 0,
            bounds: area.bounds(),
        };
        // Other slots showing the same tile, which followed the edit.
        for ((l, i), before) in mirrored {
            let after = self.doc.layers()[l as usize].pixels()[i as usize];
            if after != before {
                changes.push(PixelChange {
                    index: i,
                    layer: l,
                    before,
                    after,
                });
            }
        }
        Some(self.finish(&live.label, (changes, change)))
    }

    /// Sets the mirror axes drawing follows; saved with the document, but
    /// not an undo step (like a guide).
    pub fn set_symmetry(&mut self, symmetry: Symmetry) -> Result<Outcome, Error> {
        let (w, h, grid) = (self.doc.width(), self.doc.height(), self.doc.grid());
        if symmetry.is_on() || symmetry.per_tile {
            symmetry.check(w, h, grid)?;
        }
        if symmetry != self.doc.symmetry() {
            self.doc.set_symmetry(symmetry);
            self.unsaved = true;
        }
        Ok(Outcome {
            summary: format!("Symmetry: {}", symmetry.describe(w, h, grid)),
            data: Some(self.symmetry_json()),
            ..Outcome::default()
        })
    }

    /// The symmetry settings, for `info` and `set_symmetry`.
    fn symmetry_json(&self) -> Value {
        let s = self.doc.symmetry();
        let region = s.region(self.doc.width(), self.doc.height(), self.doc.grid());
        let (x, y) = region.map_or((0, 0), |r| s.centre_in(r));
        json!({
            "left_right": s.left_right,
            "top_bottom": s.top_bottom,
            "diagonal": s.diagonal,
            "antidiagonal": s.antidiagonal,
            "x": x as f64 / 2.0,
            "y": y as f64 / 2.0,
            "per_tile": s.per_tile,
        })
    }

    /// With symmetry on, where an edit starting at `start` is mirrored
    /// to; and for the edit and each copy, with `in_tile`, the slot it
    /// stays in: the one holding its own starting point.
    fn mirror_and_clips(
        &self,
        ink: &Ink,
        start: Option<Point>,
    ) -> (Option<Mirror>, Vec<Option<Bounds>>) {
        let mirror = self.doc.mirror();
        let count = mirror.as_ref().map_or(1, Mirror::count);
        let slot_of = |p: Point| {
            self.doc
                .slot_at(p.0, p.1)
                .and_then(|s| self.doc.slot_bounds(s))
        };
        let clips = (0..count)
            .map(|k| {
                let start = start.filter(|_| ink.in_tile)?;
                self.doc.grid()?;
                match (&mirror, k) {
                    (_, 0) => slot_of(start),
                    // A copy whose start is off the canvas has no tile to
                    // stay in, so it draws nothing.
                    (Some(m), k) => Some(m.image(k, start).and_then(slot_of).unwrap_or(Bounds {
                        x: 0,
                        y: 0,
                        width: 0,
                        height: 0,
                    })),
                    (None, _) => None,
                }
            })
            .collect();
        (mirror, clips)
    }

    /// `points` and, with symmetry on, their mirror images, each once,
    /// with the tile each stays in (with `in_tile`).
    fn mirrored_points(
        &self,
        points: Vec<Point>,
        ink: &Ink,
        start: Option<Point>,
    ) -> Vec<(Point, Option<Bounds>)> {
        let (mirror, clips) = self.mirror_and_clips(ink, start);
        let Some(m) = mirror else {
            return points.into_iter().map(|p| (p, clips[0])).collect();
        };
        let mut seen = HashSet::new();
        let mut placed = Vec::with_capacity(points.len() * m.count());
        for p in points {
            for (k, q) in m.images(p).iter() {
                if seen.insert(q) {
                    placed.push((q, clips[k]));
                }
            }
        }
        placed
    }

    fn check_ink(&self, ink: &Ink) -> Result<(), Error> {
        self.doc.palette().check_index(ink.color)?;
        if let Some(only) = ink.only {
            self.doc.palette().check_index(only)?;
        }
        if let Some(other) = ink.texture.dither.and_then(|d| d.other) {
            self.doc.palette().check_index(other)?;
        }
        Ok(())
    }

    /// Ends a transaction an agent left open, so the owner's edits do not
    /// join it. Its edits stay one undo step. Returns its name, if one was
    /// open.
    pub fn take_over(&mut self) -> Option<String> {
        self.history.open_transaction()?;
        self.history.end().ok().map(|(name, _, _)| name)
    }

    /// Lifts the selected pixels of the current layer (the whole layer
    /// when nothing is selected), or pastes the clipboard, as pixels that
    /// float on the canvas: [`Self::float_to`] moves them,
    /// [`Self::float_transform`] flips or turns them, and
    /// [`Self::commit_live`] puts them down as one undo step ("Move" or
    /// "Paste"). Returns where the canvas changed.
    pub fn float_begin(&mut self, source: FloatSource) -> Result<Vec<Bounds>, Error> {
        match source {
            FloatSource::Lift => self.float_lift(),
            FloatSource::Paste { x, y } => self.float_paste(x, y).map(|(rects, _)| rects),
        }
    }

    fn float_lift(&mut self) -> Result<Vec<Bounds>, Error> {
        self.commit_live();
        let clip = self.take_clip(false)?;
        let layer = self.doc.current_layer();
        let w = self.doc.width() as i32;
        let selection_before = self.doc.selection_shared();
        let pixels = self.doc.layer_mut(layer).pixels_mut();
        let mut lifted = Vec::new();
        for (x, y, v) in clip.points() {
            if v != 0 {
                let i = (y * w + x) as u32;
                lifted.push((i, v));
                pixels[i as usize] = 0;
            }
        }
        let selects = selection_before.is_some();
        self.start_float("Move", clip, lifted, selection_before, selects)
    }

    /// Pastes the clipboard as floating pixels. Also returns a note on any
    /// colours that had to change to fit the palette.
    fn float_paste(
        &mut self,
        x: Option<i32>,
        y: Option<i32>,
    ) -> Result<(Vec<Bounds>, String), Error> {
        self.commit_live();
        let (clip, palette) = self
            .clipboard
            .as_ref()
            .ok_or_else(|| Error::state("nothing to paste; copy something first"))?;
        let (mut clip, changed) = fit_clip(clip, palette, self.doc.palette());
        clip.x = x.unwrap_or(clip.x);
        clip.y = y.unwrap_or(clip.y);
        let note = match changed {
            0 => String::new(),
            1 => " (1 colour became the nearest palette colour)".into(),
            n => format!(" ({n} colours became the nearest palette colours)"),
        };
        let before = self.doc.selection_shared();
        let rects = self.start_float("Paste", clip, Vec::new(), before, true)?;
        Ok((rects, note))
    }

    fn start_float(
        &mut self,
        label: &str,
        clip: Clip,
        lifted: Vec<(u32, u8)>,
        selection_before: Option<Arc<Mask>>,
        selects: bool,
    ) -> Result<Vec<Bounds>, Error> {
        let rect = clip_bounds(&clip, (0, 0));
        self.live = Some(Live {
            label: label.to_owned(),
            ink: Ink::color(0),
            layer: self.doc.current_layer(),
            kind: LiveKind::Float(Box::new(Float {
                clip,
                offset: (0, 0),
                lifted,
                stamped: Vec::new(),
                selection_before,
                selects,
                free: None,
            })),
            mirrored: HashMap::new(),
            mirror: None,
            clips: Vec::new(),
        });
        let mut rects = self.restamp(None, None);
        rects.extend(self.on_canvas(rect));
        Ok(rects)
    }

    /// Moves the floating pixels to `dx`, `dy` from where they started.
    /// Returns where the canvas changed; nothing if none are floating.
    pub fn float_to(&mut self, dx: i32, dy: i32) -> Vec<Bounds> {
        self.restamp(Some((dx, dy)), None)
    }

    /// Flips or turns the floating pixels where they are.
    pub fn float_transform(&mut self, change: fn(&mut Clip)) -> Vec<Bounds> {
        self.restamp(
            None,
            Some(&mut |f: &mut Float| {
                // A flip or turn starts a later free transform afresh.
                f.free = None;
                change(&mut f.clip);
            }),
        )
    }

    /// Scales and turns the floating pixels freely. `t` maps
    /// them as they were before the first free transform, wherever they
    /// had been moved to, so each call replaces the last rather than
    /// adding to it. The undo step is called "Transform". Returns where
    /// the canvas changed; nothing if none are floating.
    pub fn float_free_transform(&mut self, t: &FreeTransform) -> Vec<Bounds> {
        if let Some(live) = self.live.as_mut()
            && matches!(live.kind, LiveKind::Float(_))
        {
            live.label = "Transform".into();
        }
        let t = *t;
        self.restamp(
            None,
            Some(&mut |f: &mut Float| {
                let free = f.free.get_or_insert_with(|| {
                    let mut clip = f.clip.clone();
                    clip.x += f.offset.0;
                    clip.y += f.offset.1;
                    Box::new(FreeSource { clip, smooth: None })
                });
                f.offset = (0, 0);
                if !t.right_angle() && free.smooth.is_none() {
                    free.smooth = Some(Smooth::new(&free.clip));
                }
                f.clip = transform::apply(&free.clip, free.smooth.as_ref(), &t);
            }),
        )
    }

    /// Where the floating pixels are as they were before any free
    /// transform: what a free transform maps.
    pub fn float_free_bounds(&self) -> Option<Bounds> {
        let LiveKind::Float(f) = &self.live.as_ref()?.kind else {
            return None;
        };
        Some(match &f.free {
            Some(free) => clip_bounds(&free.clip, (0, 0)),
            None => clip_bounds(&f.clip, f.offset),
        })
    }

    /// Changes a layer's settings by hand, as a slider is dragged: shown at
    /// once, and one undo step ("Layer settings") however many changes come
    /// before [`Self::commit_live`]; [`Self::cancel_live`] puts them back.
    /// Returns where the canvas changed.
    pub fn adjust_layer(&mut self, layer: usize, props: LayerProps) -> Result<Vec<Bounds>, Error> {
        self.doc.check_layer(layer)?;
        let continuing = self
            .live
            .as_ref()
            .is_some_and(|l| matches!(l.kind, LiveKind::Props(_)) && l.layer == layer);
        if !continuing {
            self.commit_live();
            let before = self.doc.layers()[layer].props.clone();
            self.live = Some(Live {
                label: "Layer settings".into(),
                ink: Ink::color(0),
                layer,
                kind: LiveKind::Props(Box::new(before)),
                mirrored: HashMap::new(),
                mirror: None,
                clips: Vec::new(),
            });
        }
        if self.doc.layers()[layer].props == props {
            return Ok(Vec::new());
        }
        self.doc.layer_mut(layer).props = props;
        self.unsaved = true;
        Ok(vec![self.whole()])
    }

    /// The whole canvas, as bounds.
    fn whole(&self) -> Bounds {
        Bounds {
            x: 0,
            y: 0,
            width: self.doc.width(),
            height: self.doc.height(),
        }
    }

    /// Records a layer's settings changing, if they did.
    fn record_props(&mut self, index: usize, before: LayerProps, after: LayerProps) -> Outcome {
        let summary = describe_layer(index, &after, &self.doc.layers()[index].view);
        if before != after {
            self.record(Step::new(
                "Layer settings",
                vec![Op::LayerProps {
                    index,
                    before,
                    after,
                }],
            ));
        }
        Outcome::text(self.note_transaction(summary))
    }

    /// How far the floating pixels have moved, if any are floating.
    pub fn floating(&self) -> Option<(i32, i32)> {
        match &self.live.as_ref()?.kind {
            LiveKind::Float(f) => Some(f.offset),
            _ => None,
        }
    }

    /// Takes the floating pixels up and puts them down again, after
    /// moving or changing them. Fully transparent pixels let what is
    /// underneath show.
    fn restamp(
        &mut self,
        offset: Option<(i32, i32)>,
        change: Option<&mut dyn FnMut(&mut Float)>,
    ) -> Vec<Bounds> {
        let clear: Vec<bool> = self
            .doc
            .palette()
            .colors()
            .iter()
            .map(|c| c.a == 0)
            .collect();
        let (w, h) = (self.doc.width() as i32, self.doc.height() as i32);
        let Some(live) = self.live.as_mut() else {
            return Vec::new();
        };
        let LiveKind::Float(float) = &mut live.kind else {
            return Vec::new();
        };
        let old = clip_bounds(&float.clip, float.offset);
        let pixels = self.doc.layer_mut(live.layer).pixels_mut();
        for &(i, v) in float.stamped.iter().rev() {
            pixels[i as usize] = v;
        }
        float.stamped.clear();
        if let Some(offset) = offset {
            float.offset = offset;
        }
        if let Some(change) = change {
            change(float);
        }
        let (dx, dy) = float.offset;
        let mut mask = float.selects.then(|| Mask::empty(w as u32, h as u32));
        for (x, y, v) in float.clip.points() {
            let (x, y) = (x + dx, y + dy);
            if x < 0 || y < 0 || x >= w || y >= h {
                continue;
            }
            let i = (y * w + x) as usize;
            if let Some(m) = &mut mask {
                m.set(i, true);
            }
            if clear.get(v as usize).copied().unwrap_or(false) {
                continue;
            }
            float.stamped.push((i as u32, pixels[i]));
            pixels[i] = v;
        }
        let new = clip_bounds(&float.clip, float.offset);
        if let Some(m) = mask {
            self.doc.set_selection((!m.is_empty()).then(|| Arc::new(m)));
        }
        self.unsaved = true;
        self.on_canvas(old)
            .into_iter()
            .chain(self.on_canvas(new))
            .collect()
    }

    /// The part of `rect` on the canvas, if any.
    fn on_canvas(&self, rect: Bounds) -> Option<Bounds> {
        let (w, h) = (self.doc.width() as i32, self.doc.height() as i32);
        let (x0, y0) = (rect.x.max(0), rect.y.max(0));
        let x1 = (rect.x + rect.width as i32).min(w);
        let y1 = (rect.y + rect.height as i32).min(h);
        (x0 < x1 && y0 < y1).then(|| Bounds {
            x: x0,
            y: y0,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        })
    }

    fn cancel_float(&mut self, layer: usize, float: Float) -> Vec<Bounds> {
        let pixels = self.doc.layer_mut(layer).pixels_mut();
        for &(i, v) in float.stamped.iter().rev() {
            pixels[i as usize] = v;
        }
        for &(i, v) in &float.lifted {
            pixels[i as usize] = v;
        }
        self.doc.set_selection(float.selection_before);
        let mut rects: Vec<Bounds> = self
            .on_canvas(clip_bounds(&float.clip, float.offset))
            .into_iter()
            .collect();
        let w = self.doc.width();
        let mut area = Area::default();
        for &(i, _) in &float.lifted {
            area.add((i % w) as i32, (i / w) as i32);
        }
        rects.extend(area.bounds());
        rects
    }

    fn commit_float(&mut self, label: &str, layer: usize, float: Float) -> Outcome {
        let mut before: HashMap<u32, u8> =
            HashMap::with_capacity(float.lifted.len() + float.stamped.len());
        for &(i, v) in &float.lifted {
            before.insert(i, v);
        }
        for &(i, v) in &float.stamped {
            before.entry(i).or_insert(v);
        }
        let pixels = self.doc.layers()[layer].pixels();
        let mut changes: Vec<PixelChange> = before
            .into_iter()
            .filter(|&(i, v)| pixels[i as usize] != v)
            .map(|(i, v)| PixelChange {
                index: i,
                layer: layer as u16,
                before: v,
                after: pixels[i as usize],
            })
            .collect();
        changes.sort_unstable_by_key(|c| c.index);
        let w = self.doc.width();
        let mut area = Area::default();
        for c in &changes {
            area.add((c.index % w) as i32, (c.index / w) as i32);
        }
        let change = Change {
            changed: changes.len(),
            outside: 0,
            bounds: area.bounds(),
        };
        let after = self.doc.selection_shared();
        let mut ops = vec![Op::Pixels(changes)];
        if float.selection_before.as_deref() != after.as_deref() {
            ops.push(Op::Selection {
                before: float.selection_before,
                after,
            });
        }
        self.record(Step::new(label, ops));
        let summary = match change.changed {
            0 => format!("{label}: nothing changed"),
            1 => format!("{label}: 1 pixel changed"),
            n => format!("{label}: {n} pixels changed"),
        };
        Outcome {
            summary: self.note_transaction(summary),
            change: Some(change),
            ..Outcome::default()
        }
    }

    /// Flips or turns the selected pixels (or the layer) in place.
    fn transform(&mut self, label: &str, change: fn(&mut Clip)) -> Result<Outcome, Error> {
        // A whole tiled layer turns its links with it; a turn that does
        // not keep slots whole unlinks the slots it changes.
        let layer = self.doc.current_layer();
        let whole = self.doc.selection().is_none() && self.doc.layers()[layer].has_links();
        if whole {
            let turn = match label {
                "Flip horizontally" => Orient::new(0, true),
                "Flip vertically" => Orient::new(2, true),
                _ => Orient::new(1, false),
            };
            match self.turned_links(layer, turn) {
                Some(changes) => self.pending_slots = Some(changes),
                None => self.unlink_changed = true,
            }
        }
        let result = self.transform_pixels(label, change);
        self.pending_slots = None;
        self.unlink_changed = false;
        result
    }

    /// The `transform` command: lifts, scales and turns, and puts down.
    fn free_transform(
        &mut self,
        scale_x: f64,
        scale_y: f64,
        angle: f64,
        pivot: (Option<f64>, Option<f64>),
        shift: (f64, f64),
    ) -> Result<Outcome, Error> {
        let layer = self.doc.current_layer();
        // A whole tiled layer scaled or turned no longer matches its tiles.
        self.unlink_changed =
            self.doc.selection().is_none() && self.doc.layers()[layer].has_links();
        let lifted = self.float_lift();
        if let Err(e) = lifted {
            self.unlink_changed = false;
            return Err(e);
        }
        let b = self.float_free_bounds().expect("a float is live");
        let t = FreeTransform {
            scale_x,
            scale_y,
            angle,
            pivot: (
                pivot.0.unwrap_or(b.x as f64 + b.width as f64 / 2.0),
                pivot.1.unwrap_or(b.y as f64 + b.height as f64 / 2.0),
            ),
            shift,
        };
        self.float_free_transform(&t);
        let mut outcome = self.commit_live().expect("a float is live");
        self.unlink_changed = false;
        outcome.summary = format!("{} ({})", outcome.summary, describe_transform(&t));
        Ok(outcome)
    }

    fn transform_pixels(&mut self, label: &str, change: fn(&mut Clip)) -> Result<Outcome, Error> {
        self.float_lift()?;
        self.float_transform(change);
        if let Some(live) = self.live.as_mut() {
            live.label = label.to_owned();
        }
        Ok(self.commit_live().expect("a float is live"))
    }

    /// The selected pixels of the current layer, or of what all visible
    /// layers show together (`merged`); the whole canvas when nothing is
    /// selected.
    fn take_clip(&self, merged: bool) -> Result<Clip, Error> {
        let d = &self.doc;
        let (w, h) = (d.width(), d.height());
        let selection = d.selection();
        let rect = match selection {
            Some(m) => m
                .bounds()
                .ok_or_else(|| Error::state("the selection is empty"))?,
            None => Bounds {
                x: 0,
                y: 0,
                width: w,
                height: h,
            },
        };
        let palette = d.palette().colors();
        let shown: Vec<&Layer> = d
            .shown_layers()
            .into_iter()
            .rev()
            .map(|i| &d.layers()[i])
            .collect();
        let current = d.pixels();
        let value = |i: usize| -> u8 {
            if !merged {
                return current[i];
            }
            shown
                .iter()
                .map(|l| l.pixels()[i])
                .find(|&v| palette.get(v as usize).is_some_and(|c| c.a > 0))
                .unwrap_or(0)
        };
        let mut pixels = Vec::with_capacity(rect.width as usize * rect.height as usize);
        for y in rect.y..rect.y + rect.height as i32 {
            for x in rect.x..rect.x + rect.width as i32 {
                let i = y as usize * w as usize + x as usize;
                pixels.push(selection.is_none_or(|m| m.has(i)).then(|| value(i)));
            }
        }
        Ok(Clip {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            pixels,
        })
    }

    fn copy(&mut self, merged: bool) -> Result<Outcome, Error> {
        let clip = self.take_clip(merged)?;
        let count = clip.pixels.iter().flatten().count();
        let summary = format!(
            "Copied {count} pixels{}, within {}x{} at ({}, {})",
            if merged { " of all visible layers" } else { "" },
            clip.width,
            clip.height,
            clip.x,
            clip.y
        );
        self.clipboard = Some((clip, self.doc.palette().clone()));
        Ok(Outcome::text(summary))
    }

    /// The clipboard as a picture, transparent where nothing was taken.
    pub fn clipboard_image(&self) -> Option<Image> {
        let (clip, palette) = self.clipboard.as_ref()?;
        let rgba = clip
            .pixels
            .iter()
            .flat_map(|p| match p.and_then(|v| palette.get(v)) {
                Some(c) => [c.r, c.g, c.b, c.a],
                None => [0, 0, 0, 0],
            })
            .collect();
        Some(Image {
            width: clip.width,
            height: clip.height,
            rgba,
        })
    }

    /// Puts a picture from elsewhere on the clipboard, each colour turned
    /// into the nearest palette colour; fully transparent pixels are left
    /// out. Returns how many of its colours were not in the palette.
    pub fn set_clipboard_image(&mut self, image: &Image) -> usize {
        let palette = self.doc.palette().clone();
        let mut seen: HashMap<[u8; 4], u8> = HashMap::new();
        let mut missing = 0;
        let pixels = image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| {
                if c[3] == 0 {
                    return None;
                }
                let key = [c[0], c[1], c[2], c[3]];
                Some(*seen.entry(key).or_insert_with(|| {
                    let (index, exact) = nearest(&palette, key);
                    if !exact {
                        missing += 1;
                    }
                    index
                }))
            })
            .collect();
        let clip = Clip {
            x: 0,
            y: 0,
            width: image.width,
            height: image.height,
            pixels,
        };
        self.clipboard = Some((clip, palette));
        missing
    }

    /// Sets the selected pixels of the current layer to colour 0.
    fn clear(&mut self, label: &str) -> Result<Outcome, Error> {
        if self.doc.selection().is_none() {
            return Err(Error::state(format!(
                "{}: nothing is selected",
                label.to_lowercase()
            )));
        }
        let mut rec = Recorder::new(&mut self.doc);
        if let Some(mask) = rec.mask {
            for i in mask.indices() {
                rec.set(i, 0);
            }
        }
        let result = rec.finish();
        Ok(self.finish(label, result))
    }

    fn crop_to_selection(&mut self) -> Result<Outcome, Error> {
        let rect = self
            .doc
            .selection()
            .and_then(Mask::bounds)
            .ok_or_else(|| Error::state("crop to selection: nothing is selected"))?;
        // A tiled document is cropped to whole tiles.
        let rect = match self.doc.grid() {
            Some(g) => {
                let (tw, th) = (g.tile_width as i32, g.tile_height as i32);
                let (x0, y0) = (rect.x / tw * tw, rect.y / th * th);
                let x1 = (rect.x + rect.width as i32 + tw - 1) / tw * tw;
                let y1 = (rect.y + rect.height as i32 + th - 1) / th * th;
                Bounds {
                    x: x0,
                    y: y0,
                    width: (x1 - x0) as u32,
                    height: (y1 - y0) as u32,
                }
            }
            None => rect,
        };
        let (w, h) = (self.doc.width(), self.doc.height());
        let before = Box::new(self.doc.canvas());
        let after = Box::new(self.doc.cropped(rect));
        let selection = self.doc.selection_shared();
        let mut ops = vec![
            Op::Selection {
                before: selection,
                after: None,
            },
            Op::Canvas { before, after },
        ];
        ops.extend(self.shift_reference(-rect.x, -rect.y));
        self.apply("Crop to selection", ops);
        Ok(Outcome::text(self.note_transaction(format!(
            "Cropped the canvas from {w}x{h} to {}x{} at ({}, {})",
            rect.width, rect.height, rect.x, rect.y
        ))))
    }

    /// Pixels of the colour at (x, y) on the current layer: those joined
    /// to it side by side, or all of them.
    fn color_mask(&self, x: i32, y: i32, contiguous: bool) -> Result<Mask, Error> {
        let d = &self.doc;
        let (w, h) = (d.width(), d.height());
        let target = d
            .get(x, y)
            .ok_or_else(|| Error::invalid(format!("({x}, {y}) is outside the {w}x{h} canvas")))?;
        let px = d.pixels();
        if !contiguous {
            return Ok(Mask::from_fn(w, h, |i| px[i] == target));
        }
        let mut mask = Mask::empty(w, h);
        let mut stack = vec![(x, y)];
        while let Some((x, y)) = stack.pop() {
            if !d.contains(x, y) {
                continue;
            }
            let i = y as usize * w as usize + x as usize;
            if mask.has(i) || px[i] != target {
                continue;
            }
            mask.set(i, true);
            stack.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
        }
        Ok(mask)
    }

    /// Combines `mask` with the selection as `mode` says.
    fn select(&mut self, label: &str, mask: Mask, mode: &str) -> Result<Outcome, Error> {
        let combined = match (mode, self.doc.selection()) {
            ("add", Some(current)) => {
                let mut m = current.clone();
                m.add(&mask);
                m
            }
            ("subtract", Some(current)) => {
                let mut m = current.clone();
                m.subtract(&mask);
                m
            }
            ("subtract", None) => Mask::empty(mask.width(), mask.height()),
            _ => mask,
        };
        self.set_selection(label, (!combined.is_empty()).then_some(combined))
    }

    fn set_selection(&mut self, label: &str, after: Option<Mask>) -> Result<Outcome, Error> {
        let before = self.doc.selection_shared();
        if before.as_deref() != after.as_ref() {
            let after = after.map(Arc::new);
            self.apply(label, vec![Op::Selection { before, after }]);
        }
        let summary = match self.doc.selection() {
            Some(m) => {
                let b = m.bounds().expect("not empty");
                format!(
                    "Selected {} pixels, within {}x{} at ({}, {})",
                    m.count(),
                    b.width,
                    b.height,
                    b.x,
                    b.y
                )
            }
            None => "Nothing selected".into(),
        };
        Ok(Outcome {
            summary: self.note_transaction(summary),
            change: Some(Change::default()),
            ..Outcome::default()
        })
    }

    fn new_document(
        &mut self,
        width: u32,
        height: u32,
        palette: Option<Vec<crate::Rgba>>,
        preset: Option<&str>,
        tiles: Option<(u32, u32)>,
        frames: Option<usize>,
    ) -> Result<Outcome, Error> {
        if let Some(name) = self.history.open_transaction() {
            return Err(Error::state(format!(
                "cannot start a new document while transaction \"{name}\" is open"
            )));
        }
        if let Some(n) = frames {
            let Some((tw, th)) = tiles else {
                return Err(Error::invalid(
                    "new_document: \"frames\" makes an animated sprite, so give tile_width and tile_height (the frame size) too",
                ));
            };
            let slots = (width / tw.max(1)) as usize * (height / th.max(1)) as usize;
            if n > slots {
                return Err(Error::invalid(format!(
                    "new_document: {n} frames need {n} tiles, and a {width}x{height} canvas holds {slots} of {tw}x{th}; for a strip make it {}x{th}",
                    tw as usize * n
                )));
            }
        }
        let palette = match (palette, preset) {
            (Some(_), Some(_)) => {
                return Err(Error::invalid(
                    "give either \"palette\" or \"preset\", not both",
                ));
            }
            (Some(colors), None) => Palette::new(colors)?,
            (None, Some(name)) => Palette::preset(name).expect("checked against PRESETS"),
            (None, None) => Palette::starter(),
        };
        let colors = palette.len();
        let grid = tiles
            .map(|(tw, th)| crate::tiles::Grid::new(tw, th, width, height))
            .transpose()?;
        self.doc = Document::new(width, height, palette)?;
        if grid.is_some() {
            let mut canvas = self.doc.canvas();
            canvas.grid = grid;
            if let Some(n) = frames {
                canvas.animations = vec![crate::Animation::new(
                    SPRITE_ANIMATION,
                    0,
                    n,
                    crate::animation::FRAME_MS,
                )];
            }
            self.doc.set_canvas(&canvas);
        }
        self.history = History::default();
        self.path = None;
        self.untitled = None;
        self.unsaved = false;
        let tiled = grid.map_or(String::new(), |g| {
            format!(
                " in {}x{} tiles ({} across, {} down)",
                g.tile_width,
                g.tile_height,
                g.columns(width),
                g.rows(height)
            )
        });
        let sprite = frames.map_or(String::new(), |n| {
            format!(", an animated sprite of {n} frames (\"{SPRITE_ANIMATION}\")")
        });
        Ok(Outcome::text(format!(
            "New {width}x{height} document{tiled}{sprite} with {colors} colours; undo history cleared"
        )))
    }

    /// A new palette, with pixels keeping their numbers, or with `remap`
    /// each taking the nearest new colour.
    fn replace_palette(
        &mut self,
        label: &str,
        palette: Palette,
        remap: bool,
    ) -> Result<Outcome, Error> {
        let mut summary = format!("Palette set: {} colours", palette.len());
        if remap {
            let before = self.doc.palette().clone();
            let mut map = IDENTITY;
            for (i, c) in before.colors().iter().enumerate() {
                map[i] = nearest(&palette, [c.r, c.g, c.b, c.a]).0;
            }
            let (recolor, moved) = self.recolor_op(&map);
            summary.push_str(&format!("; {moved} pixels took the nearest new colour"));
            let mut ops: Vec<Op> = recolor.into_iter().collect();
            ops.push(Op::Palette {
                before,
                after: palette,
            });
            self.apply(label, ops);
        } else {
            let highest = self.doc.highest_index_used();
            if highest as usize >= palette.len() {
                return Err(Error::invalid(format!(
                    "the canvas uses colour {highest}, so the palette needs at least {} colours \
                     (or remap: true moves pixels to the nearest colours)",
                    highest as usize + 1
                )));
            }
            self.change_palette(label, |p| *p = palette)?;
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// The operation that sends each pixel of colour `i` to `map[i]`, on
    /// every layer, and how many pixels it changes. Large changes record
    /// the whole canvas rather than each pixel.
    fn recolor_op(&self, map: &[u8; 256]) -> (Option<Op>, u64) {
        if *map == IDENTITY {
            return (None, 0);
        }
        let usage = self.doc.usage();
        let moved: u64 = (0..256)
            .filter(|&i| map[i] != i as u8)
            .map(|i| usage[i])
            .sum();
        if moved == 0 {
            return (None, 0);
        }
        let layers = self.doc.layers();
        let total = layers.len() as u64 * self.doc.width() as u64 * self.doc.height() as u64;
        // Tiles change with the picture, so with any tiles the whole of it
        // is kept for undo.
        if moved * 8 > total || !self.doc.tiles().is_empty() {
            let before = self.doc.canvas();
            let after = Canvas {
                layers: before
                    .layers
                    .iter()
                    .map(|px| px.iter().map(|&p| map[p as usize]).collect())
                    .collect(),
                tiles: before
                    .tiles
                    .iter()
                    .map(|t| t.iter().map(|&p| map[p as usize]).collect())
                    .collect(),
                ..before
            };
            let before = self.doc.canvas();
            return (
                Some(Op::Canvas {
                    before: Box::new(before),
                    after: Box::new(after),
                }),
                moved,
            );
        }
        let mut changes = Vec::with_capacity(moved as usize);
        for (l, layer) in layers.iter().enumerate() {
            for (index, &before) in layer.pixels().iter().enumerate() {
                let after = map[before as usize];
                if after != before {
                    changes.push(PixelChange {
                        index: index as u32,
                        layer: l as u16,
                        before,
                        after,
                    });
                }
            }
        }
        (Some(Op::Pixels(changes)), moved)
    }

    /// Rebuilds the palette from `sources` (see [`Palette::rebuilt`]) as
    /// one step: first the pixels of each `(colour, into)` in `merges`
    /// move to `into`, then every pixel is renumbered so the picture stays
    /// as it was. Returns how many pixels the merges moved.
    fn rebuild_palette(
        &mut self,
        label: &str,
        sources: &[Result<u8, Rgba>],
        merges: &[(u8, u8)],
    ) -> Result<u64, Error> {
        self.rebuild_palette_then(label, sources, merges, |_| Ok(()))
    }

    /// `rebuild_palette`, with `finish` changing the rebuilt palette (its
    /// ramps, say) in the same step.
    fn rebuild_palette_then(
        &mut self,
        label: &str,
        sources: &[Result<u8, Rgba>],
        merges: &[(u8, u8)],
        finish: impl FnOnce(&mut crate::Palette) -> Result<(), Error>,
    ) -> Result<u64, Error> {
        let before = self.doc.palette().clone();
        let mut after = before.rebuilt(sources)?;
        finish(&mut after)?;
        let mut map = IDENTITY;
        for &(from, into) in merges {
            map[from as usize] = into;
        }
        // Colours that go unmerged must be unused; counting needs a pass
        // over every pixel, so only when some colour goes.
        let dropped: Vec<u8> = (0..before.len() as u8)
            .filter(|&i| !sources.contains(&Ok(i)) && map[i as usize] == i)
            .collect();
        if !dropped.is_empty() {
            let usage = self.doc.usage();
            if let Some(&i) = dropped.iter().find(|&&i| usage[i as usize] > 0) {
                return Err(Error::invalid(format!(
                    "colour {i} is used by {} pixels, so it cannot go without a replacement",
                    usage[i as usize]
                )));
            }
        }
        let (merge, moved) = self.recolor_op(&map);
        let mut forward = Box::new(IDENTITY);
        let mut back = Box::new(IDENTITY);
        for (j, source) in sources.iter().enumerate() {
            if let Ok(i) = *source {
                forward[i as usize] = j as u8;
                back[j] = i;
            }
        }
        let mut ops: Vec<Op> = merge.into_iter().collect();
        if forward[..before.len()] != IDENTITY[..before.len()] {
            ops.push(Op::Renumber { forward, back });
        }
        ops.push(Op::Palette { before, after });
        self.apply(label, ops);
        Ok(moved)
    }

    fn add_gradient(
        &mut self,
        from: u8,
        to: u8,
        steps: u32,
        hue_shift: u32,
    ) -> Result<Outcome, Error> {
        let palette = self.doc.palette();
        palette.check_index(from)?;
        palette.check_index(to)?;
        if from == to {
            return Err(Error::invalid(
                "a gradient goes between two different colours".to_owned(),
            ));
        }
        let len = palette.len();
        if len + steps as usize > MAX_COLORS {
            return Err(Error::invalid(format!(
                "the palette has room for {} more colours, not {steps}",
                MAX_COLORS - len
            )));
        }
        let (a, b) = (
            palette.colors()[from as usize],
            palette.colors()[to as usize],
        );
        let mut mids = crate::color::gradient(a, b, steps, hue_shift);
        let n = steps as u8;
        // Dark to light along the palette, so the shading pen steps the
        // right way: after `from` when it is the darker, else before it.
        let dark_first = crate::Oklab::from_rgba(a).l <= crate::Oklab::from_rgba(b).l;
        let (at, mut start, mut end) = if dark_first {
            (from + 1, from, from + n)
        } else {
            mids.reverse();
            (from, from, from + n)
        };
        // `to` joins the ramp when it ends up right beside the new colours.
        if dark_first && to == from + 1 {
            end += 1;
        } else if !dark_first && to + 1 == from {
            start -= 1;
        }
        let sources: Vec<Result<u8, Rgba>> = (0..at)
            .map(Ok)
            .chain(mids.iter().map(|&c| Err(c)))
            .chain((at as usize..len).map(|i| Ok(i as u8)))
            .collect();
        self.rebuild_palette_then("Add gradient", &sources, &[], |p| {
            p.set_ramp(start, end, true)
        })?;
        let list: Vec<String> = mids.iter().map(|c| c.to_hex()).collect();
        Ok(Outcome::text(self.note_transaction(format!(
            "{steps} colours added at {at} to {}: {}; colours {start} to {end} marked as a ramp",
            at + n - 1,
            list.join(", ")
        ))))
    }

    fn add_color(&mut self, color: Rgba, at: Option<u8>) -> Result<Outcome, Error> {
        let len = self.doc.palette().len();
        if len == MAX_COLORS {
            return Err(Error::invalid(format!(
                "the palette is full: it holds {MAX_COLORS} colours"
            )));
        }
        let at = at.map_or(len, usize::from);
        if at > len {
            return Err(Error::invalid(format!(
                "a new colour goes at 0 to {len}, not {at}"
            )));
        }
        let sources: Vec<Result<u8, Rgba>> = (0..at as u8)
            .map(Ok)
            .chain([Err(color)])
            .chain((at..len).map(|i| Ok(i as u8)))
            .collect();
        self.rebuild_palette("Add colour", &sources, &[])?;
        Ok(Outcome::text(self.note_transaction(format!(
            "Colour {at} added: {}",
            color.to_hex()
        ))))
    }

    fn delete_color(&mut self, index: u8, replace_with: Option<u8>) -> Result<Outcome, Error> {
        let palette = self.doc.palette();
        palette.check_index(index)?;
        if palette.len() == 1 {
            return Err(Error::invalid(
                "a palette keeps at least one colour".to_owned(),
            ));
        }
        let used = self.doc.usage()[index as usize];
        let mut summary = format!("Colour {index} deleted");
        let merges = if used > 0 {
            let into = replace_with.ok_or_else(|| {
                Error::invalid(format!(
                    "colour {index} is used by {used} pixels; give replace_with, the colour they become"
                ))
            })?;
            palette.check_index(into)?;
            if into == index {
                return Err(Error::invalid(
                    "replace_with must be another colour".to_owned(),
                ));
            }
            let now = if into > index { into - 1 } else { into };
            summary.push_str(&format!("; its {used} pixels became colour {now}"));
            vec![(index, into)]
        } else {
            Vec::new()
        };
        let sources: Vec<Result<u8, Rgba>> = (0..palette.len() as u8)
            .filter(|&i| i != index)
            .map(Ok)
            .collect();
        self.rebuild_palette("Delete colour", &sources, &merges)?;
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn move_color(&mut self, from: u8, to: u8) -> Result<Outcome, Error> {
        let palette = self.doc.palette();
        palette.check_index(from)?;
        palette.check_index(to)?;
        if from == to {
            return Ok(Outcome::text("Move colour: nothing changed"));
        }
        let mut sources: Vec<Result<u8, Rgba>> = (0..palette.len() as u8).map(Ok).collect();
        let moving = sources.remove(from as usize);
        sources.insert(to as usize, moving);
        self.rebuild_palette("Move colour", &sources, &[])?;
        Ok(Outcome::text(
            self.note_transaction(format!("Colour {from} moved to {to}")),
        ))
    }

    fn replace_color(&mut self, from: u8, to: u8) -> Result<Outcome, Error> {
        self.doc.palette().check_index(from)?;
        self.doc.palette().check_index(to)?;
        let mut map = IDENTITY;
        map[from as usize] = to;
        let (op, moved) = self.recolor_op(&map);
        let summary = match op {
            Some(op) => {
                self.apply("Replace colour", vec![op]);
                format!("Replace colour: {moved} pixels of colour {from} became colour {to}")
            }
            None => "Replace colour: nothing changed".to_owned(),
        };
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn sort_palette(
        &mut self,
        by_hue: bool,
        from: Option<u8>,
        to: Option<u8>,
    ) -> Result<Outcome, Error> {
        let palette = self.doc.palette();
        let last = palette.len() as u8 - 1;
        let (lo, hi) = (from.unwrap_or(0), to.unwrap_or(last));
        palette.check_index(lo)?;
        palette.check_index(hi)?;
        if lo > hi {
            return Err(Error::invalid(format!(
                "sort from colour {lo} to {hi}: from must come first"
            )));
        }
        let key = |i: &u8| {
            let c = palette.colors()[*i as usize];
            if c.a == 0 {
                return (0, 0, 0);
            }
            let light = (c.lightness() * 10_000.0) as u32;
            let (hue, saturation, value) = c.hsv();
            let group = if !by_hue || saturation < 0.15 || value < 0.08 {
                0
            } else {
                1 + ((hue + 15.0) / 30.0) as u32 % 12
            };
            (1, group, light)
        };
        let mut order: Vec<u8> = (lo..=hi).collect();
        order.sort_by_key(key);
        let sources: Vec<Result<u8, Rgba>> = (0..lo)
            .chain(order)
            .chain(hi.saturating_add(1)..=last)
            .take(palette.len())
            .map(Ok)
            .collect();
        let by = if by_hue { "hue" } else { "lightness" };
        if sources.iter().enumerate().all(|(j, s)| *s == Ok(j as u8)) {
            return Ok(Outcome::text(format!(
                "Sort palette by {by}: already in order"
            )));
        }
        self.rebuild_palette(&format!("Sort palette by {by}"), &sources, &[])?;
        Ok(Outcome::text(self.note_transaction(format!(
            "Palette sorted by {by}, colours {lo} to {hi}"
        ))))
    }

    fn merge_duplicate_colors(&mut self) -> Result<Outcome, Error> {
        let colors = self.doc.palette().colors().to_vec();
        let mut merges = Vec::new();
        let mut sources = Vec::new();
        for (i, c) in colors.iter().enumerate() {
            match colors[..i].iter().position(|d| d == c) {
                Some(first) => merges.push((i as u8, first as u8)),
                None => sources.push(Ok(i as u8)),
            }
        }
        if merges.is_empty() {
            return Ok(Outcome::text("Merge duplicate colours: there are none"));
        }
        let moved = self.rebuild_palette("Merge duplicate colours", &sources, &merges)?;
        Ok(Outcome::text(self.note_transaction(format!(
            "{} duplicate colours merged; {moved} pixels moved to the first of each",
            merges.len()
        ))))
    }

    fn change_palette(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut Palette),
    ) -> Result<(), Error> {
        let before = self.doc.palette().clone();
        edit(self.doc.palette_mut());
        let after = self.doc.palette().clone();
        if before != after {
            self.record(Step::new(label, vec![Op::Palette { before, after }]));
        }
        Ok(())
    }

    fn paint(
        &mut self,
        label: &str,
        points: Vec<Point>,
        ink: Ink,
        start: Option<Point>,
    ) -> Result<Outcome, Error> {
        self.check_ink(&ink)?;
        let shade = ink
            .shade
            .map(|lighter| self.doc.palette().shade_map(lighter));
        let placed = self.mirrored_points(points, &ink, start);
        let mut rec = Recorder::new(&mut self.doc);
        rec.only = ink.only;
        rec.shade = shade;
        rec.texture = (!ink.texture.is_plain()).then_some(ink.texture);
        for (p, clip) in placed {
            rec.clip = clip;
            rec.plot(p, ink.color);
        }
        let result = rec.finish();
        Ok(self.finish(label, result))
    }

    fn fill(
        &mut self,
        x: i32,
        y: i32,
        color: u8,
        contiguous: bool,
        in_tile: bool,
        texture: Texture,
    ) -> Result<Outcome, Error> {
        self.doc.palette().check_index(color)?;
        if let Some(c) = texture.dither.and_then(|d| d.other) {
            self.doc.palette().check_index(c)?;
        }
        let target = self.doc.get(x, y).ok_or_else(|| {
            Error::invalid(format!(
                "fill starts at ({x}, {y}), which is outside the {}x{} canvas",
                self.doc.width(),
                self.doc.height()
            ))
        })?;
        // With symmetry, a contiguous fill also fills from each mirror
        // image of the point, each area with its own colour.
        let seeds: Vec<Point> = match self.doc.mirror().filter(|_| contiguous) {
            Some(m) => m.images((x, y)).iter().map(|(_, q)| q).collect(),
            None => vec![(x, y)],
        };
        let clip_at = |(x, y): Point| {
            in_tile
                .then(|| self.doc.slot_at(x, y).and_then(|s| self.doc.slot_bounds(s)))
                .flatten()
        };
        let clips: Vec<Option<Bounds>> = seeds.iter().map(|&p| clip_at(p)).collect();
        let width = self.doc.width() as usize;
        let mut rec = Recorder::new(&mut self.doc);
        rec.texture = (!texture.is_plain()).then_some(texture);
        if !contiguous {
            rec.clip = clips[0];
            if target != color {
                rec.replace_all(target, color);
            }
        }
        for (&(sx, sy), clip) in seeds.iter().zip(clips).filter(|_| contiguous) {
            rec.clip = clip;
            let target = rec.pixels[sy as usize * width + sx as usize];
            if target != color {
                rec.flood(sx, sy, target, color);
            }
        }
        let result = rec.finish();
        Ok(self.finish("Fill", result))
    }

    fn finish(&mut self, label: &str, (pixels, change): (Vec<PixelChange>, Change)) -> Outcome {
        self.record(Step::new(label, vec![Op::Pixels(pixels)]));
        let mut summary = match change.changed {
            0 => format!("{label}: nothing changed"),
            1 => format!("{label}: 1 pixel changed"),
            n => format!("{label}: {n} pixels changed"),
        };
        if change.outside > 0 {
            summary.push_str(&format!(", {} outside the canvas", change.outside));
        }
        if let Some(followed) = self.followed.take() {
            summary.push_str(&format!("; {followed}"));
        }
        Outcome {
            summary: self.note_transaction(summary),
            change: Some(change),
            ..Outcome::default()
        }
    }

    /// Records a step whose changes are already made.
    fn record(&mut self, mut step: Step) {
        if let Some(changes) = self.pending_slots.take().filter(|c| !c.is_empty()) {
            let op = Op::Slots(changes);
            op.apply(&mut self.doc);
            step.ops.push(op);
        }
        self.followed = None;
        if self.doc.has_links() {
            let follow = self.follow_tiles(&step.ops);
            self.followed = describe_follow(&follow);
            step.ops.extend(follow);
        }
        // The selection is not saved, so changing it alone changes nothing
        // worth saving.
        let saved = !step.ops.iter().all(|op| matches!(op, Op::Selection { .. }));
        if self.history.record(step) && saved {
            self.unsaved = true;
        }
    }

    /// Makes `ops` in order and records them as one step.
    fn apply(&mut self, label: &str, ops: Vec<Op>) {
        for op in &ops {
            op.apply(&mut self.doc);
        }
        self.record(Step::new(label, ops));
    }

    /// Moves the reference with the picture when the canvas's corner moves.
    fn shift_reference(&self, dx: i32, dy: i32) -> Option<Op> {
        let before = self.doc.reference().filter(|_| (dx, dy) != (0, 0))?;
        let mut after = before.clone();
        after.x += dx;
        after.y += dy;
        Some(Op::Reference(Box::new([Some(before.clone()), Some(after)])))
    }

    /// The given layer, or the current one, checked.
    fn layer_or_current(&self, layer: Option<usize>) -> Result<usize, Error> {
        let index = layer.unwrap_or(self.doc.current_layer());
        self.doc.check_layer(index)?;
        Ok(index)
    }

    fn layer_name(&self, index: usize) -> &str {
        &self.doc.layers()[index].props.name
    }

    fn add_layer(&mut self, name: Option<String>) -> Result<Outcome, Error> {
        let count = self.doc.layers().len();
        if count >= MAX_LAYERS {
            return Err(Error::invalid(format!(
                "a document has at most {MAX_LAYERS} layers"
            )));
        }
        let name = name.unwrap_or_else(|| {
            (count + 1..)
                .map(|n| format!("Layer {n}"))
                .find(|n| self.doc.layers().iter().all(|l| &l.props.name != n))
                .expect("a free name exists")
        });
        let (before, index) = (self.doc.current_layer(), self.doc.current_layer() + 1);
        let mut layer = Layer::blank(name.clone(), self.doc.width(), self.doc.height());
        // Beside the current layer, so in its group.
        layer.props.group = self.doc.layers()[before].props.group;
        self.apply(
            "Add layer",
            vec![
                Op::InsertLayer { index, layer },
                Op::Select {
                    before,
                    after: index,
                },
            ],
        );
        Ok(Outcome::text(self.note_transaction(format!(
            "Added layer {index} \"{name}\", now current"
        ))))
    }

    fn delete_layer(&mut self, layer: Option<usize>) -> Result<Outcome, Error> {
        let index = self.layer_or_current(layer)?;
        if self.doc.layers().len() == 1 {
            return Err(Error::invalid(
                "a document needs at least one layer, so the last one cannot be deleted",
            ));
        }
        let before = self.doc.current_layer();
        let after = match before {
            c if c > index => c - 1,
            c if c == index => index.saturating_sub(1),
            c => c,
        };
        let removed = self.doc.layers()[index].clone();
        let name = removed.props.name.clone();
        // Select first: the stack is about to shrink.
        self.apply(
            "Delete layer",
            vec![
                Op::Select { before, after },
                Op::RemoveLayer {
                    index,
                    layer: removed,
                },
            ],
        );
        self.unlink_changed = false;
        Ok(Outcome::text(self.note_transaction(format!(
            "Deleted layer {index} \"{name}\"; layer {after} \"{}\" is current",
            self.layer_name(after)
        ))))
    }

    fn duplicate_layer(&mut self, layer: Option<usize>) -> Result<Outcome, Error> {
        let index = self.layer_or_current(layer)?;
        if self.doc.layers().len() >= MAX_LAYERS {
            return Err(Error::invalid(format!(
                "a document has at most {MAX_LAYERS} layers"
            )));
        }
        let mut copy = self.doc.layers()[index].clone();
        copy.props.name = format!("{} copy", copy.props.name);
        let name = copy.props.name.clone();
        let before = self.doc.current_layer();
        self.apply(
            "Duplicate layer",
            vec![
                Op::InsertLayer {
                    index: index + 1,
                    layer: copy,
                },
                Op::Select {
                    before,
                    after: index + 1,
                },
            ],
        );
        Ok(Outcome::text(self.note_transaction(format!(
            "Duplicated layer {index} as layer {} \"{name}\", now current",
            index + 1
        ))))
    }

    fn merge_down(&mut self, layer: Option<usize>, keep_links: bool) -> Result<Outcome, Error> {
        let index = self.layer_or_current(layer)?;
        if index == 0 {
            return Err(Error::invalid(
                "layer 0 is at the bottom; there is no layer below to merge into",
            ));
        }
        let below = index - 1;
        let palette = self.doc.palette();
        let upper = &self.doc.layers()[index];
        let lower = self.doc.layers()[below].pixels();
        // With a blend mode, a pixel takes the blended colour where the
        // palette has it exactly; otherwise the upper pixel's colour, as
        // with normal layers (indexed colour cannot hold a mix).
        let blend = upper.props.blend;
        let mut merged: HashMap<(u8, u8), u8> = HashMap::new();
        let mut result = |u: u8, l: u8| -> u8 {
            if blend == Blend::Normal {
                return u;
            }
            *merged.entry((u, l)).or_insert_with(|| {
                let (Some(top), Some(bottom)) = (palette.get(u), palette.get(l)) else {
                    return u;
                };
                let mixed = render::mix(blend, top, bottom);
                palette
                    .colors()
                    .iter()
                    .position(|&c| c == mixed)
                    .map_or(u, |i| i as u8)
            })
        };
        let changes: Vec<PixelChange> = upper
            .pixels()
            .iter()
            .zip(lower)
            .enumerate()
            .filter_map(|(i, (&u, &l))| {
                if !palette.get(u).is_some_and(|c| c.a > 0) {
                    return None;
                }
                let after = result(u, l);
                (after != l).then_some(PixelChange {
                    index: i as u32,
                    layer: below as u16,
                    before: l,
                    after,
                })
            })
            .collect();
        let changed = changes.len();
        let (upper_name, lower_name) =
            (upper.props.name.clone(), self.layer_name(below).to_owned());
        let removed = upper.clone();
        let before = self.doc.current_layer();
        let after = if before >= index { before - 1 } else { before };
        // Unlinking changed slots, or drawing the change into their tiles
        // (every copy of each tile changing too).
        self.unlink_changed = !keep_links;
        let mode = std::mem::replace(&mut self.tile_mode, TileMode::All);
        self.apply(
            "Merge down",
            vec![
                Op::Pixels(changes),
                Op::Select { before, after },
                Op::RemoveLayer {
                    index,
                    layer: removed,
                },
            ],
        );
        self.tile_mode = mode;
        self.unlink_changed = false;
        Ok(Outcome::text(self.note_transaction(format!(
            "Merged \"{upper_name}\" down into \"{lower_name}\": {changed} pixels changed"
        ))))
    }

    fn move_layer(&mut self, layer: Option<usize>, to: usize) -> Result<Outcome, Error> {
        let from = self.layer_or_current(layer)?;
        self.doc.check_layer(to)?;
        let name = self.layer_name(from).to_owned();
        if from == to {
            return Ok(Outcome::text(format!(
                "Layer {from} \"{name}\" is already at {to}"
            )));
        }
        // Where the current layer ends up once the stack is reordered.
        let mut order: Vec<usize> = (0..self.doc.layers().len()).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        let before = self.doc.current_layer();
        let after = order
            .iter()
            .position(|&i| i == before)
            .expect("still there");
        let mut ops = vec![Op::MoveLayer { from, to }, Op::Select { before, after }];
        for op in &ops {
            op.apply(&mut self.doc);
        }
        let mut summary = format!("Moved layer \"{name}\" from {from} to {to}");
        if let Some(op) = self.settle_moved_layer(to) {
            summary.push_str(&match self.doc.layers()[to].props.group {
                Some(g) => format!(", into group \"{}\"", self.doc.groups()[g as usize].name),
                None => ", out of its group".to_owned(),
            });
            ops.push(op);
        }
        self.record_made("Move layer", ops);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn set_layer(&mut self, layer: Option<usize>, change: LayerChange) -> Result<Outcome, Error> {
        let index = self.layer_or_current(layer)?;
        let LayerChange {
            name,
            visible,
            opacity,
            blend,
            solo,
            mute,
            group,
        } = change;
        if [
            name.is_none(),
            visible.is_none(),
            opacity.is_none(),
            blend.is_none(),
        ]
        .iter()
        .all(|&n| n)
            && solo.is_none()
            && mute.is_none()
            && group.is_none()
        {
            return Err(Error::invalid(
                "set_layer needs at least one of name, visible, opacity, blend, solo, mute or group",
            ));
        }
        if let Some(Some(g)) = group {
            let n = self.doc.groups().len();
            if g as usize >= n {
                return Err(Error::invalid(if n == 0 {
                    "set_layer: there are no groups; add_group makes one".to_owned()
                } else {
                    format!(
                        "set_layer: there is no group {g}; groups are 0 to {}",
                        n - 1
                    )
                }));
            }
        }
        // Solo and mute are view settings: no undo step, nothing to save.
        let view = &mut self.doc.layer_mut(index).view;
        if let Some(s) = solo {
            view.solo = s;
        }
        if let Some(m) = mute {
            view.mute = m;
        }
        let before = self.doc.layers()[index].props.clone();
        let mut after = before.clone();
        if let Some(n) = name {
            after.name = n;
        }
        if let Some(v) = visible {
            after.visible = v;
        }
        if let Some(o) = opacity {
            after.opacity = o;
        }
        if let Some(b) = blend {
            after.blend = b;
        }
        let mut ops = Vec::new();
        if before != after {
            ops.push(Op::LayerProps {
                index,
                before: before.clone(),
                after: after.clone(),
            });
        }
        // Joining or leaving a group may move the layer: last, from where
        // it is once its other settings have changed.
        let mut at = index;
        if let Some(g) = group {
            for op in &ops {
                op.apply(&mut self.doc);
            }
            let regroup = self.regroup_ops(index, g);
            for op in &regroup {
                op.apply(&mut self.doc);
                if let Op::MoveLayer { to, .. } = op {
                    at = *to;
                }
            }
            ops.extend(regroup);
            if !ops.is_empty() {
                self.record_made("Layer settings", ops);
            }
        } else if !ops.is_empty() {
            self.apply("Layer settings", ops);
        }
        let mut summary = describe_layer(
            at,
            &self.doc.layers()[at].props,
            &self.doc.layers()[at].view,
        );
        if let Some(g) = self.doc.layers()[at].props.group {
            summary.push_str(&format!(
                ", in group {g} \"{}\"",
                self.doc.groups()[g as usize].name
            ));
        }
        if at != index {
            summary.push_str(&format!("; moved from {index} to {at} beside its group"));
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn save(&mut self, path: Option<String>) -> Result<Outcome, Error> {
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => self.path.clone().ok_or_else(|| {
                Error::invalid("this document has not been saved yet; give a path")
            })?,
        };
        let bytes = file::save(&self.doc, &path)?;
        self.path = Some(path.clone());
        self.untitled = None;
        self.unsaved = false;
        Ok(Outcome {
            summary: format!(
                "Saved {} ({bytes} bytes, {} layers)",
                path.display(),
                self.doc.layers().len()
            ),
            data: Some(json!({ "path": path.display().to_string(), "bytes": bytes })),
            ..Outcome::default()
        })
    }

    fn open(&mut self, path: &str) -> Result<Outcome, Error> {
        if let Some(name) = self.history.open_transaction() {
            return Err(Error::state(format!(
                "cannot open a file while transaction \"{name}\" is open"
            )));
        }
        let file = std::path::Path::new(path);
        let is = |ext: &str| {
            file.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        };
        if is("gif") {
            return self.import_gif(path, None, Colors::Own);
        }
        let png = is("png");
        let doc = if png {
            file::import_png(file)?
        } else {
            file::open(file)?
        };
        let d = &doc;
        let summary = format!(
            "{} {path}: {}x{}, {} layers, {} colours; undo history cleared{}",
            if png { "Imported" } else { "Opened" },
            d.width(),
            d.height(),
            d.layers().len(),
            d.palette().len(),
            if png {
                "; save it as .ochre to keep it with its layers"
            } else {
                ""
            }
        );
        self.doc = doc;
        self.history = History::default();
        if png {
            self.path = None;
            self.untitled = file.file_name().map(|n| n.to_string_lossy().into_owned());
        } else {
            self.path = Some(PathBuf::from(path));
            self.untitled = None;
        }
        self.unsaved = false;
        Ok(Outcome::text(summary))
    }

    fn resize_canvas(&mut self, width: u32, height: u32, anchor: usize) -> Result<Outcome, Error> {
        let (w, h) = (self.doc.width(), self.doc.height());
        if (width, height) == (w, h) {
            return Ok(Outcome::text(format!(
                "The canvas is already {w}x{h}; nothing changed"
            )));
        }
        if let Some(g) = self.doc.grid()
            && (!width.is_multiple_of(g.tile_width) || !height.is_multiple_of(g.tile_height))
        {
            return Err(Error::invalid(format!(
                "resize_canvas: the document is in {}x{} tiles, so the canvas must be a whole number of them; {width}x{height} is not",
                g.tile_width, g.tile_height
            )));
        }
        let before = Box::new(self.doc.canvas());
        let after = Box::new(self.doc.resized(width, height, anchor));
        let mut ops = Vec::new();
        let (dx, dy) = self.doc.anchor_offset(width, height, anchor);
        ops.extend(self.shift_reference(dx as i32, dy as i32));
        if let Some(selection) = self.doc.selection_shared() {
            ops.push(Op::Selection {
                before: Some(selection),
                after: None,
            });
        }
        ops.push(Op::Canvas { before, after });
        self.apply("Resize canvas", ops);
        Ok(Outcome::text(self.note_transaction(format!(
            "Resized the canvas from {w}x{h} to {width}x{height}, anchored {}",
            crate::document::ANCHORS[anchor].replace('_', " ")
        ))))
    }

    fn duplicate_document(&mut self) -> Result<Outcome, Error> {
        let name = self.name();
        let stem = std::path::Path::new(&name)
            .file_stem()
            .map_or(name.clone(), |s| s.to_string_lossy().into_owned());
        let left = match &self.path {
            Some(p) => format!("; {} is left as it was last saved", p.display()),
            None => String::new(),
        };
        self.path = None;
        self.untitled = Some(format!("{stem} copy"));
        self.unsaved = true;
        Ok(Outcome::text(format!(
            "Now working on \"{stem} copy\", an untitled copy{left}"
        )))
    }

    fn note_transaction(&self, summary: String) -> String {
        match self.history.open_transaction() {
            Some(name) => format!("{summary} (in transaction \"{name}\")"),
            None => summary,
        }
    }

    fn info(&self) -> Outcome {
        let d = &self.doc;
        let h = &self.history;
        Outcome {
            summary: format!(
                "{}x{} document, {} colours, {} layers",
                d.width(),
                d.height(),
                d.palette().len(),
                d.layers().len()
            ),
            data: Some(json!({
                "width": d.width(),
                "height": d.height(),
                "palette": d.palette().to_hex_list(),
                "ramps": d
                    .palette()
                    .ramps()
                    .iter()
                    .map(|r| json!([r.start, r.end]))
                    .collect::<Vec<_>>(),
                "layers": d.layers().iter().enumerate().map(|(i, l)| json!({
                    "index": i,
                    "name": l.props.name,
                    "visible": l.props.visible,
                    "opacity": l.props.opacity,
                    "blend": l.props.blend.name(),
                    "solo": l.view.solo,
                    "mute": l.view.mute,
                    "group": l.props.group,
                })).collect::<Vec<_>>(),
                "groups": self.groups_json(),
                "current_layer": d.current_layer(),
                "path": self.path.as_ref().map(|p| p.display().to_string()),
                "name": self.name(),
                "unsaved_changes": self.unsaved,
                "selection": d.selection().and_then(|m| {
                    m.bounds().map(|b| json!({ "pixels": m.count(), "bounds": bounds_json(b) }))
                }),
                "reference": d.reference().map(reference_json),
                "tiles": self.tiles_json(),
                "symmetry": self.symmetry_json(),
                "animations": self.animations_json(),
                "terrains": self.terrains_json(),
                "undo": { "next": h.can_undo(), "depth": h.undo_depth() },
                "redo": { "next": h.can_redo(), "depth": h.redo_depth() },
                "transaction": h.open_transaction(),
            })),
            ..Outcome::default()
        }
    }

    /// Undoes (or redoes) up to `steps` steps; at least one must be there.
    fn step_history(&mut self, steps: usize, undo: bool) -> Result<Outcome, Error> {
        let mut last = String::new();
        let mut done = 0;
        while done < steps {
            let step = if undo {
                self.history.undo(&mut self.doc)
            } else {
                self.history.redo(&mut self.doc)
            };
            match step {
                Ok(label) => last = label,
                Err(e) if done == 0 => return Err(e),
                Err(_) => break,
            }
            done += 1;
        }
        self.unsaved = true;
        let last = last.to_lowercase();
        Ok(Outcome::text(match (undo, done) {
            (true, 1) => format!("Undid {last}"),
            (false, 1) => format!("Redid {last}"),
            (true, _) => format!("Undid {done} steps, back to before {last}"),
            (false, _) => format!("Redid {done} steps, up to {last}"),
        }))
    }

    fn pick(&self, x: i32, y: i32, all_layers: bool, reference: bool) -> Result<Outcome, Error> {
        let d = &self.doc;
        if !d.contains(x, y) {
            return Err(Error::invalid(format!(
                "({x}, {y}) is outside the {}x{} canvas",
                d.width(),
                d.height()
            )));
        }
        let seen = d
            .reference()
            .filter(|r| reference && r.visible)
            .and_then(|r| r.color_at(x, y))
            .filter(|c| c.a > 0);
        if let Some(c) = seen {
            let (index, _) = nearest(d.palette(), [c.r, c.g, c.b, c.a]);
            let hex = d.palette().get(index).map(|p| p.to_hex());
            return Ok(Outcome {
                summary: format!(
                    "Reference colour {} at ({x}, {y}); the nearest palette colour is {index} {}",
                    c.to_hex(),
                    hex.as_deref().unwrap_or("")
                ),
                data: Some(json!({
                    "x": x, "y": y, "index": index, "hex": hex, "layer": null,
                    "reference": c.to_hex(),
                })),
                ..Outcome::default()
            });
        }
        let at = y as usize * d.width() as usize + x as usize;
        let layer = if all_layers {
            d.shown_layers().into_iter().rev().find(|&i| {
                d.palette()
                    .get(d.layers()[i].pixels()[at])
                    .is_some_and(|c| c.a > 0)
            })
        } else {
            Some(d.current_layer())
        };
        let index = layer.map_or(0, |l| d.layers()[l].pixels()[at]);
        let hex = d.palette().get(index).map(|c| c.to_hex());
        let place = match layer {
            Some(l) => format!("on layer {l} \"{}\"", d.layers()[l].props.name),
            None => "where no visible layer has a colour".to_owned(),
        };
        let slot = self.slot_json(layer.unwrap_or(d.current_layer()), x, y);
        let mut summary = format!(
            "Colour {index} {} at ({x}, {y}) {place}",
            hex.as_deref().unwrap_or("")
        );
        if let Some(t) = slot.as_ref().and_then(|s| s["tile"].as_u64()) {
            summary.push_str(&format!(", in a slot showing tile {t}"));
        }
        let mut data = json!({ "x": x, "y": y, "index": index, "hex": hex, "layer": layer });
        if let Some(slot) = slot {
            data["slot"] = slot;
        }
        Ok(Outcome {
            summary,
            data: Some(data),
            ..Outcome::default()
        })
    }

    fn set_reference(
        &mut self,
        path: Option<&str>,
        change: ReferenceChange,
    ) -> Result<Outcome, Error> {
        let before = self.doc.reference().cloned();
        let mut r = match (path, &before) {
            (Some(p), _) => Reference::new(file::read_reference(std::path::Path::new(p))?),
            (None, Some(b)) => b.clone(),
            (None, None) => {
                return Err(Error::state(
                    "set_reference: there is no reference yet; give a path to load one",
                ));
            }
        };
        if change.fit {
            (r.scale, r.x, r.y) = r.fitted(self.doc.width(), self.doc.height());
        }
        r.x = change.x.unwrap_or(r.x);
        r.y = change.y.unwrap_or(r.y);
        r.scale = change.scale.unwrap_or(r.scale);
        r.opacity = change.opacity.unwrap_or(r.opacity);
        r.above = change.above.unwrap_or(r.above);
        r.visible = change.visible.unwrap_or(r.visible);
        if before.as_ref() == Some(&r) {
            return Ok(Outcome::text(
                "The reference is already like that; nothing changed",
            ));
        }
        let summary = describe_reference(&r);
        let label = if path.is_some() {
            "Load reference"
        } else {
            "Change reference"
        };
        self.apply(label, vec![Op::Reference(Box::new([before, Some(r)]))]);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn whole_or(&self, region: Option<Bounds>) -> Result<Bounds, Error> {
        match region {
            Some(r) => render::clip_region(&self.doc, r),
            None => Ok(Bounds {
                x: 0,
                y: 0,
                width: self.doc.width(),
                height: self.doc.height(),
            }),
        }
    }

    fn read_pixels(&self, region: Option<Bounds>) -> Result<Outcome, Error> {
        let r = self.whole_or(region)?;
        if r.width * r.height > MAX_READ {
            return Err(Error::invalid(format!(
                "a {}x{} region is {} values; read at most {MAX_READ} at once",
                r.width,
                r.height,
                r.width * r.height
            )));
        }
        let w = self.doc.width() as usize;
        let rows: Vec<Vec<u8>> = (r.y..r.y + r.height as i32)
            .map(|y| {
                let start = y as usize * w + r.x as usize;
                self.doc.pixels()[start..start + r.width as usize].to_vec()
            })
            .collect();
        Ok(Outcome {
            summary: format!(
                "Pixels {}x{} at ({}, {}), as palette indices",
                r.width, r.height, r.x, r.y
            ),
            data: Some(
                json!({ "x": r.x, "y": r.y, "width": r.width, "height": r.height, "rows": rows }),
            ),
            ..Outcome::default()
        })
    }

    /// The map at the game's zoom under the project's lighting.
    fn view_scene(
        &self,
        condition: Option<String>,
        project: Option<&str>,
        region: Option<Bounds>,
    ) -> Result<Outcome, Error> {
        let scene = match project.map(std::path::Path::new) {
            Some(p) if p.is_file() => {
                let text = std::fs::read_to_string(p)
                    .map_err(|e| Error::invalid(format!("could not read {}: {e}", p.display())))?;
                crate::scene::Scene::parse(
                    text.trim_start_matches('\u{feff}'),
                    Some(p.to_path_buf()),
                )?
            }
            Some(p) if p.is_dir() => crate::scene::Scene::find(p)?,
            Some(p) => {
                return Err(Error::invalid(format!(
                    "view_scene: there is no file or folder {}",
                    p.display()
                )));
            }
            None => {
                match self.path.as_deref().and_then(std::path::Path::parent) {
                    Some(f) => crate::scene::Scene::find(f)?,
                    None => crate::scene::Scene::find(&std::env::current_dir().map_err(|e| {
                        Error::state(format!("view_scene: no current folder: {e}"))
                    })?)?,
                }
            }
        };
        let name = condition.unwrap_or_else(|| scene.default.clone());
        let cond = scene.condition(&name).ok_or_else(|| {
            Error::invalid(format!(
                "view_scene: the project has no condition \"{name}\"; it has {}",
                scene.names()
            ))
        })?;
        // One screen from the top left unless a region is given.
        let r = match region {
            Some(_) => self.whole_or(region)?,
            None => Bounds {
                x: 0,
                y: 0,
                width: self.doc.width().min(scene.screen.0),
                height: self.doc.height().min(scene.screen.1),
            },
        };
        let (w, h) = (r.width * scene.zoom, r.height * scene.zoom);
        if w > crate::scene::MAX_SCENE_SIDE || h > crate::scene::MAX_SCENE_SIDE {
            return Err(Error::invalid(format!(
                "view_scene: {}x{} at zoom {} is {w}x{h}, past the {} pixel limit; give a smaller region",
                r.width,
                r.height,
                scene.zoom,
                crate::scene::MAX_SCENE_SIDE
            )));
        }
        let flat = render::render(
            &self.doc,
            &RenderOptions {
                zoom: 1,
                region: Some(r),
                grid: false,
                backdrop: Backdrop::None,
                reference: false,
            },
        )?;
        let lit = crate::scene::light(&flat, scene.background, cond);
        let image = crate::scene::upscale(&lit, scene.zoom);
        let from = match &scene.source {
            Some(p) => format!("from {}", p.display()),
            None => format!(
                "from placeholder values (no {} beside the document yet)",
                crate::scene::SCENE_FILE
            ),
        };
        Ok(Outcome {
            summary: format!(
                "Scene of {}x{} at ({}, {}), zoom {}, {name} lighting {from}; conditions: {}",
                r.width,
                r.height,
                r.x,
                r.y,
                scene.zoom,
                scene.names()
            ),
            image: Some(image),
            ..Outcome::default()
        })
    }

    fn view(
        &self,
        zoom: Option<u32>,
        region: Option<Bounds>,
        grid: bool,
        palette: Option<&[Rgba]>,
        reference: bool,
    ) -> Result<Outcome, Error> {
        let r = self.whole_or(region)?;
        if let Some(p) = palette
            && p.len() != self.doc.palette().len()
        {
            return Err(Error::invalid(format!(
                "view: the palette has {} colours, so a swap gives as many, not {}",
                self.doc.palette().len(),
                p.len()
            )));
        }
        let zoom =
            zoom.unwrap_or_else(|| RenderOptions::auto_zoom(r.width, r.height, AUTO_VIEW_FIT));
        let image = render::render_with(
            &self.doc,
            palette,
            &RenderOptions {
                zoom,
                region: Some(r),
                grid,
                backdrop: Backdrop::Checkerboard,
                reference,
            },
        )?;
        Ok(Outcome {
            summary: format!(
                "View of {}x{} at ({}, {}), zoom {zoom}: {}x{} image",
                r.width, r.height, r.x, r.y, image.width, image.height
            ),
            image: Some(image),
            ..Outcome::default()
        })
    }

    fn export_png(
        &self,
        path: &str,
        scale: u32,
        hidden_layers: bool,
        selection: bool,
    ) -> Result<Outcome, Error> {
        let mask = if selection {
            let m = self
                .doc
                .selection()
                .ok_or_else(|| Error::state("export selection: nothing is selected"))?;
            Some((m, m.bounds().expect("a selection is never empty")))
        } else {
            None
        };
        let mut shown;
        // Hidden layers included: every layer, whatever is hidden, soloed
        // or muted.
        let doc = if hidden_layers {
            shown = self.doc.without_view().into_owned();
            for i in 0..shown.layers().len() {
                shown.layer_mut(i).props.visible = true;
            }
            &shown
        } else {
            &self.doc
        };
        let mut image = render::render(
            doc,
            &RenderOptions {
                zoom: scale,
                region: mask.map(|(_, b)| b),
                grid: false,
                backdrop: Backdrop::None,
                reference: false,
            },
        )?;
        // Clear what lies outside the selection.
        if let Some((m, b)) = mask {
            let s = scale as usize;
            for (n, px) in image.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (ix, iy) = (n % image.width as usize, n / image.width as usize);
                if !m.get(b.x + (ix / s) as i32, b.y + (iy / s) as i32) {
                    px.fill(0);
                }
            }
        }
        let bytes = render::encode_png(&image)?;
        std::fs::write(path, &bytes)
            .map_err(|e| Error::Io(format!("could not write {path}: {e}")))?;
        Ok(Outcome {
            summary: format!(
                "Exported {}x{} at scale {scale} to {path} ({} bytes)",
                image.width,
                image.height,
                bytes.len()
            ),
            data: Some(json!({ "path": path, "bytes": bytes.len() })),
            ..Outcome::default()
        })
    }
}

/// The smallest rectangle around some pixels.
#[derive(Clone, Copy, Debug)]
struct Area {
    min: (i32, i32),
    max: (i32, i32),
}

impl Default for Area {
    fn default() -> Self {
        Self {
            min: (i32::MAX, i32::MAX),
            max: (i32::MIN, i32::MIN),
        }
    }
}

impl Area {
    fn add(&mut self, x: i32, y: i32) {
        self.min = (self.min.0.min(x), self.min.1.min(y));
        self.max = (self.max.0.max(x), self.max.1.max(y));
    }

    fn bounds(&self) -> Option<Bounds> {
        (self.min.0 <= self.max.0).then(|| Bounds {
            x: self.min.0,
            y: self.min.1,
            width: (self.max.0 - self.min.0 + 1) as u32,
            height: (self.max.1 - self.min.1 + 1) as u32,
        })
    }
}

/// Where a live edit changed the canvas, kept per 32-pixel tile and given
/// back as a few rectangles, so a shape that moves a little redraws little.
#[derive(Default)]
struct Damage {
    /// Each changed tile, by (row, column): the changed pixels' bounds in it.
    tiles: std::collections::BTreeMap<(i32, i32), [i32; 4]>,
    /// The tile being added to, kept apart because changes come in runs.
    current: Option<((i32, i32), [i32; 4])>,
}

impl Damage {
    const TILE_SHIFT: i32 = 5;

    fn add(&mut self, x: i32, y: i32) {
        let key = (y >> Self::TILE_SHIFT, x >> Self::TILE_SHIFT);
        match &mut self.current {
            Some((k, b)) if *k == key => {
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            _ => {
                self.flush();
                self.current = Some((key, [x, y, x, y]));
            }
        }
    }

    fn flush(&mut self) {
        if let Some((key, b)) = self.current.take() {
            let e = self.tiles.entry(key).or_insert(b);
            *e = [
                e[0].min(b[0]),
                e[1].min(b[1]),
                e[2].max(b[2]),
                e[3].max(b[3]),
            ];
        }
    }

    /// The changed area: in each row of tiles, neighbouring changed tiles
    /// joined into one rectangle around their changed pixels.
    fn rects(mut self) -> Vec<Bounds> {
        self.flush();
        let mut out: Vec<Bounds> = Vec::new();
        let mut run: Option<((i32, i32), [i32; 4])> = None;
        let close = |out: &mut Vec<Bounds>, b: [i32; 4]| {
            out.push(Bounds {
                x: b[0],
                y: b[1],
                width: (b[2] - b[0] + 1) as u32,
                height: (b[3] - b[1] + 1) as u32,
            });
        };
        for (key, b) in self.tiles {
            run = match run {
                Some((last, r)) if last.0 == key.0 && last.1 + 1 == key.1 => Some((
                    key,
                    [
                        r[0].min(b[0]),
                        r[1].min(b[1]),
                        r[2].max(b[2]),
                        r[3].max(b[3]),
                    ],
                )),
                Some((_, r)) => {
                    close(&mut out, r);
                    Some((key, b))
                }
                None => Some((key, b)),
            };
        }
        if let Some((_, r)) = run {
            close(&mut out, r);
        }
        out
    }
}

/// What following tiles did, in words: "tile 0 changed, 7 other slots
/// follow" or "2 slots got new tiles".
fn describe_follow(ops: &[Op]) -> Option<String> {
    let mut tiles: Vec<u16> = Vec::new();
    let (mut followers, mut fresh, mut unlinked) = (0, 0, 0);
    for op in ops {
        match op {
            Op::TilePixels(c) => tiles.extend(c.iter().map(|c| c.tile)),
            Op::Pixels(c) => followers += c.len(),
            Op::PushTile(_) => fresh += 1,
            Op::Slots(c) => unlinked += c.iter().filter(|c| c.after.is_none()).count(),
            _ => {}
        }
    }
    tiles.sort_unstable();
    tiles.dedup();
    let mut parts = Vec::new();
    match tiles.as_slice() {
        [] => {}
        [t] => parts.push(format!("tile {t} changed")),
        many => parts.push(format!("{} tiles changed", many.len())),
    }
    if followers > 0 {
        parts.push(format!("{followers} pixels of other slots followed"));
    }
    if fresh > 0 {
        parts.push(format!("{fresh} slots got new tiles of their own"));
    }
    if unlinked > 0 {
        parts.push(format!("{unlinked} slots unlinked"));
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Whether (x, y) is inside `clip`, or there is no clip.
fn inside(clip: Option<Bounds>, x: i32, y: i32) -> bool {
    clip.is_none_or(|c| {
        x >= c.x && y >= c.y && x < c.x + c.width as i32 && y < c.y + c.height as i32
    })
}

/// Draws a live edit's dabs onto its layer, remembering what was there.
struct LiveCanvas<'a> {
    pixels: &'a mut [u8],
    mask: Option<&'a Mask>,
    width: i32,
    height: i32,
    ink: Ink,
    /// Shading: each pixel becomes `shade[its colour before the edit]`.
    shade: Option<[u8; 256]>,
    touched: &'a mut HashMap<u32, (u8, u32)>,
    damage: Damage,
    /// Where each dab is mirrored to, with symmetry on.
    mirror: Option<&'a Mirror>,
    /// For the dab and each mirror image, only pixels inside this change.
    clips: &'a [Option<Bounds>],
}

impl<'a> LiveCanvas<'a> {
    fn new(
        doc: &'a mut Document,
        layer: usize,
        ink: Ink,
        touched: &'a mut HashMap<u32, (u8, u32)>,
    ) -> Self {
        let (width, height) = (doc.width() as i32, doc.height() as i32);
        let shade = ink.shade.map(|lighter| doc.palette().shade_map(lighter));
        let (pixels, mask) = doc.layer_and_selection_mut(layer);
        Self {
            pixels,
            mask,
            width,
            height,
            ink,
            shade,
            touched,
            damage: Damage::default(),
            mirror: None,
            clips: &[],
        }
    }

    /// The index of a pixel the edit may change, as the `k`-th mirror
    /// image: on the canvas, in its tile with `in_tile`, and selected if
    /// anything is.
    fn index(&self, (x, y): Point, k: usize) -> Option<usize> {
        let clip = self.clips.get(k).copied().flatten();
        (x >= 0 && y >= 0 && x < self.width && y < self.height && inside(clip, x, y))
            .then(|| (y * self.width + x) as usize)
            .filter(|&i| self.mask.is_none_or(|m| m.has(i)))
    }

    fn set(&mut self, index: usize, value: u8) {
        if self.pixels[index] != value {
            self.pixels[index] = value;
            let w = self.width as usize;
            self.damage.add((index % w) as i32, (index / w) as i32);
        }
    }

    /// Covers a pixel, and its mirror images, with one more dab.
    fn add(&mut self, p: Point) {
        match self.mirror {
            Some(m) => m.images(p).iter().for_each(|(k, q)| self.add_one(q, k)),
            None => self.add_one(p, 0),
        }
    }

    /// Takes a dab off a pixel and its mirror images.
    fn remove(&mut self, p: Point) {
        match self.mirror {
            Some(m) => m.images(p).iter().for_each(|(k, q)| self.remove_one(q, k)),
            None => self.remove_one(p, 0),
        }
    }

    /// Covers one pixel with one more dab. With `only`, pixels that were
    /// another colour before the edit are left alone.
    fn add_one(&mut self, p: Point, k: usize) {
        let Some(index) = self.index(p, k) else {
            return;
        };
        let entry = self
            .touched
            .entry(index as u32)
            .or_insert((self.pixels[index], 0));
        if self.ink.only.is_some_and(|o| o != entry.0) {
            return;
        }
        let value = match self.ink.texture.color_at(p.0, p.1, self.ink.color) {
            None => return,
            Some(c) => self.shade.map_or(c, |m| m[entry.0 as usize]),
        };
        entry.1 += 1;
        self.set(index, value);
    }

    /// Takes a dab off one pixel; with none left it shows what was there.
    fn remove_one(&mut self, p: Point, k: usize) {
        let Some(index) = self.index(p, k) else {
            return;
        };
        let Some(entry) = self.touched.get_mut(&(index as u32)) else {
            return;
        };
        if entry.1 == 0 {
            return;
        }
        entry.1 -= 1;
        if entry.1 == 0 {
            let before = entry.0;
            self.set(index, before);
        }
    }
}

/// Applies pixel writes to a document's current layer, remembering each
/// change for undo. With a selection, only selected pixels change.
struct Recorder<'a> {
    pixels: &'a mut [u8],
    mask: Option<&'a Mask>,
    width: usize,
    height: usize,
    layer: u16,
    changes: Vec<PixelChange>,
    outside: usize,
    area: Area,
    /// Change only pixels of this index.
    only: Option<u8>,
    /// Shading: each pixel becomes `shade[its colour]` instead, once.
    shade: Option<[u8; 256]>,
    /// Which pixels shading has stepped, so going back over one leaves it;
    /// empty until shading steps the first.
    stepped: Vec<bool>,
    /// Only pixels inside this change.
    clip: Option<Bounds>,
    /// Density and dither: which pixels change, and to what.
    texture: Option<Texture>,
}

impl<'a> Recorder<'a> {
    fn new(doc: &'a mut Document) -> Self {
        let (width, height) = (doc.width() as usize, doc.height() as usize);
        let layer = doc.current_layer();
        let (pixels, mask) = doc.layer_and_selection_mut(layer);
        Self {
            pixels,
            mask,
            width,
            height,
            layer: layer as u16,
            changes: Vec::new(),
            outside: 0,
            area: Area::default(),
            texture: None,
            only: None,
            shade: None,
            stepped: Vec::new(),
            clip: None,
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height)
            .then(|| y as usize * self.width + x as usize)
            .filter(|_| inside(self.clip, x, y))
    }

    fn plot(&mut self, (x, y): Point, color: u8) {
        match self.index(x, y) {
            Some(i) => self.set(i, color),
            None if inside(self.clip, x, y) => self.outside += 1,
            None => {}
        }
    }

    fn set(&mut self, index: usize, color: u8) {
        let before = self.pixels[index];
        let color = match self.texture {
            Some(t) => {
                let (x, y) = ((index % self.width) as i32, (index / self.width) as i32);
                match (self.shade, t.color_at(x, y, color)) {
                    (_, None) => return,
                    (Some(m), Some(_)) => m[before as usize],
                    (None, Some(c)) => c,
                }
            }
            None => self.shade.map_or(color, |m| m[before as usize]),
        };
        if before == color
            || self.only.is_some_and(|o| o != before)
            || self.mask.is_some_and(|m| !m.has(index))
        {
            return;
        }
        if self.shade.is_some() {
            if self.stepped.is_empty() {
                self.stepped = vec![false; self.pixels.len()];
            }
            if std::mem::replace(&mut self.stepped[index], true) {
                return;
            }
        }
        self.pixels[index] = color;
        self.changes.push(PixelChange {
            index: index as u32,
            layer: self.layer,
            before,
            after: color,
        });
        let (x, y) = ((index % self.width) as i32, (index / self.width) as i32);
        self.area.add(x, y);
    }

    /// Whether (x, y) is on the canvas, selected (if anything is) and
    /// `color`.
    fn is(&self, x: i32, y: i32, color: u8) -> bool {
        self.index(x, y)
            .is_some_and(|i| self.pixels[i] == color && self.mask.is_none_or(|m| m.has(i)))
    }

    /// Scanline flood fill over side-by-side neighbours.
    fn flood(&mut self, x: i32, y: i32, target: u8, color: u8) {
        if self.texture.is_some() {
            // Textured pixels may keep the target colour, so find the
            // area first and draw it after.
            for i in self.area_of(x, y, target) {
                self.set(i, color);
            }
            return;
        }
        let (w, h) = (self.width as i32, self.height as i32);
        let mut stack = vec![(x, y)];
        while let Some((sx, sy)) = stack.pop() {
            if !self.is(sx, sy, target) {
                continue;
            }
            let (mut left, mut right) = (sx, sx);
            while left > 0 && self.is(left - 1, sy, target) {
                left -= 1;
            }
            while right + 1 < w && self.is(right + 1, sy, target) {
                right += 1;
            }
            for px in left..=right {
                self.plot((px, sy), color);
            }
            for ny in [sy - 1, sy + 1] {
                if ny < 0 || ny >= h {
                    continue;
                }
                let mut px = left;
                while px <= right {
                    if self.is(px, ny, target) {
                        stack.push((px, ny));
                        while px <= right && self.is(px, ny, target) {
                            px += 1;
                        }
                    } else {
                        px += 1;
                    }
                }
            }
        }
    }

    /// The connected pixels of `target` from (x, y), side by side.
    fn area_of(&self, x: i32, y: i32, target: u8) -> Vec<usize> {
        let mut seen = vec![false; self.pixels.len()];
        let mut found = Vec::new();
        let mut stack = vec![(x, y)];
        while let Some((x, y)) = stack.pop() {
            if !self.is(x, y, target) || !inside(self.clip, x, y) {
                continue;
            }
            let i = y as usize * self.width + x as usize;
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            found.push(i);
            stack.extend([(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]);
        }
        found
    }

    fn replace_all(&mut self, target: u8, color: u8) {
        for i in 0..self.pixels.len() {
            let (x, y) = ((i % self.width) as i32, (i / self.width) as i32);
            if self.pixels[i] == target && inside(self.clip, x, y) {
                self.set(i, color);
            }
        }
    }

    fn finish(self) -> (Vec<PixelChange>, Change) {
        let change = Change {
            changed: self.changes.len(),
            outside: self.outside,
            bounds: self.area.bounds(),
        };
        (self.changes, change)
    }
}

/// A layer's settings, for a command's summary.
fn describe_layer(index: usize, props: &LayerProps, view: &crate::document::LayerView) -> String {
    let mut text = format!(
        "Layer {index} \"{}\": {}, opacity {}",
        props.name,
        if props.visible { "visible" } else { "hidden" },
        props.opacity
    );
    if props.blend != Blend::Normal {
        text.push_str(&format!(", blend {}", props.blend.name()));
    }
    if view.solo {
        text.push_str(", soloed");
    }
    if view.mute {
        text.push_str(", muted");
    }
    text
}

/// Where a clip lies on the canvas, moved by `offset`.
/// A free transform in words: "200% × 50%, turned 30°, about (4, 4)".
pub fn describe_transform(t: &FreeTransform) -> String {
    let pct = |s: f64| format!("{}%", (s * 1000.0).round() / 10.0);
    let mut parts = vec![format!("{} × {}", pct(t.scale_x), pct(t.scale_y))];
    if t.angle != 0.0 {
        parts.push(format!("turned {}°", (t.angle * 10.0).round() / 10.0));
    }
    parts.push(format!(
        "about ({}, {})",
        (t.pivot.0 * 10.0).round() / 10.0,
        (t.pivot.1 * 10.0).round() / 10.0
    ));
    if t.shift != (0.0, 0.0) {
        parts.push(format!(
            "moved ({}, {})",
            (t.shift.0 * 10.0).round() / 10.0,
            (t.shift.1 * 10.0).round() / 10.0
        ));
    }
    parts.join(", ")
}

fn clip_bounds(clip: &Clip, (dx, dy): (i32, i32)) -> Bounds {
    Bounds {
        x: clip.x + dx,
        y: clip.y + dy,
        width: clip.width,
        height: clip.height,
    }
}

/// A clip taken with `from` as palette, made to use `to`: each colour
/// becomes the nearest one in `to`. Returns how many colours changed.
fn fit_clip(clip: &Clip, from: &Palette, to: &Palette) -> (Clip, usize) {
    if from == to {
        return (clip.clone(), 0);
    }
    let mut map: [Option<u8>; 256] = [None; 256];
    let mut changed = 0;
    let mut out = clip.clone();
    for p in out.pixels.iter_mut().flatten() {
        let old = *p;
        *p = *map[old as usize].get_or_insert_with(|| {
            let c = from.get(old).unwrap_or(crate::Rgba::TRANSPARENT);
            let (index, exact) = nearest(to, [c.r, c.g, c.b, c.a]);
            if !exact {
                changed += 1;
            }
            index
        });
    }
    (out, changed)
}

/// Every colour to itself.
const IDENTITY: [u8; 256] = {
    let mut map = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        map[i] = i as u8;
        i += 1;
    }
    map
};

/// The palette colour nearest `rgba`, and whether it is the same colour.
/// Every fully transparent colour counts as the same.
/// What `set_reference` changes besides the picture.
struct ReferenceChange {
    x: Option<i32>,
    y: Option<i32>,
    scale: Option<u32>,
    opacity: Option<u8>,
    above: Option<bool>,
    visible: Option<bool>,
    fit: bool,
}

/// "Reference: 64x48 pixels at (2, -3), 250%, opacity 128, under the
/// drawing".
fn describe_reference(r: &Reference) -> String {
    format!(
        "Reference: {}x{} pixels at ({}, {}), {}%, opacity {}, {} the drawing{}",
        r.image.width,
        r.image.height,
        r.x,
        r.y,
        r.scale,
        r.opacity,
        if r.above { "over" } else { "under" },
        if r.visible { "" } else { ", hidden" }
    )
}

fn reference_json(r: &Reference) -> Value {
    json!({
        "width": r.image.width,
        "height": r.image.height,
        "x": r.x,
        "y": r.y,
        "scale": r.scale,
        "opacity": r.opacity,
        "above": r.above,
        "visible": r.visible,
    })
}

fn nearest(palette: &Palette, rgba: [u8; 4]) -> (u8, bool) {
    palette.nearest(rgba)
}
