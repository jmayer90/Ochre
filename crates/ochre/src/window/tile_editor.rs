//! The tile editor: one tile drawn large, with copies of it
//! round it so its edges can be seen to meet, to draw on whether or not
//! any slot shows it. Every slot showing the tile follows. A stroke, a
//! fill or a pick is worked out here and sent as one `tile_pixels` command
//! on release, so it is one undo step and nothing an agent cannot do.

use std::collections::HashSet;

use eframe::egui::{self, Color32, Pos2, Rect, Sense, StrokeKind, pos2, vec2};
use ochre_core::Grid;
use ochre_core::shapes::Point;
use serde_json::json;

use super::App;
use super::icons::{self, Icon};

/// What the tile editor draws with. It keeps its own choice, so choosing
/// a tile with the stamp does not change it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TileTool {
    #[default]
    Pen,
    Eraser,
    Fill,
    Picker,
}

impl TileTool {
    const ALL: [(TileTool, Icon, &'static str, &'static str); 4] = [
        (
            TileTool::Pen,
            Icon::Pen,
            "Tile pen",
            "Draw on the tile: left button the main colour, right button the second",
        ),
        (
            TileTool::Eraser,
            Icon::Eraser,
            "Tile eraser",
            "Erase to colour 0 (see-through in most palettes)",
        ),
        (
            TileTool::Fill,
            Icon::Fill,
            "Tile fill",
            "Fill the touching pixels of one colour, inside the tile",
        ),
        (
            TileTool::Picker,
            Icon::Picker,
            "Tile picker",
            "Take a colour from the tile: left button sets the main colour, right the second",
        ),
    ];
}

/// A stroke on the tile so far: its colour and the tile's pixels it has
/// covered, in the order drawn.
pub(super) struct TileStroke {
    tile: usize,
    color: u8,
    points: Vec<Point>,
    seen: HashSet<Point>,
    /// The last point, in the view's own pixels (not wrapped into the
    /// tile), so a stroke crossing a copy's edge joins up.
    last: Point,
}

impl TileStroke {
    fn add(&mut self, (x, y): Point, grid: Grid) {
        let p = (
            x.rem_euclid(grid.tile_width as i32),
            y.rem_euclid(grid.tile_height as i32),
        );
        if self.seen.insert(p) {
            self.points.push(p);
        }
    }

    /// Every view pixel on the way from the last point to `to`.
    fn line_to(&mut self, to: Point, grid: Grid) {
        let (mut x, mut y) = self.last;
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut err = dx + dy;
        loop {
            self.add((x, y), grid);
            if (x, y) == to {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
        self.last = to;
    }
}

/// The pixels of one colour touching `at` inside the tile, four ways.
pub(super) fn tile_fill(pixels: &[u8], grid: Grid, at: Point) -> Vec<Point> {
    let (w, h) = (grid.tile_width as i32, grid.tile_height as i32);
    let index = |(x, y): Point| (y * w + x) as usize;
    let target = pixels[index(at)];
    let mut seen = vec![false; pixels.len()];
    let mut todo = vec![at];
    let mut out = Vec::new();
    seen[index(at)] = true;
    while let Some(p) = todo.pop() {
        out.push(p);
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let q = (p.0 + dx, p.1 + dy);
            if q.0 < 0 || q.1 < 0 || q.0 >= w || q.1 >= h {
                continue;
            }
            let i = index(q);
            if !seen[i] && pixels[i] == target {
                seen[i] = true;
                todo.push(q);
            }
        }
    }
    out
}

impl App {
    /// The tile editor's window, while a tile is open in it.
    pub(super) fn tile_editor(&mut self, ctx: &egui::Context) {
        let (Some(tile), Some(grid)) = (self.tiles.editing, self.info.tiles.grid) else {
            self.tiles.stroke = None;
            return;
        };
        let mut open = true;
        egui::Window::new(format!("Edit tile {tile}"))
            .id(egui::Id::unique("ochre-tile-editor"))
            .open(&mut open)
            .resizable(true)
            .default_pos(self.canvas_rect.min + vec2(16.0, 16.0))
            .default_size([380.0, 440.0])
            .min_size([180.0, 200.0])
            .show(ctx, |ui| self.tile_editor_ui(ui, tile, grid));
        if !open {
            self.tiles.editing = None;
            self.tiles.stroke = None;
        }
    }

    fn tile_editor_ui(&mut self, ui: &mut egui::Ui, tile: usize, grid: Grid) {
        let count = self.info.tiles.tiles.len();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (tool, icon, name, tip) in TileTool::ALL {
                let on = self.tiles.edit_tool == tool;
                if icons::button(ui, icon, name, tip, true, on).clicked() {
                    self.tiles.edit_tool = tool;
                }
            }
            ui.separator();
            if icons::button(
                ui,
                Icon::StepBack,
                "Previous tile",
                "Open the tile before this one",
                tile > 0,
                false,
            )
            .clicked()
            {
                self.open_tile(tile - 1);
            }
            if icons::button(
                ui,
                Icon::StepForward,
                "Next tile",
                "Open the tile after this one",
                tile + 1 < count,
                false,
            )
            .clicked()
            {
                self.open_tile(tile + 1);
            }
            let mut around = !self.tiles.alone;
            ui.checkbox(&mut around, "Copies round it")
                .on_hover_text("Show the tile with a copy on every side, to see its edges meet. Drawing on a copy draws on the tile.");
            self.tiles.alone = !around;
        });
        let shown = match self.info.tiles.uses.get(tile).copied().unwrap_or(0) {
            0 => "Unused: no slot shows it yet".to_owned(),
            1 => "Shown in 1 slot, which follows".to_owned(),
            n => format!("Shown in {n} slots, which all follow"),
        };
        ui.weak(shown);

        let reps = if self.tiles.alone { 1.0 } else { 3.0 };
        let (tw, th) = (grid.tile_width as f32, grid.tile_height as f32);
        let ppp = ui.ctx().pixels_per_point();
        let room = ui.available_size() - vec2(0.0, 20.0);
        let fit = (room.x / (reps * tw))
            .min(room.y / (reps * th))
            .max(1.0 / ppp);
        let scale = if fit * ppp >= 1.0 {
            (fit * ppp).floor() / ppp
        } else {
            fit
        };
        let one = vec2(tw, th) * scale;
        let (rect, response) = ui.allocate_exact_size(one * reps, Sense::click_and_drag());
        let centre = if self.tiles.alone {
            rect
        } else {
            Rect::from_min_size(rect.min + one, one)
        };
        self.tiles.editor_view = Some((centre, scale));
        let painter = ui.painter_at(rect);
        let cells = (rect.size() / 8.0).max(vec2(1.0, 1.0));
        let checker = Rect::from_min_max(Pos2::ZERO, pos2(cells.x / 2.0, cells.y / 2.0));
        painter.image(self.checker.id(), rect, checker, Color32::WHITE);
        // The part of that checkerboard behind `px`.
        let behind = |px: Rect| {
            let uv = |p: Pos2| ((p - rect.min) / 16.0).to_pos2();
            Rect::from_min_max(uv(px.min), uv(px.max))
        };
        let texture = self.tiles.textures.get(tile).map(|(_, t)| t.id());
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let pending: Vec<(Point, Color32)> = match &self.tiles.stroke {
            Some(s) if s.tile == tile => {
                let c = self.info.colors.get(s.color as usize).copied();
                let c = c.map_or(Color32::TRANSPARENT, |c| {
                    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
                });
                s.points.iter().map(|&p| (p, c)).collect()
            }
            _ => Vec::new(),
        };
        let n = reps as i32;
        for j in 0..n {
            for i in 0..n {
                let min = rect.min + vec2(i as f32 * one.x, j as f32 * one.y);
                let copy = Rect::from_min_size(min, one);
                let tint = if copy == centre {
                    Color32::WHITE
                } else {
                    Color32::from_gray(150)
                };
                if let Some(t) = texture {
                    painter.image(t, copy, uv, tint);
                }
                for &((x, y), c) in &pending {
                    let px = Rect::from_min_size(
                        min + vec2(x as f32, y as f32) * scale,
                        vec2(scale, scale),
                    );
                    // A see-through colour shows the checkerboard, not
                    // what it replaces.
                    if c.a() < 255 {
                        painter.image(self.checker.id(), px, behind(px), tint);
                    }
                    painter.rect_filled(px, 0, c);
                }
            }
        }
        if scale * ppp >= 6.0 {
            let line = (1.0 / ppp, Color32::from_black_alpha(40));
            for x in 1..grid.tile_width {
                let x = centre.min.x + x as f32 * scale;
                painter.line_segment([pos2(x, centre.min.y), pos2(x, centre.max.y)], line);
            }
            for y in 1..grid.tile_height {
                let y = centre.min.y + y as f32 * scale;
                painter.line_segment([pos2(centre.min.x, y), pos2(centre.max.x, y)], line);
            }
        }
        painter.rect_stroke(
            centre,
            0,
            (1.0, ui.visuals().selection.stroke.color),
            StrokeKind::Outside,
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Image, true, format!("Tile {tile}, large"))
        });

        // The view's pixel under the pointer, counted from the top left
        // copy; the tile's own pixel wraps it into the tile.
        let view_pixel = |p: Pos2| -> Point {
            let d = (p - rect.min) / scale;
            (d.x.floor() as i32, d.y.floor() as i32)
        };
        let wrap = |(x, y): Point| -> Point {
            (
                x.rem_euclid(grid.tile_width as i32),
                y.rem_euclid(grid.tile_height as i32),
            )
        };
        let hover = response.hover_pos().map(view_pixel);
        match hover.map(wrap) {
            Some((x, y)) => ui.weak(format!("x {x}, y {y}")),
            None => ui.weak(" "),
        };

        let input = ui.input(|i| {
            (
                i.pointer.button_down(egui::PointerButton::Secondary),
                i.pointer.any_down(),
                i.pointer.interact_pos(),
            )
        });
        let (secondary, any_down, at) = input;
        let button = if secondary {
            egui::PointerButton::Secondary
        } else {
            egui::PointerButton::Primary
        };
        if !any_down {
            self.tiles.pressed = false;
        }
        // One press fills or starts a stroke once; the picker follows the
        // pointer while the button is held.
        let again = !self.tiles.pressed || self.tiles.edit_tool == TileTool::Picker;
        if response.is_pointer_button_down_on()
            && self.tiles.stroke.is_none()
            && again
            && let Some(p) = at.filter(|p| rect.contains(*p)).map(view_pixel)
        {
            self.tiles.pressed = true;
            self.tile_press(tile, grid, wrap(p), p, button);
        }
        if let Some(stroke) = &mut self.tiles.stroke {
            if any_down {
                if let Some(p) = at.map(view_pixel) {
                    stroke.line_to(p, grid);
                }
            } else {
                self.finish_tile_stroke();
            }
        }
    }

    /// The button pressed on the tile at `p` (the view's own pixel `raw`).
    fn tile_press(
        &mut self,
        tile: usize,
        grid: Grid,
        p: Point,
        raw: Point,
        button: egui::PointerButton,
    ) {
        let (color, _) = self.colors(button);
        let Some(pixels) = self.info.tiles.tiles.get(tile).cloned() else {
            return;
        };
        match self.tiles.edit_tool {
            TileTool::Picker => {
                let index = pixels[(p.1 * grid.tile_width as i32 + p.0) as usize];
                if button == egui::PointerButton::Secondary {
                    self.secondary = index;
                } else {
                    self.primary = index;
                }
            }
            TileTool::Fill => {
                let points = tile_fill(&pixels, grid, p);
                self.send_tile_pixels(tile, &points, color);
            }
            TileTool::Pen | TileTool::Eraser => {
                let color = if self.tiles.edit_tool == TileTool::Eraser {
                    0
                } else {
                    color
                };
                let mut stroke = TileStroke {
                    tile,
                    color,
                    points: Vec::new(),
                    seen: HashSet::new(),
                    last: raw,
                };
                stroke.add(raw, grid);
                self.tiles.stroke = Some(stroke);
            }
        }
    }

    /// Sends the stroke so far, as one undo step.
    pub(super) fn finish_tile_stroke(&mut self) {
        if let Some(s) = self.tiles.stroke.take() {
            self.send_tile_pixels(s.tile, &s.points, s.color);
        }
    }

    fn send_tile_pixels(&mut self, tile: usize, points: &[Point], color: u8) {
        if points.is_empty() {
            return;
        }
        let points: Vec<[i32; 2]> = points.iter().map(|&(x, y)| [x, y]).collect();
        let _ = self.command(
            "tile_pixels",
            json!({ "tile": tile, "points": points, "color": color }),
        );
    }

    /// Opens tile `t` in the editor, and chooses it for the stamp.
    fn open_tile(&mut self, t: usize) {
        self.finish_tile_stroke();
        self.tiles.editing = Some(t);
        self.tiles.chosen = Some(t);
        self.tiles.clear = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fill_stays_in_the_tile_and_its_colour() {
        let grid = Grid {
            tile_width: 3,
            tile_height: 2,
        };
        // 0 0 1
        // 1 0 1
        let pixels = [0, 0, 1, 1, 0, 1];
        let mut got = tile_fill(&pixels, grid, (0, 0));
        got.sort();
        assert_eq!(got, [(0, 0), (1, 0), (1, 1)]);
        assert_eq!(tile_fill(&pixels, grid, (2, 1)).len(), 2);
    }

    #[test]
    fn a_stroke_across_copies_wraps_into_the_tile() {
        let grid = Grid {
            tile_width: 4,
            tile_height: 4,
        };
        let mut s = TileStroke {
            tile: 0,
            color: 1,
            points: Vec::new(),
            seen: HashSet::new(),
            last: (2, 5),
        };
        s.add((2, 5), grid);
        s.line_to((6, 5), grid);
        // x 2..=6 on view row 5 is tile row 1: 2, 3, 0, 1 (6 wraps to 2).
        assert_eq!(s.points, [(2, 1), (3, 1), (0, 1), (1, 1)]);
    }
}
