//! Tiles in the window: the Tiles panel, the tile stamp and tile
//! offset tools, tile lines and numbers on the canvas, and the seamless
//! preview. Every change runs a registry command (`add_tile`,
//! `place_tile`, `offset_tile` and the tidy commands), so the window does
//! nothing an agent cannot; a stamp or offset drag is one undo step.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, FontId, PointerButton, Pos2, Rect, Sense, StrokeKind, TextureHandle,
    TextureOptions, pos2, vec2,
};
use ochre_core::shapes::Point;
use ochre_core::tiles::{MAX_WEIGHT, oriented};
use ochre_core::{
    Grid, Orient, Outcome, RandomMix, Rgba, Session, Tile, TileMix, TileMode, TileRef,
};
use serde_json::{Value, json};

use super::icons::{self, Icon};
use super::{App, Gesture};
use crate::keymap::{self, Action};
use crate::link::{self, Dirty};
use crate::prefs::{MAX_TILE_COLUMNS, TILE_THUMBNAILS};
use crate::tools::Tool;

/// Lines between tiles: a light blue, see-through (premultiplied).
const TILE_LINE: Color32 = Color32::from_rgba_premultiplied(48, 92, 140, 140);
/// Tile lines show once a tile is this many points across.
const LINES_FROM: f32 = 4.0;
/// Tile numbers show once a tile is this many points across.
const NUMBERS_FROM: f32 = 20.0;
/// The dot on a tile no slot shows: amber.
const UNUSED_DOT: Color32 = Color32::from_rgb(232, 168, 56);
/// The seamless preview is never taller than this, in points.
const SEAMLESS_HEIGHT: f32 = 192.0;

/// The tiles part of the document, copied out of the shared state when it
/// changes.
#[derive(Default)]
pub(super) struct TileInfo {
    pub grid: Option<Grid>,
    pub tiles: Vec<Tile>,
    /// How many slots, on all layers, show each tile.
    pub uses: Vec<usize>,
    /// The current layer's links, one per slot (empty when it has none).
    pub slots: Vec<Option<TileRef>>,
    pub mode: TileMode,
    /// The random stamp's mix the document keeps.
    pub mix: Option<RandomMix>,
}

impl TileInfo {
    pub fn read(session: &Session) -> Self {
        let doc = session.document();
        let Some(grid) = doc.grid() else {
            return Self::default();
        };
        let tiles = doc.tiles().to_vec();
        let mut uses = vec![0; tiles.len()];
        for layer in doc.layers() {
            for r in layer.slots().iter().flatten() {
                if let Some(n) = uses.get_mut(r.tile as usize) {
                    *n += 1;
                }
            }
        }
        Self {
            grid: Some(grid),
            tiles,
            uses,
            slots: doc.layers()[doc.current_layer()].slots().to_vec(),
            mode: session.tile_mode(),
            mix: doc.tile_mix().cloned(),
        }
    }

    /// The current layer's link at `slot`, if it has one.
    pub fn link(&self, slot: usize) -> Option<TileRef> {
        self.slots.get(slot).copied().flatten()
    }
}

/// The window's own tile state: the stamp, and the pictures it shows.
#[derive(Default)]
pub(super) struct TileView {
    /// The tile the stamp places, and how it is turned.
    pub chosen: Option<usize>,
    pub orient: Orient,
    /// Slots stamped in the drag so far, placed on release.
    pub stamped: Vec<usize>,
    /// The next click on the canvas adds that slot to the tileset.
    pub adding: bool,
    /// The stamp empties slots instead of placing a tile.
    pub clear: bool,
    /// A tile being dragged to another place in the Tiles panel.
    drag: Option<usize>,
    /// Whether Ctrl was held when a thumbnail was last pressed: a click on
    /// something that can also be dragged is known only once the button
    /// is let go, and Ctrl may be let go first.
    press_ctrl: bool,
    /// The tile open in the tile editor, what it draws with, a stroke in
    /// it so far, and whether the tile shows alone (without copies round
    /// it).
    pub editing: Option<usize>,
    pub(super) edit_tool: super::tile_editor::TileTool,
    pub(super) stroke: Option<super::tile_editor::TileStroke>,
    /// The mouse button held on the tile editor has done its work.
    pub(super) pressed: bool,
    pub(super) alone: bool,
    /// The tile editor's middle copy on screen, and points per pixel.
    pub(super) editor_view: Option<(Rect, f32)>,
    /// The slot last under the pointer, for the seamless preview.
    pub focus: Option<usize>,
    /// Each tile's thumbnail, with the tile it shows.
    pub(super) textures: Vec<(Tile, TextureHandle)>,
    /// The palette the thumbnails were drawn with.
    colors: Vec<Rgba>,
    /// The chosen tile as the stamp places it.
    stamp: Option<(Tile, Orient, TextureHandle)>,
    /// Tiles the stamp picks from at random, with their weights; while
    /// there are any, the stamp paints with them instead.
    pub random: Vec<(usize, u32)>,
    /// Whether random tiles are also turned, and mirrored, at random.
    pub random_turn: bool,
    pub random_mirror: bool,
    /// The document's mix when last copied into the three above: the
    /// document keeps the mix, and these are its editable copy,
    /// saved back with `set_tile_mix` after each change.
    mix_seen: Option<RandomMix>,
}

impl TileView {
    /// Tile `from` moved to `to`: the tiles chosen and open follow their
    /// pictures to their new numbers (the mix follows in the document).
    fn follow_move(&mut self, from: usize, to: usize) {
        let renumber = |t: usize| {
            if t == from {
                to
            } else if from < to && (from + 1..=to).contains(&t) {
                t - 1
            } else if to < from && (to..from).contains(&t) {
                t + 1
            } else {
                t
            }
        };
        self.chosen = self.chosen.map(renumber);
        self.editing = self.editing.map(renumber);
    }
}

/// A tile's pixels in colour.
pub(super) fn tile_image(pixels: &[u8], grid: Grid, colors: &[Rgba]) -> ColorImage {
    let rgba: Vec<u8> = pixels
        .iter()
        .flat_map(|&i| {
            let c = colors.get(i as usize).copied().unwrap_or(Rgba::TRANSPARENT);
            [c.r, c.g, c.b, c.a]
        })
        .collect();
    let size = [grid.tile_width as usize, grid.tile_height as usize];
    ColorImage::from_rgba_unmultiplied(size, &rgba)
}

/// A link in a few characters, for the canvas: "3", "3 m", "3 r90".
fn short(r: TileRef, hex: bool) -> String {
    let mut text = if hex {
        format!("{:X}", r.tile)
    } else {
        r.tile.to_string()
    };
    if r.orient.mirrored() {
        text.push_str(" m");
    }
    if r.orient.turns() > 0 {
        text.push_str(&format!(" r{}", r.orient.turns() as u32 * 90));
    }
    text
}

/// The edit modes as the toolbar names them, with what each does.
const MODES: [(TileMode, &str, &str); 3] = [
    (
        TileMode::All,
        "Every copy",
        "Drawing on a tile changes it everywhere it is shown.",
    ),
    (
        TileMode::Auto,
        "Split if shared",
        "Drawing on a tile shown more than once gives that slot a new tile of its own; a tile shown once changes in place.",
    ),
    (
        TileMode::New,
        "Always new",
        "Drawing on a slot always gives it a new tile of its own.",
    ),
];

impl App {
    pub(super) fn tiled(&self) -> bool {
        self.info.tiles.grid.is_some()
    }

    /// The slot holding canvas pixel `at`, on a tiled document.
    pub(super) fn slot_of(&self, (x, y): Point) -> Option<usize> {
        let grid = self.info.tiles.grid?;
        let [w, h] = self.size;
        (x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h)
            .then(|| grid.slot_at(x as u32, y as u32, w))
    }

    /// Where `slot` is on screen, for a canvas at `canvas`, `scale` points
    /// per pixel.
    fn slot_rect(&self, slot: usize, canvas: Rect, scale: f32) -> Option<Rect> {
        let grid = self.info.tiles.grid?;
        let (x, y) = grid.slot_origin(slot, self.size[0]);
        let min = canvas.min + vec2(x as f32, y as f32) * scale;
        let size = vec2(grid.tile_width as f32, grid.tile_height as f32) * scale;
        Some(Rect::from_min_size(min, size))
    }

    /// Uploads tile thumbnails and the stamp's picture when they change.
    pub(super) fn update_tile_textures(&mut self, ctx: &egui::Context) {
        let info = &self.info.tiles;
        let view = &mut self.tiles;
        let Some(grid) = info.grid else {
            view.textures.clear();
            view.stamp = None;
            view.chosen = None;
            view.adding = false;
            view.clear = false;
            view.drag = None;
            view.editing = None;
            return;
        };
        if view.colors != self.info.colors {
            view.colors = self.info.colors.clone();
            view.textures.clear();
            view.stamp = None;
        }
        view.textures.truncate(info.tiles.len());
        for (i, tile) in info.tiles.iter().enumerate() {
            if view
                .textures
                .get(i)
                .is_some_and(|(t, _)| Arc::ptr_eq(t, tile))
            {
                continue;
            }
            let image = tile_image(tile, grid, &view.colors);
            let texture = ctx.load_texture(format!("tile {i}"), image, TextureOptions::NEAREST);
            match view.textures.get_mut(i) {
                Some(slot) => *slot = (tile.clone(), texture),
                None => view.textures.push((tile.clone(), texture)),
            }
        }
        if view.chosen.is_some_and(|c| c >= info.tiles.len()) {
            view.chosen = None;
        }
        if view.editing.is_some_and(|c| c >= info.tiles.len()) {
            view.editing = None;
        }
        if view.drag.is_some_and(|c| c >= info.tiles.len()) {
            view.drag = None;
        }
        if view.mix_seen != info.mix {
            view.mix_seen = info.mix.clone();
            (view.random, view.random_turn, view.random_mirror) = match &info.mix {
                Some(m) => (m.tiles.0.clone(), m.turn, m.mirror),
                None => (Vec::new(), view.random_turn, view.random_mirror),
            };
        }
        view.random.retain(|&(t, _)| t < info.tiles.len());
        if !grid.allows(view.orient) {
            view.orient = Orient::IDENTITY;
        }
        let Some(tile) = view.chosen.map(|c| &info.tiles[c]) else {
            view.stamp = None;
            return;
        };
        let current = view
            .stamp
            .as_ref()
            .is_some_and(|(t, o, _)| Arc::ptr_eq(t, tile) && *o == view.orient);
        if !current {
            let pixels = oriented(tile, view.orient, &grid);
            let image = tile_image(&pixels, grid, &view.colors);
            let texture = ctx.load_texture("tile stamp", image, TextureOptions::NEAREST);
            view.stamp = Some((tile.clone(), view.orient, texture));
        }
    }

    /// Runs a menu item or shortcut that belongs to tiles.
    pub(super) fn tile_action(&mut self, action: Action) -> bool {
        let tiles_only = matches!(
            action,
            Action::Stamp
                | Action::TileOffset
                | Action::TerrainBrush
                | Action::AddTileHere
                | Action::AddAllTiles
                | Action::MergeDuplicateTiles
                | Action::RemoveUnusedTiles
                | Action::RelinkTiles
        );
        if tiles_only && !self.tiled() {
            self.tell((
                "This document is not cut into tiles: Image → Tile grid… does that".into(),
                false,
            ));
            return true;
        }
        match action {
            Action::Stamp => self.select(Tool::Stamp),
            Action::TileOffset => self.select(Tool::TileOffset),
            Action::TerrainBrush => self.select(Tool::Terrain),
            Action::AddTileHere => match &self.hover {
                Some(h) => {
                    let at = (h.x, h.y);
                    self.add_tile_at(at);
                }
                None => self.tell((
                    format!(
                        "Point at a slot on the canvas and press {}",
                        keymap::shortcut(Action::AddTileHere).unwrap_or_default()
                    ),
                    false,
                )),
            },
            Action::AddAllTiles => {
                let _ = self.command("add_tiles", json!({}));
            }
            Action::MergeDuplicateTiles => {
                let _ = self.command("merge_duplicate_tiles", json!({}));
            }
            Action::RemoveUnusedTiles => {
                let _ = self.command("remove_unused_tiles", json!({}));
            }
            Action::RelinkTiles => {
                let _ = self.command("relink_tiles", json!({}));
            }
            Action::ShowTileGrid => self.prefs.tile_grid = !self.prefs.tile_grid,
            Action::ShowTileNumbers => self.prefs.tile_numbers = !self.prefs.tile_numbers,
            Action::SeamlessPreview => self.prefs.seamless = !self.prefs.seamless,
            Action::TileGrid => self.form = Some(self.tile_grid_form()),
            Action::ResizeTiles => match self.info.tiles.grid {
                Some(g) => {
                    self.form = Some(super::Form::ResizeTiles {
                        width: g.tile_width,
                        height: g.tile_height,
                        scale: false,
                        anchor: 4,
                    })
                }
                None => self.tell((
                    "Resize tiles needs a tiled document: Tiles > Tile grid".into(),
                    false,
                )),
            },
            _ => return false,
        }
        true
    }

    /// With the tile stamp, the keys that flip and turn the picture turn
    /// the stamp instead. Returns whether `action` was used.
    pub(super) fn stamp_key(&mut self, action: Action) -> bool {
        let Some(grid) = self.info.tiles.grid else {
            return false;
        };
        if self.tool != Tool::Stamp {
            return false;
        }
        let turn = match action {
            Action::FlipHorizontal => Orient::new(0, true),
            Action::FlipVertical => Orient::new(2, true),
            Action::Rotate => Orient::new(1, false),
            _ => return false,
        };
        if !grid.allows(turn) {
            self.tell((
                "Only square tiles can be turned a quarter turn".into(),
                false,
            ));
            return true;
        }
        self.tiles.orient = self.tiles.orient.then(turn);
        true
    }

    /// Adds the slot holding `at` to the tileset and chooses its tile.
    pub(super) fn add_tile_at(&mut self, at: Point) {
        if self.slot_of(at).is_none() {
            self.tell(("Point at a slot on the canvas".into(), false));
            return;
        }
        if let Ok(outcome) = self.command("add_tile", json!({ "x": at.0, "y": at.1 })) {
            self.choose_made(&outcome);
        }
    }

    /// Runs commands under one lock, as one undo step called `name` when
    /// there is more than one, taking over from an agent's transaction
    /// first. Returns the last outcome's summary, or the first failure.
    fn run_tile_commands(
        &mut self,
        name: &str,
        commands: &[(&str, Value)],
    ) -> Result<String, String> {
        self.end_live();
        let mut state = link::lock(&self.shared);
        if let Some(t) = state.session.take_over() {
            state.taken_over = Some(t);
        }
        let grouped = commands.len() > 1;
        if grouped {
            let args = json!({ "name": name });
            state
                .session
                .run("begin_transaction", args.as_object().expect("an object"))
                .map_err(|e| e.to_string())?;
        }
        let mut result = Ok(String::new());
        for (command, args) in commands {
            let ran = state
                .session
                .run(command, args.as_object().expect("an object"));
            match ran {
                Ok(outcome) => result = Ok(outcome.summary),
                Err(e) => {
                    result = Err(e.to_string());
                    break;
                }
            }
        }
        if grouped {
            let _ = state
                .session
                .run("end_transaction", &serde_json::Map::new());
        }
        state.dirty.add(Dirty::All);
        state.revision += 1;
        result
    }

    /// A press with the tile stamp or the tile offset tool.
    pub(super) fn begin_tile_gesture(
        &mut self,
        at: Point,
        button: PointerButton,
    ) -> Option<Gesture> {
        let slot = self.slot_of(at)?;
        match (self.tool, button) {
            (Tool::Stamp, PointerButton::Secondary) => {
                match self.info.tiles.link(slot) {
                    Some(r) => {
                        self.tiles.chosen = Some(r.tile as usize);
                        self.tiles.orient = r.orient;
                        self.tell((
                            format!("Picked up tile {}, {}", r.tile, r.orient.describe()),
                            true,
                        ));
                    }
                    None => self.tell((
                        format!(
                            "That slot is not in the tileset; {} adds it",
                            keymap::shortcut(Action::AddTileHere).unwrap_or_default()
                        ),
                        false,
                    )),
                }
                None
            }
            (Tool::Stamp, _) => {
                if self.tiles.chosen.is_none() && self.tiles.random.is_empty() && !self.tiles.clear
                {
                    self.tell((
                        "Choose a tile in the Tiles panel, or right-click a slot to pick its tile up"
                            .into(),
                        false,
                    ));
                    return None;
                }
                self.end_live();
                self.tiles.stamped = vec![slot];
                Some(Gesture::Stamp { button })
            }
            (Tool::TileOffset, PointerButton::Primary) => Some(Gesture::TileOffset {
                from: at,
                moved: (0, 0),
            }),
            _ => None,
        }
    }

    /// The stamp passing over a slot while the button is down.
    pub(super) fn stamp_over(&mut self, at: Point) {
        if let Some(slot) = self.slot_of(at)
            && !self.tiles.stamped.contains(&slot)
        {
            self.tiles.stamped.push(slot);
        }
    }

    /// Places the chosen tile in every slot the drag passed over, or tiles
    /// from the random mix.
    pub(super) fn finish_stamp(&mut self) {
        if self.tiles.clear {
            self.finish_clear_stamp();
            return;
        }
        if !self.tiles.random.is_empty() {
            self.finish_random_stamp();
            return;
        }
        let slots = std::mem::take(&mut self.tiles.stamped);
        let (Some(tile), Some(grid)) = (self.tiles.chosen, self.info.tiles.grid) else {
            return;
        };
        let orient = self.tiles.orient;
        let width = self.size[0];
        let commands: Vec<(&str, Value)> = slots
            .iter()
            .map(|&slot| {
                let (x, y) = grid.slot_origin(slot, width);
                (
                    "place_tile",
                    json!({
                        "tile": tile,
                        "x": x,
                        "y": y,
                        "turns": orient.turns(),
                        "mirrored": orient.mirrored(),
                    }),
                )
            })
            .collect();
        let notice = match self.run_tile_commands("Stamp tiles", &commands) {
            Ok(summary) if slots.len() == 1 => (summary, true),
            Ok(_) => (format!("Placed tile {tile} in {} slots", slots.len()), true),
            Err(e) => (e, false),
        };
        self.tell(notice);
    }

    /// Empties every slot the drag passed over, as one undo step.
    fn finish_clear_stamp(&mut self) {
        let slots = std::mem::take(&mut self.tiles.stamped);
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        let width = self.size[0];
        let commands: Vec<(&str, Value)> = slots
            .iter()
            .map(|&slot| {
                let (x, y) = grid.slot_origin(slot, width);
                ("place_tile", json!({ "x": x, "y": y }))
            })
            .collect();
        let notice = match self.run_tile_commands("Clear slots", &commands) {
            Ok(summary) if slots.len() == 1 => (summary, true),
            Ok(_) => (format!("Cleared {} slots", slots.len()), true),
            Err(e) => (e, false),
        };
        self.tell(notice);
    }

    /// Paints every slot the drag passed over from the random mix, as one
    /// `paint_tiles` (one undo step), with a new seed.
    fn finish_random_stamp(&mut self) {
        let slots = std::mem::take(&mut self.tiles.stamped);
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        let width = self.size[0];
        let points: Vec<[u32; 2]> = slots
            .iter()
            .map(|&s| {
                let (x, y) = grid.slot_origin(s, width);
                [x, y]
            })
            .collect();
        let mix = TileMix(self.tiles.random.clone()).text();
        let _ = self.command(
            "paint_tiles",
            json!({
                "tiles": mix,
                "points": points,
                "turn": self.tiles.random_turn,
                "mirror": self.tiles.random_mirror,
            }),
        );
    }

    /// The tile offset tool dragged to `at`: shifts the tile on from where
    /// it was `moved` to.
    pub(super) fn offset_drag(&mut self, from: Point, moved: (i32, i32), at: Point) {
        let total = (at.0 - from.0, at.1 - from.1);
        let step = (total.0 - moved.0, total.1 - moved.1);
        if step == (0, 0) {
            return;
        }
        let mut state = link::lock(&self.shared);
        // The first step opens the drag's undo step, after ending any
        // transaction an agent left open.
        if moved == (0, 0) {
            if let Some(t) = state.session.take_over() {
                state.taken_over = Some(t);
            }
            let args = json!({ "name": "Offset tile" });
            let _ = state
                .session
                .run("begin_transaction", args.as_object().expect("an object"));
        }
        let args = json!({ "x": from.0, "y": from.1, "dx": step.0, "dy": step.1 });
        let _ = state
            .session
            .run("offset_tile", args.as_object().expect("an object"));
        state.dirty.add(Dirty::All);
        state.revision += 1;
        drop(state);
        self.gesture = Some(Gesture::TileOffset { from, moved: total });
    }

    /// Ends a tile offset drag as one undo step.
    pub(super) fn finish_tile_offset(&mut self, moved: (i32, i32)) {
        if moved == (0, 0) {
            return;
        }
        let mut state = link::lock(&self.shared);
        let _ = state
            .session
            .run("end_transaction", &serde_json::Map::new());
        state.revision += 1;
        drop(state);
        self.tell((
            format!(
                "Shifted the tile by ({}, {}), wrapping round",
                moved.0, moved.1
            ),
            true,
        ));
    }

    /// Tile lines, tile numbers, the stamp's outline and the slot being
    /// added, over the canvas.
    pub(super) fn paint_tiles(
        &mut self,
        painter: &egui::Painter,
        canvas: Rect,
        view: Rect,
        scale: f32,
        ppp: f32,
        hover: Option<Point>,
    ) {
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        let hovered = hover.and_then(|p| self.slot_of(p));
        if hovered.is_some() {
            self.tiles.focus = hovered;
        }
        let visible = canvas.intersect(view);
        let [w, h] = self.size;
        let (columns, rows) = (grid.columns(w), grid.rows(h));
        let (tw, th) = (
            grid.tile_width as f32 * scale,
            grid.tile_height as f32 * scale,
        );
        let range = |from: f32, to: f32, start: f32, step: f32, count: u32| {
            let first = ((from - start) / step).floor().max(0.0) as u32;
            let last = (((to - start) / step).ceil().max(0.0) as u32).min(count);
            first..last
        };
        let cols = range(visible.min.x, visible.max.x, canvas.min.x, tw, columns);
        let rws = range(visible.min.y, visible.max.y, canvas.min.y, th, rows);

        if self.prefs.tile_grid && tw.min(th) >= LINES_FROM {
            let line = 1.0 / ppp;
            for c in cols.clone().skip_while(|&c| c == 0) {
                let x = canvas.min.x + c as f32 * tw;
                let r = Rect::from_min_max(pos2(x, visible.min.y), pos2(x + line, visible.max.y));
                painter.rect_filled(r, 0, TILE_LINE);
            }
            for r in rws.clone().skip_while(|&r| r == 0) {
                let y = canvas.min.y + r as f32 * th;
                let r = Rect::from_min_max(pos2(visible.min.x, y), pos2(visible.max.x, y + line));
                painter.rect_filled(r, 0, TILE_LINE);
            }
        }

        if self.prefs.tile_numbers && tw.min(th) >= NUMBERS_FROM {
            let font = FontId::proportional(10.0);
            for r in rws.clone() {
                for c in cols.clone() {
                    let slot = (r * columns + c) as usize;
                    let Some(link) = self.info.tiles.link(slot) else {
                        continue;
                    };
                    let galley = painter.layout_no_wrap(
                        short(link, self.prefs.hex_tile_numbers),
                        font.clone(),
                        Color32::WHITE,
                    );
                    let at = canvas.min + vec2(c as f32 * tw, r as f32 * th) + vec2(2.0, 2.0);
                    let back = Rect::from_min_size(at, galley.size()).expand(1.0);
                    painter.rect_filled(back, 2, Color32::from_black_alpha(170));
                    painter.galley(at, galley, Color32::WHITE);
                }
            }
        }

        // The stamp: the slots placed so far, then where it would go.
        let outline = |rect: Rect| {
            painter.rect_stroke(
                rect,
                0,
                (3.0 / ppp, Color32::from_black_alpha(160)),
                StrokeKind::Inside,
            );
            painter.rect_stroke(rect, 0, (1.0 / ppp, Color32::WHITE), StrokeKind::Inside);
        };
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        if self.tool == Tool::Stamp && self.tiles.clear {
            // Clearing: darken the slots that will be emptied.
            for &slot in &self.tiles.stamped {
                if let Some(rect) = self.slot_rect(slot, canvas, scale) {
                    painter.rect_filled(rect, 0, Color32::from_black_alpha(120));
                    outline(rect);
                }
            }
            if let Some(rect) = hovered.and_then(|s| self.slot_rect(s, canvas, scale)) {
                painter.line_segment(
                    [rect.left_top(), rect.right_bottom()],
                    (1.0 / ppp, Color32::WHITE),
                );
                painter.line_segment(
                    [rect.right_top(), rect.left_bottom()],
                    (1.0 / ppp, Color32::WHITE),
                );
                outline(rect);
            }
        } else if self.tool == Tool::Stamp && !self.tiles.random.is_empty() {
            // Random tiles are picked on release: mark the slots.
            for &slot in &self.tiles.stamped {
                if let Some(rect) = self.slot_rect(slot, canvas, scale) {
                    painter.rect_filled(rect, 0, Color32::from_white_alpha(70));
                    outline(rect);
                }
            }
            if let Some(rect) = hovered.and_then(|s| self.slot_rect(s, canvas, scale)) {
                outline(rect);
            }
        } else if self.tool == Tool::Stamp
            && let Some((_, _, texture)) = &self.tiles.stamp
        {
            for &slot in &self.tiles.stamped {
                if let Some(rect) = self.slot_rect(slot, canvas, scale) {
                    painter.image(texture.id(), rect, uv, Color32::WHITE);
                }
            }
            if let Some(rect) = hovered.and_then(|s| self.slot_rect(s, canvas, scale)) {
                if self.tiles.stamped.is_empty() {
                    painter.image(texture.id(), rect, uv, Color32::from_white_alpha(170));
                }
                outline(rect);
            }
        } else if (self.tiles.adding || self.tool.needs_tiles())
            && let Some(rect) = hovered.and_then(|s| self.slot_rect(s, canvas, scale))
        {
            outline(rect);
        }
    }

    /// The slot under the pointer and its tile, in words, for the status
    /// bar and the Info panel.
    pub(super) fn slot_words(&self) -> Option<(String, String)> {
        let hover = self.hover.as_ref()?;
        let grid = self.info.tiles.grid?;
        let slot = self.slot_of((hover.x, hover.y))?;
        let (x, y) = grid.slot_origin(slot, self.size[0]);
        let place = format!(
            "column {}, row {} (slot {slot})",
            x / grid.tile_width + 1,
            y / grid.tile_height + 1
        );
        let tile = match self.info.tiles.link(slot) {
            Some(r) => format!("tile {}, {}", r.tile, r.orient.describe()),
            None => "free pixels".to_owned(),
        };
        Some((place, tile))
    }

    /// Where the pointer is inside its slot, counted from the slot's top
    /// left corner.
    pub(super) fn in_tile_words(&self) -> Option<String> {
        let hover = self.hover.as_ref()?;
        let grid = self.info.tiles.grid?;
        let slot = self.slot_of((hover.x, hover.y))?;
        let (x, y) = grid.slot_origin(slot, self.size[0]);
        Some(format!(
            "x {}, y {}",
            hover.x - x as i32,
            hover.y - y as i32
        ))
    }

    /// The tile options beside the tool's own: what drawing on a tile
    /// changes, and the stamp.
    pub(super) fn tile_options(&mut self, ui: &mut egui::Ui) {
        let keys = |a: Action| keymap::shortcut(a).unwrap_or_default();
        match self.tool {
            Tool::Stamp if self.tiles.clear => {
                ui.label("Clear stamp");
                ui.weak("Empties the slots it passes over; choose a tile to stamp tiles again");
            }
            Tool::Stamp if !self.tiles.random.is_empty() => {
                let n = self.tiles.random.len();
                ui.label(format!("Random: {n} tile{}", if n == 1 { "" } else { "s" }));
                ui.weak("Each slot gets one at random, by weight; set them in the Tiles panel");
            }
            Tool::Stamp => {
                match self.tiles.chosen {
                    Some(c) => ui.label(format!("Tile {c}, {}", self.tiles.orient.describe())),
                    None => ui.weak("Choose a tile in the Tiles panel"),
                };
                ui.weak(format!(
                    "{} mirrors, {} flips, {} turns; right-click picks up",
                    keys(Action::FlipHorizontal),
                    keys(Action::FlipVertical),
                    keys(Action::Rotate)
                ));
            }
            Tool::TileOffset => {
                ui.weak("Drag to shift the tile; every copy follows.");
            }
            Tool::Terrain => {
                ui.weak("Left button: the terrain chosen in the Terrain panel; right button: terrain 1.");
            }
            _ => {}
        }
        ui.separator();
        ui.label("Tile edits");
        let mode = self.info.tiles.mode;
        let name = MODES.iter().find(|m| m.0 == mode).map_or("", |m| m.1);
        let mut chosen = None;
        egui::ComboBox::from_id_salt("ochre-tile-mode")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (m, label, tip) in MODES {
                    if ui
                        .selectable_label(m == mode, label)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        chosen = Some(m);
                    }
                }
            })
            .response
            .on_hover_text(
                "What drawing on a slot linked to a tile changes: the tile everywhere, or a new tile for that slot.",
            )
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Tile edit mode"));
        if let Some(m) = chosen
            && m != mode
        {
            let _ = self.command("set_tile_mode", json!({ "mode": m.name() }));
        }
    }

    /// The Tiles section: a bar of tile buttons, every tile, and what the
    /// stamp places.
    pub(super) fn tiles_panel(&mut self, ui: &mut egui::Ui) {
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        self.tile_bar(ui);
        let count = self.info.tiles.tiles.len();
        let unused = self.info.tiles.uses.iter().filter(|&&n| n == 0).count();
        if count == 0 {
            ui.weak(format!(
                "No tiles yet. New tile makes an empty one to draw; Add slot (or {} over a slot) takes one from the canvas.",
                keymap::shortcut(Action::AddTileHere).unwrap_or_default()
            ));
        } else {
            let tiles = if count == 1 {
                "1 tile".to_owned()
            } else {
                format!("{count} tiles")
            };
            let text = match unused {
                0 => tiles,
                n => format!("{tiles}, {n} unused"),
            };
            ui.horizontal(|ui| {
                ui.weak(text)
                    .on_hover_text("Tiles no slot shows are kept, dimmed and marked with a dot");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.tile_view_controls(ui);
                });
            });
            self.tile_thumbnails(ui, grid, count);
        }
        if self.tiles.clear {
            ui.label("Stamp: clears slots");
        } else if self.tiles.random.is_empty() {
            if let Some(c) = self.tiles.chosen {
                ui.label(format!("Stamp: tile {c}, {}", self.tiles.orient.describe()));
            }
        } else {
            self.random_mix(ui);
        }
    }

    /// The bar above the tiles: making, copying, editing and deleting
    /// tiles, the clear stamp, and tidying.
    fn tile_bar(&mut self, ui: &mut egui::Ui) {
        let chosen = self.tiles.chosen;
        let key = keymap::shortcut(Action::AddTileHere).unwrap_or_default();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icons::button(
                ui,
                Icon::Add,
                "New tile",
                "An empty tile at the end of the tileset, opened to draw on",
                true,
                false,
            )
            .clicked()
                && let Ok(outcome) = self.command("new_tile", json!({}))
            {
                self.choose_made(&outcome);
                self.tiles.editing = self.tiles.chosen;
            }
            if icons::button(
                ui,
                Icon::AddSlot,
                "Add slot",
                &format!(
                    "Then click a slot on the canvas to add it to the tileset (or point at a slot and press {key}). A slot showing a tile already there, turned or not, links to it."
                ),
                true,
                self.tiles.adding,
            )
            .clicked()
            {
                self.tiles.adding = !self.tiles.adding;
            }
            if icons::button(
                ui,
                Icon::Duplicate,
                "Duplicate tile",
                "A copy of the chosen tile, just after it",
                chosen.is_some(),
                false,
            )
            .clicked()
                && let Some(c) = chosen
                && let Ok(outcome) = self.command("duplicate_tile", json!({ "tile": c }))
            {
                self.choose_made(&outcome);
            }
            if icons::button(
                ui,
                Icon::Edit,
                "Edit tile",
                "Draw on the chosen tile, large, with copies of it round it to see its edges meet (or double-click a tile)",
                chosen.is_some(),
                self.tiles.editing.is_some(),
            )
            .clicked()
            {
                self.tiles.editing = chosen;
            }
            if icons::button(
                ui,
                Icon::Delete,
                "Delete tile",
                "Remove the chosen tile from the tileset. Slots that showed it keep their pixels.",
                chosen.is_some(),
                false,
            )
            .clicked()
                && let Some(c) = chosen
            {
                let _ = self.command("delete_tile", json!({ "tile": c }));
            }
            if icons::button(
                ui,
                Icon::Clear,
                "Clear stamp",
                "The tile stamp empties the slots it passes over: their pixels and their links go",
                true,
                self.tiles.clear,
            )
            .clicked()
            {
                self.tiles.clear = !self.tiles.clear;
                if self.tiles.clear {
                    self.select(Tool::Stamp);
                }
            }
            ui.separator();
            ui.menu_button("Tidy", |ui| {
                for (a, label, tip) in [
                    (
                        Action::AddAllTiles,
                        "Add all slots",
                        "Add every slot of the current layer with something drawn; repeats, turned or mirrored too, share one tile.",
                    ),
                    (
                        Action::MergeDuplicateTiles,
                        "Merge duplicates",
                        "Tiles that are the same picture, turned or mirrored too, become one.",
                    ),
                    (
                        Action::RemoveUnusedTiles,
                        "Remove unused",
                        "Remove tiles no slot shows.",
                    ),
                    (
                        Action::RelinkTiles,
                        "Relink",
                        "Link slots showing a tile to it, and unlink slots that no longer match theirs.",
                    ),
                ] {
                    if ui.button(label).on_hover_text(tip).clicked() {
                        action = Some(a);
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text("Add every slot, merge duplicates, remove unused tiles, relink");
        });
        if let Some(a) = action {
            self.tile_action(a);
        }
    }

    /// The thumbnails' size and how many go in a row, laid out from the
    /// right.
    fn tile_view_controls(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add(
            egui::DragValue::new(&mut self.prefs.tile_columns)
                .range(0..=MAX_TILE_COLUMNS)
                .custom_formatter(|n, _| {
                    if n < 0.5 {
                        "Auto".to_owned()
                    } else {
                        format!("{n} across")
                    }
                })
                .custom_parser(|text| {
                    let text = text.trim();
                    if text.eq_ignore_ascii_case("auto") {
                        Some(0.0)
                    } else {
                        text.trim_end_matches("across").trim().parse().ok()
                    }
                }),
        )
        .on_hover_text("How many tiles in a row: Auto fits the panel's width")
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, "Tile columns"));
        let size = self.prefs.tile_thumbnail;
        let at = TILE_THUMBNAILS.iter().position(|&s| s == size).unwrap_or(2);
        if icons::sized_button(
            ui,
            Icon::ZoomIn,
            "Larger tiles",
            "Show the tiles larger",
            at + 1 < TILE_THUMBNAILS.len(),
            false,
            20.0,
        )
        .clicked()
        {
            self.prefs.tile_thumbnail = TILE_THUMBNAILS[at + 1];
        }
        if icons::sized_button(
            ui,
            Icon::ZoomOut,
            "Smaller tiles",
            "Show the tiles smaller",
            at > 0,
            false,
            20.0,
        )
        .clicked()
        {
            self.prefs.tile_thumbnail = TILE_THUMBNAILS[at - 1];
        }
    }

    /// Chooses the tile a command just made, from its result.
    fn choose_made(&mut self, outcome: &Outcome) {
        if let Some(t) = outcome.data.as_ref().and_then(|d| d["tile"].as_u64()) {
            self.tiles.chosen = Some(t as usize);
            self.tiles.orient = Orient::IDENTITY;
            self.tiles.clear = false;
        }
    }

    /// Every tile as a thumbnail. A click chooses it for the stamp, a
    /// double-click opens it to draw on, Ctrl+click puts it in the random
    /// mix, and a drag moves it to another place in the tileset.
    fn tile_thumbnails(&mut self, ui: &mut egui::Ui, grid: Grid, count: usize) {
        let longest = self.prefs.tile_thumbnail as f32;
        let aspect = grid.tile_width as f32 / grid.tile_height as f32;
        let size = if aspect >= 1.0 {
            vec2(longest, longest / aspect)
        } else {
            vec2(longest * aspect, longest)
        };
        let cell = size + vec2(4.0, 4.0);
        let gap = 3.0;
        let across = match self.prefs.tile_columns {
            0 => (((ui.available_width() + gap) / (cell.x + gap)).floor() as usize).max(1),
            n => n as usize,
        };
        let mut clicked = None;
        let mut edit = None;
        let mut random_toggle = None;
        let mut rects = Vec::with_capacity(count);
        let dragging = self.tiles.drag;
        let pointer = ui.ctx().pointer_interact_pos();
        let target = |rects: &[Rect]| {
            let p = pointer?;
            rects
                .iter()
                .position(|r: &Rect| r.expand(gap / 2.0).contains(p))
        };
        egui::ScrollArea::horizontal()
            .id_salt("ochre-tiles")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(gap, gap);
                for first in (0..count).step_by(across) {
                    ui.horizontal(|ui| {
                        for i in first..(first + across).min(count) {
                            let (rect, response) =
                                ui.allocate_exact_size(cell, Sense::click_and_drag());
                            rects.push(rect);
                            self.paint_tile_thumbnail(ui, rect, i, &response, dragging);
                            let response = response.on_hover_text(self.thumbnail_tip(i));
                            if response.drag_started() {
                                self.tiles.drag = Some(i);
                            }
                            if response.is_pointer_button_down_on() {
                                self.tiles.press_ctrl = ui.input(|i| i.modifiers.command);
                            }
                            if response.clicked()
                                && (self.tiles.press_ctrl || ui.input(|i| i.modifiers.command))
                            {
                                random_toggle = Some(i);
                            } else if response.double_clicked() {
                                edit = Some(i);
                            } else if response.clicked() {
                                clicked = Some(i);
                            }
                        }
                    });
                }
            });
        // A tile being dragged: mark where it would go, and move it there
        // when the button is let go.
        if let Some(from) = self.tiles.drag {
            let to = target(&rects);
            if let Some(to) = to
                && to != from
            {
                let r = rects[to];
                let x = if to < from {
                    r.left() - gap / 2.0
                } else {
                    r.right() + gap / 2.0
                };
                ui.painter().line_segment(
                    [pos2(x, r.top()), pos2(x, r.bottom())],
                    (2.0, ui.visuals().selection.stroke.color),
                );
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.tiles.drag = None;
                if let Some(to) = to
                    && to != from
                    && self
                        .command("move_tile", json!({ "from": from, "to": to }))
                        .is_ok()
                {
                    self.tiles.follow_move(from, to);
                }
            }
        }
        if let Some(i) = clicked.or(edit) {
            if self.tiles.chosen != Some(i) {
                self.tiles.orient = Orient::IDENTITY;
            }
            self.tiles.chosen = Some(i);
            self.tiles.clear = false;
        }
        if clicked.is_some() {
            self.select(Tool::Stamp);
        }
        if edit.is_some() {
            self.tiles.editing = edit;
        }
        if let Some(i) = random_toggle {
            match self.tiles.random.iter().position(|(t, _)| *t == i) {
                Some(at) => {
                    self.tiles.random.remove(at);
                }
                None => self.tiles.random.push((i, 1)),
            }
            self.save_mix();
            self.tiles.clear = false;
            self.select(Tool::Stamp);
        }
    }

    /// One tile's thumbnail: the tile on a checkerboard, its frame, a dot
    /// and dimming when no slot shows it, and its weight in the random mix.
    fn paint_tile_thumbnail(
        &self,
        ui: &egui::Ui,
        rect: Rect,
        i: usize,
        response: &egui::Response,
        dragging: Option<usize>,
    ) {
        let inner = rect.shrink(2.0);
        let painter = ui.painter();
        let unused = self.info.tiles.uses.get(i).copied().unwrap_or(0) == 0;
        let cells = (inner.size() / 6.0).max(vec2(1.0, 1.0));
        let checker = Rect::from_min_max(Pos2::ZERO, pos2(cells.x / 2.0, cells.y / 2.0));
        let tint = if unused || dragging == Some(i) {
            Color32::from_gray(150)
        } else {
            Color32::WHITE
        };
        painter.image(self.checker.id(), inner, checker, tint);
        if let Some((_, t)) = self.tiles.textures.get(i) {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            painter.image(t.id(), inner, uv, tint);
        }
        let chosen = self.tiles.chosen == Some(i);
        let stroke = if chosen {
            (2.0, ui.visuals().selection.stroke.color)
        } else if response.hovered() {
            (1.0, ui.visuals().widgets.hovered.fg_stroke.color)
        } else {
            (1.0, Color32::from_gray(60))
        };
        painter.rect_stroke(rect, 2, stroke, StrokeKind::Inside);
        if unused {
            let at = rect.right_top() + vec2(-5.0, 5.0);
            painter.circle_filled(at, 3.5, Color32::from_black_alpha(200));
            painter.circle_filled(at, 2.5, UNUSED_DOT);
        }
        if let Some(&(_, w)) = self.tiles.random.iter().find(|(t, _)| *t == i) {
            let galley =
                painter.layout_no_wrap(format!("×{w}"), FontId::proportional(9.0), Color32::WHITE);
            let at = rect.right_bottom() - galley.size() - vec2(2.0, 2.0);
            let back = Rect::from_min_size(at, galley.size()).expand(1.0);
            painter.rect_filled(back, 2, Color32::from_black_alpha(190));
            painter.galley(at, galley, Color32::WHITE);
        }
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, chosen, format!("Tile {i}"))
        });
    }

    /// What a tile's thumbnail says when the pointer rests on it.
    fn thumbnail_tip(&self, i: usize) -> String {
        let shown = match self.info.tiles.uses.get(i).copied().unwrap_or(0) {
            0 => "unused: no slot shows it".to_owned(),
            1 => "shown in 1 slot".to_owned(),
            n => format!("shown in {n} slots"),
        };
        format!(
            "Tile {i}, {shown}.\nClick to stamp with it; double-click to draw on it.\nDrag to move it in the tileset; Ctrl+click to add it to the random mix, or take it out."
        )
    }

    /// The random mix: each tile's weight, taking tiles out, and whether
    /// they are turned and mirrored at random.
    /// Saves the mix as the panel now has it in the document, one undo
    /// step; an empty mix is forgotten.
    fn save_mix(&mut self) {
        let args = if self.tiles.random.is_empty() {
            json!({ "clear": true })
        } else {
            json!({
                "tiles": TileMix(self.tiles.random.clone()).text(),
                "turn": self.tiles.random_turn,
                "mirror": self.tiles.random_mirror,
            })
        };
        let _ = self.command("set_tile_mix", args);
    }

    fn random_mix(&mut self, ui: &mut egui::Ui) {
        ui.label("Stamp: one of these at random, by weight (kept with the document)");
        let mut remove = None;
        let mut changed = false;
        for (n, (tile, weight)) in self.tiles.random.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("Tile {tile}"));
                let r = ui
                    .add(
                        egui::DragValue::new(weight)
                            .range(1..=MAX_WEIGHT)
                            .prefix("×"),
                    )
                    .on_hover_text("How often it comes up compared with the others.");
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::SpinButton,
                        true,
                        format!("Weight of tile {tile}"),
                    )
                });
                // Saved once a drag ends, not at every step of it.
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    changed = true;
                }
                let out = ui
                    .small_button("×")
                    .on_hover_text("Take it out of the mix.");
                out.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Take tile {tile} out of the mix"),
                    )
                });
                if out.clicked() {
                    remove = Some(n);
                }
            });
        }
        if let Some(n) = remove {
            self.tiles.random.remove(n);
            changed = true;
        }
        let square = self.info.tiles.grid.is_some_and(|g| g.square());
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .checkbox(&mut self.tiles.random_turn, "Turn")
                .on_hover_text(if square {
                    "Turn each tile by a random number of quarter turns."
                } else {
                    "Turn each tile upside down or not, at random (tiles that are not square turn only by half turns)."
                })
                .changed();
            changed |= ui
                .checkbox(&mut self.tiles.random_mirror, "Mirror")
                .on_hover_text("Mirror each tile at random.")
                .changed();
            if ui
                .button("Clear mix")
                .on_hover_text("Back to stamping the chosen tile.")
                .clicked()
            {
                self.tiles.random.clear();
                changed = true;
            }
        });
        if changed {
            self.save_mix();
        }
    }

    /// The tile last under the pointer, repeated 3×3, to check its edges
    /// meet. It shows the canvas as drawn, so it updates while drawing.
    pub(super) fn seamless_preview(&mut self, ui: &mut egui::Ui) {
        let (Some(grid), Some(texture)) = (self.info.tiles.grid, &self.canvas) else {
            return;
        };
        let slot = self.tiles.focus.unwrap_or(0);
        let [w, h] = self.size;
        let (x, y) = grid.slot_origin(slot, w);
        let (tw, th) = (grid.tile_width as f32, grid.tile_height as f32);
        let uv = Rect::from_min_size(
            pos2(x as f32 / w as f32, y as f32 / h as f32),
            vec2(tw / w as f32, th / h as f32),
        );
        let ppp = ui.ctx().pixels_per_point();
        let room = ui.available_width().max(16.0);
        let fit = (room / (3.0 * tw)).min(SEAMLESS_HEIGHT / (3.0 * th));
        let scale = if fit * ppp >= 1.0 {
            (fit * ppp).floor() / ppp
        } else {
            fit
        };
        let one = vec2(tw, th) * scale;
        let (rect, response) = ui.allocate_exact_size(one * 3.0, Sense::hover());
        let painter = ui.painter_at(rect);
        let cells = (rect.size() / 8.0).max(vec2(1.0, 1.0));
        let checker = Rect::from_min_max(Pos2::ZERO, pos2(cells.x / 2.0, cells.y / 2.0));
        painter.image(self.checker.id(), rect, checker, Color32::WHITE);
        for j in 0..3 {
            for i in 0..3 {
                let min = rect.min + vec2(i as f32 * one.x, j as f32 * one.y);
                painter.image(
                    texture.id(),
                    Rect::from_min_size(min, one),
                    uv,
                    Color32::WHITE,
                );
            }
        }
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Seamless preview"));
        response.on_hover_text(format!(
                "The slot at column {}, row {}, nine times, to check that its edges meet. It follows the pointer.",
                x / grid.tile_width + 1,
                y / grid.tile_height + 1
            ));
    }

    /// The Tile grid dialog, filled in from the document.
    fn tile_grid_form(&self) -> super::Form {
        let grid = self.info.tiles.grid;
        super::Form::TileGrid {
            tiled: grid.is_some(),
            width: grid.map_or(16, |g| g.tile_width),
            height: grid.map_or(16, |g| g.tile_height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_short_on_the_canvas() {
        assert_eq!(short(TileRef::new(3, Orient::IDENTITY), false), "3");
        assert_eq!(
            short(TileRef::new(12, Orient::new(1, false)), false),
            "12 r90"
        );
        assert_eq!(
            short(TileRef::new(26, Orient::new(1, false)), true),
            "1A r90"
        );
        assert_eq!(
            short(TileRef::new(0, Orient::new(2, true)), false),
            "0 m r180"
        );
    }

    #[test]
    fn tile_pictures_use_the_palette() {
        let grid = Grid {
            tile_width: 2,
            tile_height: 1,
        };
        let colors = [Rgba::TRANSPARENT, Rgba::new(200, 10, 20, 255)];
        let image = tile_image(&[1, 0], grid, &colors);
        assert_eq!([image.width(), image.height()], [2, 1]);
        assert_eq!(image.pixels()[0], Color32::from_rgb(200, 10, 20));
        assert_eq!(image.pixels()[1], Color32::TRANSPARENT);
    }
}
