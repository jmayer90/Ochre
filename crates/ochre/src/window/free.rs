//! Free transform in the window: Ctrl+T lifts the selected
//! pixels (or the layer) and puts a box with handles round them. Dragging
//! a handle scales (Shift keeps the proportions), dragging outside the box
//! turns (Shift turns in steps of 15°), dragging inside moves; the options
//! bar takes exact numbers. Enter applies, as one undo step; Esc puts
//! everything back. Each change runs the session's free transform from
//! the pixels as they were lifted, so nothing is lost on the way.

use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, vec2};
use ochre_core::FreeTransform;

use super::{App, Gesture};
use crate::keymap::{self, Action};
use crate::link::{self, Dirty};

/// Handles are this many points across, and caught this far away.
const HANDLE: f32 = 7.0;
const CATCH: f32 = 8.0;
/// Shift turns in steps of this many degrees.
const SNAP: f64 = 15.0;

/// The box being transformed: where the pixels were when lifted, and the
/// transform so far.
#[derive(Clone, Copy, Debug)]
pub(super) struct FreeView {
    /// x, y, width, height in canvas pixels.
    pub source: (f64, f64, f64, f64),
    pub t: FreeTransform,
}

impl FreeView {
    /// A point of the source box, by where it is along each side: -1 is
    /// the left (top), 0 the middle, 1 the right (bottom).
    fn source_point(&self, hx: i8, hy: i8) -> (f64, f64) {
        let (x, y, w, h) = self.source;
        (
            x + (hx as f64 + 1.0) / 2.0 * w,
            y + (hy as f64 + 1.0) / 2.0 * h,
        )
    }

    fn inside(&self, p: (f64, f64)) -> bool {
        let (x, y, w, h) = self.source;
        let (u, v) = self.t.unmap(p);
        u >= x && v >= y && u <= x + w && v <= y + h
    }
}

/// What a drag of the box does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FreeDrag {
    Move,
    /// A handle, by where it is along each side (see
    /// [`FreeView::source_point`]).
    Scale(i8, i8),
    Rotate,
}

/// The eight handles: corners first, so they win where they meet edges.
const HANDLES: [(i8, i8); 8] = [
    (-1, -1),
    (1, -1),
    (1, 1),
    (-1, 1),
    (0, -1),
    (1, 0),
    (0, 1),
    (-1, 0),
];

impl App {
    /// Ctrl+T: lifts the selected pixels (or the layer), unless some are
    /// floating already, and shows the box.
    pub(super) fn begin_free_transform(&mut self) {
        if self.free.is_some() {
            return;
        }
        if self.gesture.is_some() {
            return;
        }
        let floating = link::lock(&self.shared).session.floating().is_some();
        if !floating && self.lift().is_none() {
            return;
        }
        let bounds = link::lock(&self.shared).session.float_free_bounds();
        let Some(b) = bounds else {
            return;
        };
        let source = (b.x as f64, b.y as f64, b.width as f64, b.height as f64);
        let middle = (source.0 + source.2 / 2.0, source.1 + source.3 / 2.0);
        let view = FreeView {
            source,
            t: FreeTransform::identity(middle),
        };
        self.free = Some(view);
        self.apply_free(view.t, true);
        let keys = |a: Action| keymap::shortcut(a).unwrap_or_default();
        self.tell((
            format!(
                "Free transform: drag a handle to scale (Shift keeps the shape), outside to turn (Shift: 15° steps), inside to move. {} applies, {} puts it back",
                keys(Action::PutDown),
                keys(Action::Cancel)
            ),
            true,
        ));
    }

    /// Shows the floating pixels transformed by `t`.
    pub(super) fn apply_free(&mut self, t: FreeTransform, force: bool) {
        let Some(view) = &mut self.free else {
            return;
        };
        if view.t == t && !force {
            return;
        }
        view.t = t;
        let mut state = link::lock(&self.shared);
        let changed = state.session.float_free_transform(&t);
        state.dirty.add(Dirty::regions(changed));
        state.revision += 1;
    }

    /// A canvas point, in pixels with fractions, from a screen point.
    fn canvas_point(&self, pos: Pos2) -> (f64, f64) {
        let scale = self.canvas_rect.width() / self.size[0].max(1) as f32;
        let d = (pos - self.canvas_rect.min) / scale;
        (d.x as f64, d.y as f64)
    }

    fn screen_point(&self, p: (f64, f64)) -> Pos2 {
        let scale = self.canvas_rect.width() / self.size[0].max(1) as f32;
        self.canvas_rect.min + vec2(p.0 as f32, p.1 as f32) * scale
    }

    /// What a press at `pos` would drag.
    fn free_target(&self, pos: Pos2) -> Option<FreeDrag> {
        let view = self.free?;
        for (hx, hy) in HANDLES {
            let at = self.screen_point(view.t.map(view.source_point(hx, hy)));
            if at.distance(pos) <= CATCH {
                return Some(FreeDrag::Scale(hx, hy));
            }
        }
        Some(if view.inside(self.canvas_point(pos)) {
            FreeDrag::Move
        } else {
            FreeDrag::Rotate
        })
    }

    /// A press on the canvas while the box shows.
    pub(super) fn free_press(&mut self, pos: Pos2) -> Option<Gesture> {
        let drag = self.free_target(pos)?;
        let start = self.free?.t;
        Some(Gesture::Free {
            drag,
            from: self.canvas_point(pos),
            start,
        })
    }

    /// The box dragged to screen point `pos`.
    pub(super) fn free_drag(
        &mut self,
        drag: FreeDrag,
        from: (f64, f64),
        start: FreeTransform,
        pos: Pos2,
    ) {
        let Some(view) = self.free else {
            return;
        };
        let p = self.canvas_point(pos);
        let shift = self.modifiers.shift;
        let rotate = |v: (f64, f64), degrees: f64| {
            let (sin, cos) = degrees.to_radians().sin_cos();
            (cos * v.0 - sin * v.1, sin * v.0 + cos * v.1)
        };
        let t = match drag {
            FreeDrag::Move => FreeTransform {
                shift: (
                    start.shift.0 + (p.0 - from.0).round(),
                    start.shift.1 + (p.1 - from.1).round(),
                ),
                ..start
            },
            FreeDrag::Rotate => {
                // Turn about the box's middle, which stays where it is.
                let middle = view.source_point(0, 0);
                let c = start.map(middle);
                let a0 = (from.1 - c.1).atan2(from.0 - c.0).to_degrees();
                let a1 = (p.1 - c.1).atan2(p.0 - c.0).to_degrees();
                let mut angle = start.angle + a1 - a0;
                if shift {
                    angle = (angle / SNAP).round() * SNAP;
                }
                angle = angle.rem_euclid(360.0);
                if angle > 180.0 {
                    angle -= 360.0;
                }
                FreeTransform {
                    angle,
                    pivot: middle,
                    shift: (c.0 - middle.0, c.1 - middle.1),
                    ..start
                }
            }
            FreeDrag::Scale(hx, hy) => {
                // The opposite handle stays where it is.
                let anchor = view.source_point(-hx, -hy);
                let a = start.map(anchor);
                let handle = view.source_point(hx, hy);
                let reach = (handle.0 - anchor.0, handle.1 - anchor.1);
                let d = rotate((p.0 - a.0, p.1 - a.1), -start.angle);
                let least = 1.0 / view.source.2.max(view.source.3);
                let keep = |s: f64| {
                    if s.abs() < least {
                        least.copysign(if s == 0.0 { 1.0 } else { s })
                    } else {
                        s
                    }
                };
                let (mut sx, mut sy) = (start.scale_x, start.scale_y);
                if shift {
                    // Both sides by the same factor: how far along the
                    // handle's own direction the pointer is.
                    let now = (reach.0 * sx, reach.1 * sy);
                    let k = (d.0 * now.0 + d.1 * now.1) / (now.0 * now.0 + now.1 * now.1);
                    sx = keep(sx * k);
                    sy = keep(sy * k);
                } else {
                    if hx != 0 {
                        sx = keep(d.0 / reach.0);
                    }
                    if hy != 0 {
                        sy = keep(d.1 / reach.1);
                    }
                }
                FreeTransform {
                    scale_x: sx,
                    scale_y: sy,
                    pivot: anchor,
                    shift: (a.0 - anchor.0, a.1 - anchor.1),
                    ..start
                }
            }
        };
        self.apply_free(t, false);
    }

    /// The box, its handles, and the pointer's shape over them.
    pub(super) fn paint_free(&self, painter: &egui::Painter, hover: Option<Pos2>, ppp: f32) {
        let Some(view) = self.free else {
            return;
        };
        let corners: Vec<Pos2> = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
            .iter()
            .map(|&(hx, hy)| self.screen_point(view.t.map(view.source_point(hx, hy))))
            .collect();
        let dark = Stroke::new(3.0 / ppp, Color32::from_black_alpha(150));
        let light = Stroke::new(1.0 / ppp, Color32::WHITE);
        for stroke in [dark, light] {
            painter.add(egui::Shape::closed_line(corners.clone(), stroke));
        }
        for (hx, hy) in HANDLES {
            let at = self.screen_point(view.t.map(view.source_point(hx, hy)));
            let r = Rect::from_center_size(at, vec2(HANDLE, HANDLE));
            painter.rect_filled(r.expand(1.0), 1, Color32::from_black_alpha(170));
            painter.rect_filled(r, 1, Color32::WHITE);
        }
        let middle = self.screen_point(view.t.map(view.source_point(0, 0)));
        painter.circle_stroke(middle, 3.0, light);
        if let Some(pos) = hover
            && self.gesture.is_none()
        {
            let icon = match self.free_target(pos) {
                Some(FreeDrag::Move) => CursorIcon::Move,
                Some(FreeDrag::Rotate) => CursorIcon::Alias,
                Some(FreeDrag::Scale(hx, hy)) => {
                    // The handle's direction on screen, turned with the box.
                    let a = (hy as f64).atan2(hx as f64).to_degrees() + view.t.angle;
                    let a = a.rem_euclid(180.0);
                    if !(22.5..157.5).contains(&a) {
                        CursorIcon::ResizeHorizontal
                    } else if a < 67.5 {
                        CursorIcon::ResizeNwSe
                    } else if a < 112.5 {
                        CursorIcon::ResizeVertical
                    } else {
                        CursorIcon::ResizeNeSw
                    }
                }
                None => CursorIcon::Default,
            };
            painter.ctx().set_cursor_icon(icon);
        }
    }

    /// Exact numbers for the box, and Apply and Cancel, in the options bar.
    pub(super) fn free_options(&mut self, ui: &mut egui::Ui) {
        let Some(view) = self.free else {
            return;
        };
        let mut t = view.t;
        ui.label("Free transform");
        let mut w = t.scale_x * 100.0;
        let mut h = t.scale_y * 100.0;
        let mut angle = t.angle;
        let named = |name: &'static str| {
            move || egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name)
        };
        ui.add(
            egui::DragValue::new(&mut w)
                .range(-6400.0..=6400.0)
                .speed(1.0)
                .suffix("%")
                .max_decimals(1),
        )
        .on_hover_text("Width, as a share of the width lifted; negative mirrors")
        .widget_info(named("Transform width"));
        ui.label("×");
        ui.add(
            egui::DragValue::new(&mut h)
                .range(-6400.0..=6400.0)
                .speed(1.0)
                .suffix("%")
                .max_decimals(1),
        )
        .on_hover_text("Height, as a share of the height lifted; negative flips")
        .widget_info(named("Transform height"));
        ui.add(
            egui::DragValue::new(&mut angle)
                .range(-360.0..=360.0)
                .speed(0.5)
                .suffix("°")
                .max_decimals(1),
        )
        .on_hover_text("Turn, in degrees clockwise")
        .widget_info(named("Transform angle"));
        // Typed numbers scale and turn about the box's middle, which
        // stays where it is.
        let least = 1.0 / view.source.2.max(view.source.3);
        let fix = |s: f64| {
            if s.abs() < least {
                least.copysign(s + 1e-12)
            } else {
                s
            }
        };
        if (w / 100.0, h / 100.0, angle) != (t.scale_x, t.scale_y, t.angle) {
            let middle = view.source_point(0, 0);
            let c = t.map(middle);
            t = FreeTransform {
                scale_x: fix(w / 100.0),
                scale_y: fix(h / 100.0),
                angle,
                pivot: middle,
                shift: (c.0 - middle.0, c.1 - middle.1),
            };
            self.apply_free(t, false);
        }
        if ui
            .button("Apply")
            .on_hover_text(format!(
                "Put the pixels down as they are now ({})",
                keymap::shortcut(Action::PutDown).unwrap_or_default()
            ))
            .clicked()
        {
            self.end_live();
        }
        if ui
            .button("Cancel")
            .on_hover_text(format!(
                "Put everything back as it was ({})",
                keymap::shortcut(Action::Cancel).unwrap_or_default()
            ))
            .clicked()
        {
            self.cancel_live();
        }
    }

    /// Flip and turn keys while the box shows change the box.
    pub(super) fn free_key(&mut self, action: Action) -> bool {
        let Some(view) = self.free else {
            return false;
        };
        let mut t = view.t;
        match action {
            Action::FlipHorizontal => t.scale_x = -t.scale_x,
            Action::FlipVertical => t.scale_y = -t.scale_y,
            Action::Rotate => t.angle = (t.angle + 90.0).rem_euclid(360.0),
            _ => return false,
        }
        // About the box's middle, which stays put.
        let middle = view.source_point(0, 0);
        let c = view.t.map(middle);
        t.pivot = middle;
        t.shift = (c.0 - middle.0, c.1 - middle.1);
        self.apply_free(t, false);
        true
    }

    /// Ends the box once nothing floats (applied, cancelled, or put down
    /// by an agent's command).
    pub(super) fn settle_free(&mut self) {
        if self.free.is_some() && self.info.floating.is_none() {
            self.free = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_knows_inside_from_outside() {
        let mut view = FreeView {
            source: (2.0, 2.0, 4.0, 2.0),
            t: FreeTransform::identity((4.0, 3.0)),
        };
        assert!(view.inside((3.0, 3.0)));
        assert!(!view.inside((3.0, 5.0)));
        view.t.angle = 90.0;
        // Turned about its middle, it is 2 wide and 4 tall.
        assert!(view.inside((4.0, 4.5)));
        assert!(!view.inside((5.5, 3.0)));
        assert_eq!(view.source_point(1, 1), (6.0, 4.0));
        assert_eq!(view.source_point(0, -1), (4.0, 2.0));
    }
}
