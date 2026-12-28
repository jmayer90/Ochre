//! Terrain in the window: the Terrain section (choosing a set
//! and a terrain, making and generating sets, giving the chosen tile its
//! terrain) and the terrain brush. Every change runs a registry command
//! (`add_terrain_set`, `generate_terrain`, `set_terrain_tile`,
//! `paint_terrain`, `delete_terrain_set`), so the window does nothing an
//! agent cannot. A brush drag marks corners or slots, shows the tiles they
//! will get (worked out by the core as `paint_terrain` would place them),
//! and paints them on release, as one undo step.

use std::collections::HashMap;

use eframe::egui::{
    self, Color32, PointerButton, Rect, Sense, StrokeKind, TextureHandle, TextureOptions, pos2,
    vec2,
};
use ochre_core::TileRef;
use ochre_core::shapes::Point;
use ochre_core::terrain::{Layout, PLACES, TerrainKind, TerrainSet};
use ochre_core::tiles::oriented;
use serde_json::json;

use super::menus::Form;
use super::{App, Gesture};
use crate::keymap::{self, Action};
use crate::tools::Tool;

/// The terrain brush's choices, and the points a drag has passed.
#[derive(Default)]
pub(super) struct TerrainView {
    /// The chosen set, by its place in the document's list.
    pub set: usize,
    /// The chosen terrain, from 1; none yet means the set's highest.
    pub terrain: Option<u8>,
    /// Points the brush has passed while held, in canvas pixels.
    pub points: Vec<Point>,
    /// The terrain the held brush paints.
    pub painting: u8,
    /// While the brush is held: each slot it will change and the link it
    /// will get, worked out for this many points at this document
    /// revision, and the tiles' pictures as they will be turned.
    pub preview: Vec<(usize, TileRef)>,
    preview_key: Option<(usize, u64)>,
    preview_textures: HashMap<TileRef, TextureHandle>,
}

/// The places of a tile laid out as a 3x3 grid, row by row.
const GRID_PLACES: [usize; 9] = [7, 0, 1, 6, 8, 2, 5, 4, 3];

/// A set's kinds as the New terrain set dialog offers them.
pub(super) const KINDS: [(TerrainKind, &str, &str); 3] = [
    (
        TerrainKind::Corner,
        "Corners (dual grid)",
        "Each tile has a terrain at its four corners; the brush paints where slots meet.",
    ),
    (
        TerrainKind::Mixed,
        "Corners and edges (blob)",
        "Each tile has a terrain at its corners, edges and centre; the brush paints whole slots.",
    ),
    (
        TerrainKind::Edge,
        "Edges",
        "Each tile has a terrain at its four edges and centre; the brush paints whole slots.",
    ),
];

/// The generator's layouts as the dialog offers them.
pub(super) const LAYOUTS: [(Layout, &str, &str); 2] = [
    (
        Layout::DualGrid,
        "Dual grid, 16 tiles",
        "Six square pieces, left to right: no terrain; terrain in the bottom right corner; in the bottom half; in the top left and bottom right corners; everywhere but the top left corner; everywhere. Turned, they make all 16.",
    ),
    (
        Layout::Blob,
        "Blob, 47 tiles",
        "Six pieces, left to right: the background; an island of terrain alone; a strip running left to right; a strip running up and down; a cross (four sides joined, corners open); the inside. Their quarters make all 47, and the background.",
    ),
];

impl App {
    fn terrain_set(&self) -> Option<&TerrainSet> {
        self.info.terrains.get(self.terrain.set)
    }

    /// The terrain the brush paints with the primary button.
    fn chosen_terrain(&self) -> u8 {
        let Some(set) = self.terrain_set() else {
            return 1;
        };
        let n = set.terrains.len() as u8;
        self.terrain
            .terrain
            .filter(|t| (1..=n).contains(t))
            .unwrap_or(n)
    }

    /// A press with the terrain brush: the left button paints the chosen
    /// terrain, the right button terrain 1 (the background).
    pub(super) fn begin_terrain_gesture(
        &mut self,
        at: Point,
        button: PointerButton,
    ) -> Option<Gesture> {
        let Some(set) = self.terrain_set() else {
            self.tell((
                "Make a terrain set in the Terrain panel first".into(),
                false,
            ));
            return None;
        };
        if set.tiles.is_empty() {
            self.tell((
                format!(
                    "Terrain set \"{}\" has no tiles yet: give tiles their terrain in the Terrain panel",
                    set.name
                ),
                false,
            ));
            return None;
        }
        self.terrain.painting = match button {
            PointerButton::Primary => self.chosen_terrain(),
            _ => 1,
        };
        self.end_live();
        self.terrain.points = vec![at];
        Some(Gesture::Terrain { button })
    }

    /// The brush moving while held: every point on the way, a half tile
    /// apart, so no corner or slot is skipped.
    pub(super) fn terrain_over(&mut self, at: Point) {
        let (Some(grid), Some(&last)) = (self.info.tiles.grid, self.terrain.points.last()) else {
            return;
        };
        let step = (grid.tile_width.min(grid.tile_height) as i32 / 2).max(1);
        let (dx, dy) = (at.0 - last.0, at.1 - last.1);
        let n = (dx.abs().max(dy.abs()) / step).max(1);
        for i in 1..=n {
            let p = (last.0 + dx * i / n, last.1 + dy * i / n);
            if self.terrain.points.last() != Some(&p) {
                self.terrain.points.push(p);
            }
        }
    }

    /// Paints the terrain at every point the drag passed, as one step.
    pub(super) fn finish_terrain(&mut self) {
        let points = std::mem::take(&mut self.terrain.points);
        let Some(set) = self.terrain_set() else {
            return;
        };
        let name = set.name.clone();
        let points: Vec<[i32; 2]> = points.iter().map(|&(x, y)| [x, y]).collect();
        let _ = self.command(
            "paint_terrain",
            json!({ "set": name, "terrain": self.terrain.painting, "points": points }),
        );
    }

    /// Works out the tiles the held brush will place, when the drag has
    /// passed new points or the document changed, and uploads their
    /// pictures; forgets them once the brush is let go.
    pub(super) fn update_terrain_preview(&mut self, ctx: &egui::Context) {
        if !matches!(self.gesture, Some(Gesture::Terrain { .. })) || self.terrain.points.is_empty()
        {
            if self.terrain.preview_key.is_some() {
                self.terrain.preview.clear();
                self.terrain.preview_key = None;
                self.terrain.preview_textures.clear();
            }
            return;
        }
        let key = (self.terrain.points.len(), self.shown);
        if self.terrain.preview_key == Some(key) {
            return;
        }
        self.terrain.preview_key = Some(key);
        let (Some(set), Some(grid)) = (self.terrain_set(), self.info.tiles.grid) else {
            return;
        };
        let name = set.name.clone();
        let points: Vec<(i32, i32)> = self.terrain.points.clone();
        let preview = super::link::lock(&self.shared)
            .session
            .preview_terrain(&name, self.terrain.painting, &points)
            .unwrap_or_default();
        for &(_, r) in &preview {
            let Some(tile) = self.info.tiles.tiles.get(r.tile as usize) else {
                continue;
            };
            if !self.terrain.preview_textures.contains_key(&r) {
                let pixels = oriented(tile, r.orient, &grid);
                let image = super::tiles::tile_image(&pixels, grid, &self.info.colors);
                let texture = ctx.load_texture("terrain preview", image, TextureOptions::NEAREST);
                self.terrain.preview_textures.insert(r, texture);
            }
        }
        self.terrain.preview = preview;
    }

    /// Where the brush would paint for canvas pixel `at`: a corner where
    /// slots meet (column, row of corners) or a slot (column, row).
    fn brush_spot(&self, at: Point, corner: bool) -> Option<(i32, i32)> {
        let grid = self.info.tiles.grid?;
        let (tw, th) = (grid.tile_width as i32, grid.tile_height as i32);
        let [w, h] = self.size;
        let (cols, rows) = (grid.columns(w) as i32, grid.rows(h) as i32);
        let spot = if corner {
            (
                (at.0 + tw / 2).div_euclid(tw),
                (at.1 + th / 2).div_euclid(th),
            )
        } else {
            (at.0.div_euclid(tw), at.1.div_euclid(th))
        };
        let (mc, mr) = if corner {
            (cols, rows)
        } else {
            (cols - 1, rows - 1)
        };
        ((0..=mc).contains(&spot.0) && (0..=mr).contains(&spot.1)).then_some(spot)
    }

    /// The brush's marks over the canvas: the corners or slots a drag has
    /// passed, and where it would paint now.
    pub(super) fn paint_terrain_marks(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        scale: f32,
        ppp: f32,
        hover: Option<Point>,
    ) {
        if self.tool != Tool::Terrain {
            return;
        }
        let (Some(grid), Some(set)) = (self.info.tiles.grid, self.terrain_set()) else {
            return;
        };
        let corner = set.kind == TerrainKind::Corner;
        let (tw, th) = (
            grid.tile_width as f32 * scale,
            grid.tile_height as f32 * scale,
        );
        // The tiles the drag will place, over what is there now.
        let cols = grid.columns(self.size[0]) as usize;
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for (slot, r) in &self.terrain.preview {
            if let Some(texture) = self.terrain.preview_textures.get(r) {
                let rect = Rect::from_min_size(
                    canvas.min + vec2((slot % cols) as f32 * tw, (slot / cols) as f32 * th),
                    vec2(tw, th),
                );
                painter.image(texture.id(), rect, uv, Color32::WHITE);
            }
        }
        let mut spots: Vec<(i32, i32)> = Vec::new();
        for &p in &self.terrain.points {
            if let Some(s) = self.brush_spot(p, corner)
                && !spots.contains(&s)
            {
                spots.push(s);
            }
        }
        let hovered = hover.and_then(|p| self.brush_spot(p, corner));
        let mark = |(c, r): (i32, i32), strong: bool| {
            let fill = if strong {
                Color32::from_rgba_unmultiplied(255, 255, 255, 110)
            } else {
                Color32::TRANSPARENT
            };
            if corner {
                let centre = canvas.min + vec2(c as f32 * tw, r as f32 * th);
                let radius = (tw.min(th) * 0.3).clamp(3.0, 12.0);
                painter.circle(
                    centre,
                    radius,
                    fill,
                    (3.0 / ppp, Color32::from_black_alpha(160)),
                );
                painter.circle_stroke(centre, radius, (1.0 / ppp, Color32::WHITE));
            } else {
                let rect = Rect::from_min_size(
                    canvas.min + vec2(c as f32 * tw, r as f32 * th),
                    vec2(tw, th),
                );
                painter.rect_filled(rect, 0, fill);
                painter.rect_stroke(
                    rect,
                    0,
                    (3.0 / ppp, Color32::from_black_alpha(160)),
                    StrokeKind::Inside,
                );
                painter.rect_stroke(rect, 0, (1.0 / ppp, Color32::WHITE), StrokeKind::Inside);
            }
        };
        // Over the preview's tiles a mark is only an outline, so the tiles
        // show.
        let fill = self.terrain.preview.is_empty();
        for &s in &spots {
            mark(s, fill);
        }
        if let Some(s) = hovered
            && !spots.contains(&s)
        {
            mark(s, false);
        }
    }

    /// The Terrain section: the set and terrain the brush paints, making
    /// and generating sets, and the chosen tile's terrain.
    pub(super) fn terrain_panel(&mut self, ui: &mut egui::Ui) {
        if self.info.tiles.grid.is_none() {
            return;
        }
        let sets: Vec<String> = self.info.terrains.iter().map(|t| t.name.clone()).collect();
        if sets.is_empty() {
            ui.weak("No terrain sets yet. Draw six pieces in a row and use Generate, or make a set and give tiles their terrain.");
        } else {
            if self.terrain.set >= sets.len() {
                self.terrain.set = 0;
            }
            let mut chosen = self.terrain.set;
            egui::ComboBox::from_id_salt("ochre-terrain-set")
                .selected_text(&sets[chosen])
                .show_ui(ui, |ui| {
                    for (i, name) in sets.iter().enumerate() {
                        ui.selectable_value(&mut chosen, i, name);
                    }
                })
                .response
                .on_hover_text("The terrain set the brush paints with.")
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Terrain set")
                });
            if chosen != self.terrain.set {
                self.terrain.set = chosen;
                self.terrain.terrain = None;
            }
            let set = self.info.terrains[self.terrain.set].clone();
            let current = self.chosen_terrain();
            ui.horizontal_wrapped(|ui| {
                for (i, name) in set.terrains.iter().enumerate() {
                    let n = i as u8 + 1;
                    if ui
                        .selectable_label(current == n, format!("{n} {name}"))
                        .on_hover_text("Paint this terrain with the brush's left button; the right button paints terrain 1.")
                        .clicked()
                    {
                        self.terrain.terrain = Some(n);
                        self.select(Tool::Terrain);
                    }
                }
            });
            let tiles = set.tiles.len();
            ui.weak(format!(
                "{}, {tiles} tile{}. {} paints.",
                match set.kind {
                    TerrainKind::Corner => "Corners",
                    TerrainKind::Edge => "Edges",
                    TerrainKind::Mixed => "Corners and edges",
                },
                if tiles == 1 { "" } else { "s" },
                keymap::shortcut(Action::TerrainBrush).unwrap_or_default()
            ));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(self.tool == Tool::Terrain, "Brush")
                .on_hover_text(Tool::Terrain.tooltip())
                .clicked()
            {
                self.select(Tool::Terrain);
            }
            if ui
                .button("New set…")
                .on_hover_text("Make a terrain set, then give tiles their terrain below.")
                .clicked()
            {
                self.form = Some(Form::AddTerrainSet {
                    name: String::new(),
                    kind: 0,
                    terrains: "background, ground".into(),
                });
            }
            if ui
                .button("Generate…")
                .on_hover_text("Make a whole set from six pieces drawn in a row.")
                .clicked()
            {
                self.form = Some(self.generate_form());
            }
            if ui
                .add_enabled(!sets.is_empty(), egui::Button::new("Delete set"))
                .on_hover_text("Remove the terrain set; its tiles stay.")
                .clicked()
                && let Some(set) = self.terrain_set()
            {
                let name = set.name.clone();
                let _ = self.command("delete_terrain_set", json!({ "set": name }));
            }
        });
        if !sets.is_empty() {
            self.terrain_tile_editor(ui);
        }
    }

    /// The Generate terrain dialog, its first piece the slot last pointed
    /// at.
    fn generate_form(&self) -> Form {
        let (column, row) = match (self.tiles.focus, self.info.tiles.grid) {
            (Some(slot), Some(grid)) => {
                let cols = grid.columns(self.size[0]) as usize;
                ((slot % cols) as u32, (slot / cols) as u32)
            }
            _ => (0, 0),
        };
        Form::GenerateTerrain {
            name: format!("terrain {}", self.info.terrains.len() + 1),
            layout: 0,
            terrain: "ground".into(),
            background: "background".into(),
            column,
            row,
            lay_out: false,
            place_column: 0,
            place_row: row + 1,
            extend: false,
        }
    }

    /// The chosen tile's terrain in the chosen set, as a 3x3 grid of
    /// places: a click gives a place the chosen terrain, a right-click
    /// clears it.
    fn terrain_tile_editor(&mut self, ui: &mut egui::Ui) {
        let Some(set) = self.terrain_set().cloned() else {
            return;
        };
        let Some(tile) = self.tiles.chosen else {
            ui.weak("Choose a tile in the Tiles panel to give it terrain.");
            return;
        };
        ui.label(format!("Tile {tile} in \"{}\"", set.name));
        let wang = set.tiles.get(&(tile as u16)).copied().unwrap_or([0; 9]);
        let paint = self.chosen_terrain();
        let mut change = None;
        egui::Grid::new("ochre-terrain-tile")
            .spacing(vec2(2.0, 2.0))
            .show(ui, |ui| {
                for (n, &place) in GRID_PLACES.iter().enumerate() {
                    let used = set.kind.uses(place);
                    let value = wang[place];
                    let text = match value {
                        0 if used => "·".to_owned(),
                        0 => String::new(),
                        v => v.to_string(),
                    };
                    let (rect, response) = ui.allocate_exact_size(
                        vec2(22.0, 22.0),
                        if used { Sense::click() } else { Sense::hover() },
                    );
                    let visuals = ui.style().interact(&response);
                    let fill = if used {
                        visuals.bg_fill
                    } else {
                        ui.visuals().faint_bg_color
                    };
                    ui.painter().rect_filled(rect, 2, fill);
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &text,
                        egui::FontId::proportional(12.0),
                        visuals.text_color(),
                    );
                    let label = format!("{} terrain", PLACES[place].replace('_', " "));
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, used, &label)
                    });
                    if used {
                        let response = response.on_hover_text(format!(
                            "The {}: {}. Click for terrain {paint}; right-click for none.",
                            PLACES[place].replace('_', " "),
                            match value {
                                0 => "none".to_owned(),
                                v => set
                                    .terrains
                                    .get(v as usize - 1)
                                    .cloned()
                                    .unwrap_or_default(),
                            }
                        ));
                        if response.clicked() {
                            change = Some((place, paint));
                        } else if response.secondary_clicked() {
                            change = Some((place, 0));
                        }
                    }
                    if n % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        if let Some((place, value)) = change
            && wang[place] != value
        {
            let mut args = json!({ "set": set.name, "tile": tile });
            args[PLACES[place]] = json!(value);
            let _ = self.command("set_terrain_tile", args);
        }
    }

    /// Runs the terrain dialogs' commands once confirmed.
    pub(super) fn confirm_terrain_form(&mut self, form: &Form) {
        match form {
            Form::AddTerrainSet {
                name,
                kind,
                terrains,
            } => {
                let made = self.command(
                    "add_terrain_set",
                    json!({ "name": name, "kind": KINDS[*kind].0.name(), "terrains": terrains }),
                );
                if made.is_ok() {
                    self.terrain.set = self.info.terrains.len();
                    self.terrain.terrain = None;
                }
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
                let Some(grid) = self.info.tiles.grid else {
                    return;
                };
                let (tw, th) = (grid.tile_width, grid.tile_height);
                let mut args = json!({
                    "name": name,
                    "layout": Layout::NAMES[*layout],
                    "x": column * tw,
                    "y": row * th,
                    "terrain": terrain,
                    "background": background,
                    "extend": extend,
                });
                if *lay_out {
                    args["place_x"] = json!(place_column * tw);
                    args["place_y"] = json!(place_row * th);
                }
                if self.command("generate_terrain", args).is_ok() {
                    // The set made, or the one added to; its new terrain.
                    self.terrain.set = self
                        .info
                        .terrains
                        .iter()
                        .position(|s| s.name == *name)
                        .unwrap_or(0);
                    self.terrain.terrain = None;
                }
            }
            _ => {}
        }
    }
}

/// The New terrain set dialog's fields.
pub(super) fn add_set_fields(
    ui: &mut egui::Ui,
    name: &mut String,
    kind: &mut usize,
    terrains: &mut String,
) {
    ui.heading("New terrain set");
    text_field(ui, "Name", name, "Terrain set name");
    ui.horizontal(|ui| {
        ui.label("Kind");
        egui::ComboBox::from_id_salt("ochre-terrain-kind")
            .selected_text(KINDS[*kind].1)
            .show_ui(ui, |ui| {
                for (i, (_, label, tip)) in KINDS.iter().enumerate() {
                    ui.selectable_value(kind, i, *label).on_hover_text(*tip);
                }
            })
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Terrain kind"));
    });
    ui.weak(KINDS[*kind].2);
    text_field(ui, "Terrains", terrains, "Terrain names");
    ui.weak("Separated by commas; the first is terrain 1, usually the background.");
}

/// The Generate terrain dialog's fields. With `extend` the tiles join the
/// set called `name`, which ticking the box fills in with the chosen set.
#[allow(clippy::too_many_arguments)]
pub(super) fn generate_fields(
    ui: &mut egui::Ui,
    (name, extend, chosen): (&mut String, &mut bool, Option<&str>),
    layout: &mut usize,
    terrain: &mut String,
    background: &mut String,
    (column, row): (&mut u32, &mut u32),
    lay_out: &mut bool,
    (place_column, place_row): (&mut u32, &mut u32),
) {
    ui.heading("Generate terrain");
    text_field(ui, "Set name", name, "Terrain set name");
    if ui
        .checkbox(extend, "Add to this set")
        .on_hover_text("Add these two terrains' tiles to an existing set made with the same layout, so it holds more terrains: generate them a pair at a time, such as dirt and grass, then dirt and water, then grass and water. For the blob the background must come earlier in the set than the terrain.")
        .changed()
        && *extend
        && let Some(chosen) = chosen
    {
        *name = chosen.to_owned();
    }
    ui.horizontal(|ui| {
        ui.label("Layout");
        egui::ComboBox::from_id_salt("ochre-terrain-layout")
            .selected_text(LAYOUTS[*layout].1)
            .show_ui(ui, |ui| {
                for (i, (_, label, _)) in LAYOUTS.iter().enumerate() {
                    ui.selectable_value(layout, i, *label);
                }
            })
            .response
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Terrain layout")
            });
    });
    ui.label(LAYOUTS[*layout].2);
    slot_fields(ui, "Pieces from column", column, row, "Pieces");
    text_field(ui, "Terrain", terrain, "Terrain name");
    text_field(ui, "Background", background, "Background name");
    ui.checkbox(lay_out, "Lay the tiles out on the canvas")
        .on_hover_text("In a block of empty slots: 4x4 for the dual grid, 8x6 for the blob.");
    if *lay_out {
        slot_fields(ui, "From column", place_column, place_row, "Layout");
    }
    ui.weak("Then touch up the tiles by drawing on them.");
}

fn text_field(ui: &mut egui::Ui, label: &str, text: &mut String, name: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::TextEdit::singleline(text).desired_width(160.0))
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    });
}

fn slot_fields(ui: &mut egui::Ui, label: &str, column: &mut u32, row: &mut u32, name: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::DragValue::new(column).range(0..=4095))
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::SpinButton, true, format!("{name} column"))
            });
        ui.label("row");
        ui.add(egui::DragValue::new(row).range(0..=4095))
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::SpinButton, true, format!("{name} row"))
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_grid_shows_every_place_once() {
        let mut seen = GRID_PLACES.to_vec();
        seen.sort();
        assert_eq!(seen, (0..9).collect::<Vec<_>>());
        // Top left first, centre in the middle, bottom right last.
        assert_eq!(PLACES[GRID_PLACES[0]], "top_left");
        assert_eq!(PLACES[GRID_PLACES[4]], "centre");
        assert_eq!(PLACES[GRID_PLACES[8]], "bottom_right");
    }

    #[test]
    fn dialog_choices_match_the_core() {
        assert_eq!(LAYOUTS.len(), Layout::NAMES.len());
        for (i, (layout, ..)) in LAYOUTS.iter().enumerate() {
            assert_eq!(Layout::from_name(Layout::NAMES[i]), Some(*layout));
        }
        assert_eq!(KINDS.len(), TerrainKind::NAMES.len());
    }
}
