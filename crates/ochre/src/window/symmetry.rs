//! Symmetry in the window: the Mirror menu in the options bar,
//! the axes drawn as thin guides over the canvas, and moving them with the
//! mouse. Every change is a `set_symmetry` command, so the window does
//! nothing an agent cannot; the drawing itself is mirrored by the core.

use eframe::egui::{self, Color32, Pos2, Rect, pos2, vec2};
use ochre_core::Symmetry;
use ochre_core::symmetry::half;
use serde_json::json;

use super::{App, Gesture};
use crate::keymap::{self, Action};

/// The guides: a see-through magenta (premultiplied), unlike the tile lines.
const GUIDE: Color32 = Color32::from_rgba_premultiplied(180, 55, 150, 200);
/// Per-tile guides show once a tile is this many points across.
const TILE_GUIDES_FROM: f32 = 12.0;

/// The axes, as the Mirror menu lists them, with their actions.
const AXES: [(Action, &str); 4] = [
    (
        Action::MirrorLeftRight,
        "Mirror left and right, across a vertical axis.",
    ),
    (
        Action::MirrorTopBottom,
        "Mirror top and bottom, across a horizontal axis.",
    ),
    (
        Action::MirrorDiagonal,
        "Mirror across the diagonal running down to the right.",
    ),
    (
        Action::MirrorAntidiagonal,
        "Mirror across the diagonal running up to the right.",
    ),
];

/// Which setting an axis action turns on and off.
fn axis(s: &mut Symmetry, action: Action) -> Option<(&'static str, &mut bool)> {
    Some(match action {
        Action::MirrorLeftRight => ("left_right", &mut s.left_right),
        Action::MirrorTopBottom => ("top_bottom", &mut s.top_bottom),
        Action::MirrorDiagonal => ("diagonal", &mut s.diagonal),
        Action::MirrorAntidiagonal => ("antidiagonal", &mut s.antidiagonal),
        Action::MirrorPerTile => ("per_tile", &mut s.per_tile),
        _ => return None,
    })
}

impl App {
    /// The symmetry as shown: with the axes where a drag has them.
    fn shown_symmetry(&self) -> Symmetry {
        let mut s = self.info.symmetry;
        if let Some(c) = self.axes_preview {
            s.centre = Some(c);
        }
        s
    }

    /// Runs a menu item or shortcut that belongs to symmetry.
    pub(super) fn symmetry_action(&mut self, action: Action) -> bool {
        let mut wanted = self.info.symmetry;
        if let Some((name, on)) = axis(&mut wanted, action) {
            let value = !*on;
            let _ = self.command("set_symmetry", json!({ name: value }));
            return true;
        }
        match action {
            Action::MoveAxes => {
                self.moving_axes = !self.moving_axes;
                if self.moving_axes {
                    self.moving_reference = false;
                }
            }
            Action::CentreAxes => {
                let _ = self.command("set_symmetry", json!({ "middle": true }));
            }
            _ => return false,
        }
        true
    }

    /// What the Mirror menu's button says: "Mirror: off", "Mirror: 2 axes".
    fn mirror_label(&self) -> String {
        let s = self.info.symmetry;
        let axes = [s.left_right, s.top_bottom, s.diagonal, s.antidiagonal]
            .into_iter()
            .filter(|&on| on)
            .count();
        let tile = if s.per_tile { ", per tile" } else { "" };
        match axes {
            0 => "Mirror: off".into(),
            1 => format!("Mirror: 1 axis{tile}"),
            n => format!("Mirror: {n} axes{tile}"),
        }
    }

    /// The Mirror menu in the options bar: the axes, where they cross, and
    /// whether they repeat in every tile.
    pub(super) fn symmetry_menu(&mut self, ui: &mut egui::Ui) {
        let s = self.info.symmetry;
        let [w, h] = self.size;
        let grid = self.info.tiles.grid;
        let mut chosen = None;
        let response = ui.menu_button(self.mirror_label(), |ui| {
            for (action, tip) in AXES {
                let mut wanted = s;
                let Some((_, on)) = axis(&mut wanted, action) else {
                    continue;
                };
                let now = *on;
                *on = true;
                let refused = wanted.check(w, h, grid).err().filter(|_| !now);
                let button = egui::Button::new(action.label()).selected(now);
                let response = ui
                    .add_enabled(refused.is_none(), button)
                    .on_hover_text(tip)
                    .on_disabled_hover_text(refused.map_or(String::new(), |e| {
                        format!("{e}. Move the axes, or turn Per tile on or off.")
                    }));
                if response.clicked() {
                    chosen = Some(action);
                }
            }
            ui.separator();
            if ui
                .add_enabled(
                    grid.is_some() || s.per_tile,
                    egui::Button::new(Action::MirrorPerTile.label()).selected(s.per_tile),
                )
                .on_hover_text("Repeat the axes inside every tile, measured from each tile's corner.")
                .on_disabled_hover_text("Only tiled documents have tiles.")
                .clicked()
            {
                chosen = Some(Action::MirrorPerTile);
            }
            if ui
                .add(egui::Button::new(Action::MoveAxes.label()).selected(self.moving_axes))
                .on_hover_text("Drag on the canvas to move where the axes cross; they snap to pixel edges and middles.")
                .clicked()
            {
                chosen = Some(Action::MoveAxes);
            }
            if ui
                .button(Action::CentreAxes.label())
                .on_hover_text("Put the axes back in the middle.")
                .clicked()
            {
                chosen = Some(Action::CentreAxes);
            }
            if let Some(region) = s.region(w, h, grid) {
                let (x, y) = s.centre_in(region);
                ui.weak(format!("The axes cross at ({}, {}).", half(x), half(y)));
            }
        });
        let key = |a: Action| keymap::shortcut(a).map(|k| format!(" ({k})"));
        let keys: Vec<String> = AXES
            .iter()
            .filter_map(|&(a, _)| key(a).map(|k| format!("{}{k}", a.label())))
            .collect();
        let mut tip = String::from(
            "Symmetry: whatever is drawn is mirrored across the axes chosen here, in the same undo step.",
        );
        if !keys.is_empty() {
            tip.push_str(&format!("\n{}", keys.join(", ")));
        }
        response.response.on_hover_text(tip);
        if let Some(action) = chosen {
            self.symmetry_action(action);
        }
    }

    /// The axes as thin lines over the canvas (or over every tile).
    pub(super) fn paint_symmetry(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        view: Rect,
        scale: f32,
        ppp: f32,
    ) {
        let s = self.shown_symmetry();
        if !s.is_on() {
            return;
        }
        let [w, h] = self.size;
        let grid = self.info.tiles.grid;
        let Some((rw, rh)) = s.region(w, h, grid) else {
            return;
        };
        let size = vec2(rw as f32, rh as f32) * scale;
        let visible = canvas.intersect(view);
        let mut regions = Vec::new();
        if s.per_tile {
            if size.min_elem() < TILE_GUIDES_FROM {
                return;
            }
            let (columns, rows) = (w / rw, h / rh);
            for r in 0..rows {
                for c in 0..columns {
                    let rect = Rect::from_min_size(
                        canvas.min + vec2(c as f32 * size.x, r as f32 * size.y),
                        size,
                    );
                    if rect.intersects(visible) {
                        regions.push(rect);
                    }
                }
            }
        } else {
            regions.push(canvas);
        }
        let (cx, cy) = s.centre_in((rw, rh));
        let stroke = (1.0 / ppp, GUIDE);
        for r in regions {
            let c = r.min + vec2(cx as f32, cy as f32) * scale / 2.0;
            if s.left_right {
                painter.line_segment([pos2(c.x, r.min.y), pos2(c.x, r.max.y)], stroke);
            }
            if s.top_bottom {
                painter.line_segment([pos2(r.min.x, c.y), pos2(r.max.x, c.y)], stroke);
            }
            for (on, dy) in [(s.diagonal, 1.0), (s.antidiagonal, -1.0)] {
                if on && let Some(segment) = diagonal(r, c, dy) {
                    painter.line_segment(segment, stroke);
                }
            }
        }
    }

    /// Starts moving the axes with the mouse.
    pub(super) fn begin_axes_drag(&mut self, pos: Pos2) -> Option<Gesture> {
        self.axes_drag_to(pos);
        Some(Gesture::Axes)
    }

    /// The axes follow the pointer, snapped to pixel edges and middles.
    pub(super) fn axes_drag_to(&mut self, pos: Pos2) {
        let s = self.info.symmetry;
        let [w, h] = self.size;
        let Some((rw, rh)) = s.region(w, h, self.info.tiles.grid) else {
            return;
        };
        if !self.canvas_rect.is_positive() || w == 0 {
            return;
        }
        let scale = self.canvas_rect.width() / w as f32;
        let at = (pos - self.canvas_rect.min) / scale;
        // Measured from the corner of the tile under the pointer.
        let local = if s.per_tile {
            vec2(at.x.rem_euclid(rw as f32), at.y.rem_euclid(rh as f32))
        } else {
            at
        };
        let snap = |v: f32, most: u32| ((v * 2.0).round() as i32).clamp(0, most as i32 * 2);
        let (mut x, mut y) = (snap(local.x, rw), snap(local.y, rh));
        // Diagonals need both on edges or both through middles: move the
        // one nearer a half-step boundary.
        if (s.diagonal || s.antidiagonal) && (x - y) % 2 != 0 {
            let off_x = (local.x * 2.0 - x as f32).abs();
            let off_y = (local.y * 2.0 - y as f32).abs();
            if off_x > off_y {
                x += if local.x * 2.0 > x as f32 { 1 } else { -1 };
            } else {
                y += if local.y * 2.0 > y as f32 { 1 } else { -1 };
            }
            if x < 0 || x > rw as i32 * 2 {
                x -= 2 * (x - rw as i32).signum();
            }
            if y < 0 || y > rh as i32 * 2 {
                y -= 2 * (y - rh as i32).signum();
            }
        }
        self.axes_preview = Some((x, y));
    }

    /// Puts the axes where the drag left them, as a `set_symmetry` command.
    pub(super) fn finish_axes_drag(&mut self) {
        if let Some((x, y)) = self.axes_preview.take() {
            let _ = self.command(
                "set_symmetry",
                json!({ "x": x as f64 / 2.0, "y": y as f64 / 2.0 }),
            );
        }
    }
}

/// The part of the line through `c` going down `dy` per step right that
/// lies inside `r`.
fn diagonal(r: Rect, c: Pos2, dy: f32) -> Option<[Pos2; 2]> {
    // Points c + t (1, dy), for t where both coordinates are inside.
    let (ty0, ty1) = if dy > 0.0 {
        (r.min.y - c.y, r.max.y - c.y)
    } else {
        (c.y - r.max.y, c.y - r.min.y)
    };
    let from = (r.min.x - c.x).max(ty0);
    let to = (r.max.x - c.x).min(ty1);
    (from < to).then(|| [c + vec2(from, from * dy), c + vec2(to, to * dy)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagonals_stay_inside_their_region() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(8.0, 4.0));
        let [a, b] = diagonal(r, pos2(4.0, 2.0), 1.0).unwrap();
        assert_eq!((a, b), (pos2(2.0, 0.0), pos2(6.0, 4.0)));
        let [a, b] = diagonal(r, pos2(4.0, 2.0), -1.0).unwrap();
        assert_eq!((a, b), (pos2(2.0, 4.0), pos2(6.0, 0.0)));
    }
}
