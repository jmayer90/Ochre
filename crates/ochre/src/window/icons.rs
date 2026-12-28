//! Ochre's own icons, drawn as lines and shapes so they stay crisp at any
//! display scale, and the small icon buttons built on them.
//!
//! Every icon is designed on a 16 by 16 grid; [`paint`] fits the grid to a
//! rectangle. They are our own drawings (AGENTS.md: no other editor's icons
//! are copied).

use std::f32::consts::PI;

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, vec2};

use crate::tools::Tool;

/// Every icon Ochre draws. A few are not used yet.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Pen,
    Eraser,
    Line,
    Rect,
    Ellipse,
    Fill,
    Picker,
    Select,
    Wand,
    Move,
    Stamp,
    Offset,
    Terrain,
    Add,
    Delete,
    Duplicate,
    MergeDown,
    Up,
    Down,
    Play,
    Pause,
    StepBack,
    StepForward,
    Restart,
    ZoomIn,
    ZoomOut,
    Fit,
    Edit,
    Ramp,
    Gradient,
    Onion,
    Clear,
    Close,
    Film,
    CopyFrame,
    PasteFrame,
    Collapse,
    Expand,
    /// A slot of the canvas's grid going into the tileset.
    AddSlot,
    Group,
}

/// A drawing tool's icon.
pub fn tool_icon(tool: Tool) -> Icon {
    match tool {
        Tool::Pen => Icon::Pen,
        Tool::Eraser => Icon::Eraser,
        Tool::Line => Icon::Line,
        Tool::Rectangle => Icon::Rect,
        Tool::Ellipse => Icon::Ellipse,
        Tool::Fill => Icon::Fill,
        Tool::Picker => Icon::Picker,
        Tool::Select => Icon::Select,
        Tool::Wand => Icon::Wand,
        Tool::Move => Icon::Move,
        Tool::Stamp => Icon::Stamp,
        Tool::TileOffset => Icon::Offset,
        Tool::Terrain => Icon::Terrain,
    }
}

/// Draws `icon` in `rect` with lines of `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let side = rect.width().min(rect.height());
    let unit = side / 16.0;
    let origin = rect.center() - vec2(8.0, 8.0) * unit;
    let p = |x: f32, y: f32| origin + vec2(x, y) * unit;
    let stroke = Stroke::new((1.4 * unit).max(1.0), color);
    let thin = Stroke::new((1.0 * unit).max(1.0), color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([p(a.0, a.1), p(b.0, b.1)], stroke);
    };
    let poly = |points: &[(f32, f32)], closed: bool| {
        let pts: Vec<Pos2> = points.iter().map(|&(x, y)| p(x, y)).collect();
        if closed {
            painter.add(Shape::closed_line(pts, stroke));
        } else {
            painter.add(Shape::line(pts, stroke));
        }
    };
    let filled = |points: &[(f32, f32)]| {
        let pts: Vec<Pos2> = points.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
    };
    let arrow_head = |tip: (f32, f32), dir: (f32, f32), size: f32| {
        let (dx, dy) = dir;
        let len = (dx * dx + dy * dy).sqrt();
        let (ux, uy) = (dx / len, dy / len);
        let back = (tip.0 - ux * size, tip.1 - uy * size);
        let side = (-uy * size * 0.7, ux * size * 0.7);
        filled(&[
            tip,
            (back.0 + side.0, back.1 + side.1),
            (back.0 - side.0, back.1 - side.1),
        ]);
    };
    let arc = |c: (f32, f32), r: f32, from: f32, to: f32| -> Vec<Pos2> {
        let steps = 20;
        (0..=steps)
            .map(|i| {
                let a = from + (to - from) * i as f32 / steps as f32;
                p(c.0 + r * a.cos(), c.1 + r * a.sin())
            })
            .collect()
    };
    match icon {
        Icon::Pen => {
            poly(
                &[
                    (2.5, 13.5),
                    (3.5, 10.0),
                    (11.0, 2.5),
                    (13.5, 5.0),
                    (6.0, 12.5),
                ],
                true,
            );
            line((9.5, 4.0), (12.0, 6.5));
            filled(&[(2.5, 13.5), (3.2, 11.2), (4.8, 12.8)]);
        }
        Icon::Eraser => {
            poly(&[(2.5, 9.5), (8.5, 3.5), (13.5, 8.5), (7.5, 14.5)], true);
            filled(&[(2.5, 9.5), (5.5, 6.5), (10.5, 11.5), (7.5, 14.5)]);
            line((7.5, 14.5), (14.0, 14.5));
        }
        Icon::Line => {
            line((3.5, 12.5), (12.5, 3.5));
            painter.circle_filled(p(3.5, 12.5), 1.6 * unit, color);
            painter.circle_filled(p(12.5, 3.5), 1.6 * unit, color);
        }
        Icon::Rect => {
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 3.5), p(13.5, 12.5)),
                1.0 * unit,
                stroke,
                StrokeKind::Middle,
            );
        }
        Icon::Ellipse => {
            painter.add(Shape::ellipse_stroke(
                p(8.0, 8.0),
                vec2(5.8, 4.6) * unit,
                stroke,
            ));
        }
        Icon::Fill => {
            poly(&[(2.5, 7.5), (7.5, 2.5), (12.5, 7.5), (7.5, 12.5)], true);
            filled(&[(2.5, 7.5), (12.5, 7.5), (7.5, 12.5)]);
            painter.circle_filled(p(13.5, 12.0), 1.5 * unit, color);
            filled(&[(13.5, 9.0), (12.2, 11.5), (14.8, 11.5)]);
        }
        Icon::Picker => {
            painter.line_segment([p(3.0, 13.0), p(9.0, 7.0)], Stroke::new(1.6 * unit, color));
            painter.circle_filled(p(3.0, 13.0), 1.0 * unit, color);
            line((7.5, 5.5), (10.5, 8.5));
            painter.circle_filled(p(11.0, 5.0), 2.6 * unit, color);
        }
        Icon::Select => {
            let r = Rect::from_min_max(p(2.5, 3.5), p(13.5, 12.5));
            let corners = [
                r.left_top(),
                r.right_top(),
                r.right_bottom(),
                r.left_bottom(),
            ];
            let mut path: Vec<Pos2> = corners.to_vec();
            path.push(corners[0]);
            for s in Shape::dashed_line(&path, thin, 2.0 * unit, 1.5 * unit) {
                painter.add(s);
            }
        }
        Icon::Wand => {
            painter.line_segment([p(2.5, 13.5), p(9.5, 6.5)], Stroke::new(1.8 * unit, color));
            line((12.0, 1.5), (12.0, 6.5));
            line((9.5, 4.0), (14.5, 4.0));
            line((10.3, 2.3), (13.7, 5.7));
            line((13.7, 2.3), (10.3, 5.7));
        }
        Icon::Move => {
            line((8.0, 2.5), (8.0, 13.5));
            line((2.5, 8.0), (13.5, 8.0));
            arrow_head((8.0, 1.5), (0.0, -1.0), 2.6);
            arrow_head((8.0, 14.5), (0.0, 1.0), 2.6);
            arrow_head((1.5, 8.0), (-1.0, 0.0), 2.6);
            arrow_head((14.5, 8.0), (1.0, 0.0), 2.6);
        }
        Icon::Stamp => {
            painter.circle_stroke(p(8.0, 4.0), 2.2 * unit, stroke);
            line((8.0, 6.2), (8.0, 8.5));
            painter.rect_filled(
                Rect::from_min_max(p(3.0, 8.5), p(13.0, 11.5)),
                1.0 * unit,
                color,
            );
            line((3.0, 14.0), (13.0, 14.0));
        }
        Icon::Offset => {
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 2.5), p(13.5, 13.5)),
                0.0,
                thin,
                StrokeKind::Middle,
            );
            line((5.5, 8.0), (10.5, 8.0));
            arrow_head((12.0, 8.0), (1.0, 0.0), 2.4);
            line((8.0, 5.5), (8.0, 10.5));
            arrow_head((8.0, 12.0), (0.0, 1.0), 2.4);
        }
        Icon::Terrain => {
            filled(&[(1.5, 13.5), (6.0, 6.0), (10.5, 13.5)]);
            poly(&[(7.5, 13.5), (10.5, 8.5), (14.5, 13.5)], false);
            line((1.5, 13.5), (14.5, 13.5));
        }
        Icon::Add => {
            line((8.0, 3.0), (8.0, 13.0));
            line((3.0, 8.0), (13.0, 8.0));
        }
        Icon::Delete => {
            line((2.5, 4.5), (13.5, 4.5));
            poly(&[(6.0, 4.5), (6.0, 2.5), (10.0, 2.5), (10.0, 4.5)], false);
            poly(&[(4.0, 4.5), (5.0, 14.0), (11.0, 14.0), (12.0, 4.5)], false);
            line((7.0, 7.0), (7.0, 11.5));
            line((9.0, 7.0), (9.0, 11.5));
        }
        Icon::Duplicate => {
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 5.5), p(10.5, 13.5)),
                1.0 * unit,
                stroke,
                StrokeKind::Middle,
            );
            poly(
                &[
                    (5.5, 4.0),
                    (5.5, 2.5),
                    (13.5, 2.5),
                    (13.5, 10.5),
                    (12.0, 10.5),
                ],
                false,
            );
        }
        Icon::MergeDown => {
            line((8.0, 2.0), (8.0, 9.0));
            arrow_head((8.0, 11.0), (0.0, 1.0), 3.0);
            painter.line_segment(
                [p(2.5, 13.5), p(13.5, 13.5)],
                Stroke::new(1.8 * unit, color),
            );
        }
        Icon::Up => {
            line((8.0, 13.5), (8.0, 5.0));
            arrow_head((8.0, 2.5), (0.0, -1.0), 3.5);
        }
        Icon::Down => {
            line((8.0, 2.5), (8.0, 11.0));
            arrow_head((8.0, 13.5), (0.0, 1.0), 3.5);
        }
        Icon::Play => filled(&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]),
        Icon::Pause => {
            painter.rect_filled(Rect::from_min_max(p(4.0, 3.0), p(7.0, 13.0)), 0.5, color);
            painter.rect_filled(Rect::from_min_max(p(9.0, 3.0), p(12.0, 13.0)), 0.5, color);
        }
        Icon::StepBack => {
            painter.rect_filled(Rect::from_min_max(p(3.0, 3.0), p(5.0, 13.0)), 0.5, color);
            filled(&[(13.0, 3.0), (13.0, 13.0), (5.5, 8.0)]);
        }
        Icon::StepForward => {
            painter.rect_filled(Rect::from_min_max(p(11.0, 3.0), p(13.0, 13.0)), 0.5, color);
            filled(&[(3.0, 3.0), (3.0, 13.0), (10.5, 8.0)]);
        }
        Icon::Restart => {
            painter.add(Shape::line(
                arc((8.0, 8.5), 5.0, -PI * 0.35, PI * 1.4),
                stroke,
            ));
            let a = -PI * 0.35;
            arrow_head(
                (8.0 + 5.0 * a.cos() + 0.5, 8.5 + 5.0 * a.sin() - 0.8),
                (1.0, 0.6),
                3.0,
            );
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            painter.circle_stroke(p(6.5, 6.5), 4.5 * unit, stroke);
            painter.line_segment(
                [p(10.0, 10.0), p(14.0, 14.0)],
                Stroke::new(2.0 * unit, color),
            );
            line((4.5, 6.5), (8.5, 6.5));
            if icon == Icon::ZoomIn {
                line((6.5, 4.5), (6.5, 8.5));
            }
        }
        Icon::Fit => {
            for (corner, dx, dy) in [
                ((2.5, 2.5), 1.0, 1.0),
                ((13.5, 2.5), -1.0, 1.0),
                ((13.5, 13.5), -1.0, -1.0),
                ((2.5, 13.5), 1.0, -1.0),
            ] {
                poly(
                    &[
                        (corner.0 + 4.0 * dx, corner.1),
                        corner,
                        (corner.0, corner.1 + 4.0 * dy),
                    ],
                    false,
                );
            }
        }
        Icon::Edit => {
            line((2.5, 13.5), (13.5, 13.5));
            poly(
                &[
                    (4.0, 12.0),
                    (4.0, 9.5),
                    (11.0, 2.5),
                    (13.5, 5.0),
                    (6.5, 12.0),
                ],
                true,
            );
        }
        Icon::Ramp => {
            for i in 0..4 {
                let x = 2.0 + i as f32 * 3.2;
                let alpha = 70 + i * 60;
                painter.rect_filled(
                    Rect::from_min_max(p(x, 4.0), p(x + 2.8, 12.0)),
                    0.0,
                    color.gamma_multiply(alpha as f32 / 255.0),
                );
            }
        }
        Icon::Gradient => {
            // Two swatches with fading steps between: colours made from
            // one to the other.
            painter.rect_filled(Rect::from_min_max(p(1.5, 4.0), p(4.5, 12.0)), 0.0, color);
            for i in 0..3 {
                let x = 5.6 + i as f32 * 1.9;
                painter.rect_filled(
                    Rect::from_min_max(p(x, 5.5), p(x + 1.3, 10.5)),
                    0.0,
                    color.gamma_multiply(0.8 - i as f32 * 0.22),
                );
            }
            painter.rect_stroke(
                Rect::from_min_max(p(11.5, 4.0), p(14.5, 12.0)),
                0.0,
                thin,
                StrokeKind::Middle,
            );
        }
        Icon::CopyFrame => {
            // Two frames, one over the other.
            painter.rect_stroke(
                Rect::from_min_max(p(2.0, 2.0), p(10.0, 10.0)),
                1.0,
                thin,
                StrokeKind::Middle,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(6.0, 6.0), p(14.0, 14.0)),
                1.0,
                stroke,
                StrokeKind::Middle,
            );
        }
        Icon::PasteFrame => {
            // A frame with an arrow coming down into it.
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 7.0), p(13.5, 14.0)),
                1.0,
                stroke,
                StrokeKind::Middle,
            );
            line((8.0, 1.5), (8.0, 10.0));
            line((5.5, 7.5), (8.0, 10.0));
            line((10.5, 7.5), (8.0, 10.0));
        }
        Icon::Close => {
            line((4.5, 4.5), (11.5, 11.5));
            line((11.5, 4.5), (4.5, 11.5));
        }
        Icon::Onion => {
            painter.circle_stroke(p(6.0, 8.0), 4.2 * unit, thin);
            painter.circle_stroke(p(10.0, 8.0), 4.2 * unit, stroke);
        }
        Icon::Clear => {
            painter.rect_stroke(
                Rect::from_min_max(p(2.5, 2.5), p(13.5, 13.5)),
                0.0,
                thin,
                StrokeKind::Middle,
            );
            line((5.0, 5.0), (11.0, 11.0));
            line((11.0, 5.0), (5.0, 11.0));
        }
        Icon::Film => {
            painter.rect_stroke(
                Rect::from_min_max(p(1.5, 3.5), p(14.5, 12.5)),
                1.0 * unit,
                stroke,
                StrokeKind::Middle,
            );
            line((6.0, 3.5), (6.0, 12.5));
            line((10.0, 3.5), (10.0, 12.5));
        }
        Icon::Collapse => poly(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)], false),
        Icon::Expand => poly(&[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)], false),
        Icon::Group => {
            // A folder with a plus: a new group.
            poly(
                &[(1.5, 4.0), (6.0, 4.0), (7.5, 5.5), (12.5, 5.5), (12.5, 8.0)],
                false,
            );
            poly(&[(1.5, 4.0), (1.5, 13.0), (9.0, 13.0)], false);
            line((12.5, 9.5), (12.5, 15.0));
            line((9.75, 12.25), (15.25, 12.25));
        }
        Icon::AddSlot => {
            painter.rect_stroke(
                Rect::from_min_max(p(1.5, 1.5), p(10.5, 10.5)),
                0.0,
                thin,
                StrokeKind::Middle,
            );
            painter.line_segment([p(6.0, 1.5), p(6.0, 10.5)], thin);
            painter.line_segment([p(1.5, 6.0), p(10.5, 6.0)], thin);
            line((12.0, 9.0), (12.0, 15.0));
            line((9.0, 12.0), (15.0, 12.0));
        }
    }
}

/// An icon button: `name` is what it is called (its accessible name, so
/// tests and screen readers find it), `tip` what its tooltip says.
pub fn button(
    ui: &mut egui::Ui,
    icon: Icon,
    name: &str,
    tip: &str,
    enabled: bool,
    selected: bool,
) -> egui::Response {
    sized_button(ui, icon, name, tip, enabled, selected, 24.0)
}

/// [`button`] at a chosen size, in points.
pub fn sized_button(
    ui: &mut egui::Ui,
    icon: Icon,
    name: &str,
    tip: &str,
    enabled: bool,
    selected: bool,
    size: f32,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), sense);
    let visuals = ui.visuals();
    let (fill, color) = if selected {
        (visuals.selection.bg_fill, visuals.selection.stroke.color)
    } else if !enabled {
        (Color32::TRANSPARENT, visuals.weak_text_color())
    } else if response.is_pointer_button_down_on() {
        (
            visuals.widgets.active.weak_bg_fill,
            visuals.widgets.active.fg_stroke.color,
        )
    } else if response.hovered() {
        (
            visuals.widgets.hovered.weak_bg_fill,
            visuals.widgets.hovered.fg_stroke.color,
        )
    } else {
        (
            Color32::TRANSPARENT,
            visuals.widgets.inactive.fg_stroke.color,
        )
    };
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, 4.0, fill);
        }
        paint(painter, rect.shrink(size * 0.18), icon, color);
    }
    let name = name.to_owned();
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::Button, enabled, &name);
        if selected {
            info.selected = Some(true);
        }
        info
    });
    if tip.is_empty() {
        response
    } else {
        response.on_hover_text(tip)
    }
}
