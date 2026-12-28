//! Selecting, moving and the clipboard in the window: the Select, Magic
//! wand and Move tools, the selection's marching ants, and the actions on
//! selected pixels. Whatever changes the document runs a registry command,
//! or the session's floating pixels while they are dragged.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage, Mesh, Modifiers, PointerButton, Pos2, Rect, pos2};
use ochre_core::session::FloatSource;
use ochre_core::shapes::Point;
use ochre_core::{Bounds, Clip, Image};
use serde_json::json;

use super::{App, Gesture};
use crate::keymap::Action;
use crate::link::{self, Dirty};
use crate::tools::Tool;

/// Marching ants: dashes this many physical pixels long, moving one
/// physical pixel each step.
const DASH: f32 = 4.0;
/// How often the ants move, in seconds.
pub(super) const ANTS_STEP: f64 = 0.12;

/// How a selection made now combines with the one there is: Shift adds,
/// Alt takes away.
pub(super) fn mode(mods: Modifiers, alt: bool) -> &'static str {
    if alt || mods.alt {
        "subtract"
    } else if mods.shift {
        "add"
    } else {
        "replace"
    }
}

/// The rectangle dragged from one pixel to another, both included.
pub(super) fn dragged(from: Point, to: Point) -> Bounds {
    let (x0, x1) = (from.0.min(to.0), from.0.max(to.0));
    let (y0, y1) = (from.1.min(to.1), from.1.max(to.1));
    Bounds {
        x: x0,
        y: y0,
        width: (x1 - x0 + 1) as u32,
        height: (y1 - y0 + 1) as u32,
    }
}

/// Whether two pictures show the same thing: every fully transparent
/// pixel is the same whatever its colour, and channels may be one or two
/// out (the clipboard may round half-transparent colours).
fn same_picture(a: &Image, b: &Image) -> bool {
    a.width == b.width
        && a.height == b.height
        && a.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.rgba.as_chunks::<4>().0)
            .all(|(p, q)| {
                (p[3] == 0 && q[3] == 0) || p.iter().zip(q).all(|(x, y)| x.abs_diff(*y) <= 2)
            })
}

/// A picture from the clipboard as RGBA bytes.
pub(super) fn from_color_image(image: &ColorImage) -> Image {
    Image {
        width: image.resolution()[0] as u32,
        height: image.resolution()[1] as u32,
        rgba: image
            .pixels()
            .iter()
            .flat_map(|c| c.to_srgba_unmultiplied())
            .collect(),
    }
}

/// How soon a second click counts as a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    /// A second click with the selection tool in the same tile soon after
    /// the first selects that tile's slot (Settings). Returns whether it did.
    pub(super) fn double_click_tile(&mut self, at: Point, mode: &'static str) -> bool {
        let now = Instant::now();
        let last = self.last_select_click.replace((at, now));
        let Some(grid) = self.info.tiles.grid else {
            return false;
        };
        let [w, h] = self.size;
        let (tw, th) = (grid.tile_width as i32, grid.tile_height as i32);
        let slot = |(x, y): Point| (x.div_euclid(tw), y.div_euclid(th));
        let inside = at.0 >= 0 && at.1 >= 0 && at.0 < w as i32 && at.1 < h as i32;
        let again =
            last.is_some_and(|(p, t)| slot(p) == slot(at) && now.duration_since(t) <= DOUBLE_CLICK);
        if !self.prefs.double_click_tile || !inside || !again {
            return false;
        }
        self.last_select_click = None;
        let (c, r) = slot(at);
        let _ = self.command(
            "select_rect",
            json!({ "x": c * tw, "y": r * th, "width": tw, "height": th, "mode": mode }),
        );
        true
    }

    /// Ends a Select drag: selects the rectangle, or nothing for a click.
    pub(super) fn finish_select(&mut self, from: Point, to: Point, mode: &'static str) {
        if from == to {
            if mode == "replace" && self.info.selected.is_some() {
                let _ = self.command("select_none", json!({}));
            }
            return;
        }
        let b = dragged(from, to);
        let _ = self.command(
            "select_rect",
            json!({ "x": b.x, "y": b.y, "width": b.width, "height": b.height, "mode": mode }),
        );
    }

    /// Selects the area of one colour under a click with the magic wand.
    pub(super) fn wand_at(&mut self, (x, y): Point, mode: &'static str) {
        let [w, h] = self.size;
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            if mode == "replace" && self.info.selected.is_some() {
                let _ = self.command("select_none", json!({}));
            }
            return;
        }
        let contiguous = self.settings.wand_contiguous;
        let _ = self.command(
            "select_color",
            json!({ "x": x, "y": y, "contiguous": contiguous, "mode": mode }),
        );
    }

    /// Starts lifting the selected pixels (or the layer) to drag them, or
    /// picks up the ones already floating.
    pub(super) fn begin_move(&mut self, at: Point, button: PointerButton) -> Option<Gesture> {
        let start = match self.floating_now() {
            Some(offset) => offset,
            None => {
                self.lift()?;
                (0, 0)
            }
        };
        Some(Gesture::Move {
            button,
            from: at,
            start,
        })
    }

    /// How far the floating pixels have moved, asking the session (an
    /// agent's command may have put them down meanwhile).
    fn floating_now(&self) -> Option<(i32, i32)> {
        link::lock(&self.shared).session.floating()
    }

    /// Lifts the selected pixels of the current layer, or the whole layer
    /// when nothing is selected. `None` if there was nothing to lift.
    pub(super) fn lift(&mut self) -> Option<()> {
        self.end_live();
        let mut failed = None;
        self.edit(|s| match s.float_begin(FloatSource::Lift) {
            Ok(changed) => Dirty::regions(changed),
            Err(e) => {
                failed = Some(e.to_string());
                Dirty::Nothing
            }
        });
        match failed {
            Some(e) => {
                self.tell((e, false));
                None
            }
            None => Some(()),
        }
    }

    /// Moves the floating pixels to `offset` from where they started.
    pub(super) fn float_to(&self, offset: (i32, i32)) {
        let mut state = link::lock(&self.shared);
        if state.session.floating().is_none_or(|now| now == offset) {
            return;
        }
        let changed = state.session.float_to(offset.0, offset.1);
        state.dirty.add(Dirty::regions(changed));
        state.revision += 1;
    }

    /// Nudges the selected pixels with the arrow keys, lifting them first.
    /// Without a selection only the Move tool moves the layer.
    fn nudge(&mut self, dx: i32, dy: i32) {
        if self.gesture.is_some() {
            return;
        }
        let start = match self.floating_now() {
            Some(offset) => offset,
            None if self.info.selected.is_some() || self.tool == Tool::Move => {
                if self.lift().is_none() {
                    return;
                }
                (0, 0)
            }
            None => return,
        };
        self.float_to((start.0 + dx, start.1 + dy));
    }

    /// Flips or turns the floating pixels where they are, or else the
    /// selected pixels (or the layer) as one undo step.
    fn transform(&mut self, change: fn(&mut Clip), command: &str, args: serde_json::Value) {
        if self.floating_now().is_some() {
            self.edit(|s| Dirty::regions(s.float_transform(change)));
        } else {
            let _ = self.command(command, args);
        }
    }

    /// Copies (or cuts) and puts what was taken on the system clipboard
    /// too, as a picture.
    fn copy(&mut self, command: &str, args: serde_json::Value, ctx: &egui::Context) {
        if self.command(command, args).is_err() {
            return;
        }
        let image = link::lock(&self.shared).session.clipboard_image();
        if let Some(image) = image {
            let size = [image.width as usize, image.height as usize];
            ctx.copy_image(ColorImage::from_rgba_unmultiplied(size, &image.rgba));
            self.copied = Some(image);
        }
    }

    /// Pastes what the system clipboard holds, which arrives next frame
    /// as an event ([`Self::paste`]); tests paste straight away.
    fn request_paste(&mut self, view: Option<(Rect, f32)>, ctx: &egui::Context) {
        if self.system_clipboard {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        } else {
            self.paste(view, None);
        }
    }

    /// Pastes as floating pixels and switches to the Move tool: `picture`
    /// if it came from another program, else what Ochre copied last. A
    /// picture from elsewhere is pasted at the top-left of the view, each
    /// colour turned into the nearest palette colour.
    pub(super) fn paste(&mut self, view: Option<(Rect, f32)>, picture: Option<Image>) {
        self.end_live();
        let mut note = String::new();
        let mut at = (None, None);
        if let Some(image) = picture
            && !self
                .copied
                .as_ref()
                .is_some_and(|c| same_picture(c, &image))
        {
            let mut missing = 0;
            self.edit(|s| {
                missing = s.set_clipboard_image(&image);
                Dirty::Nothing
            });
            note = match missing {
                0 => String::new(),
                1 => "; 1 colour became the nearest palette colour".into(),
                n => format!("; {n} colours became the nearest palette colours"),
            };
            if let Some((rect, ppp)) = view {
                let (x, y) = self.pixel_at(rect.min, rect.min, ppp);
                at = (Some(x.max(0)), Some(y.max(0)));
            }
            self.copied = Some(image);
        }
        let mut result = Ok(());
        self.edit(
            |s| match s.float_begin(FloatSource::Paste { x: at.0, y: at.1 }) {
                Ok(changed) => Dirty::regions(changed),
                Err(e) => {
                    result = Err(e.to_string());
                    Dirty::Nothing
                }
            },
        );
        let notice = match result {
            Ok(()) => {
                self.select(Tool::Move);
                (
                    format!(
                        "Pasted{note}. Drag or nudge it; Enter puts it down, Esc takes it away"
                    ),
                    true,
                )
            }
            Err(e) => (e, false),
        };
        self.tell(notice);
    }

    /// Runs a selection action; returns false for actions that are not.
    pub(super) fn selection_action(
        &mut self,
        action: Action,
        view: Option<(Rect, f32)>,
        ctx: &egui::Context,
    ) -> bool {
        match action {
            Action::Select => self.select(Tool::Select),
            Action::Wand => self.select(Tool::Wand),
            Action::Move => self.select(Tool::Move),
            // Enter puts down moved pixels; with nothing moved, it plays.
            Action::PutDown => {
                if self.info.floating.is_none() && self.animation().is_some() {
                    self.toggle_play();
                } else {
                    self.end_live();
                }
            }
            Action::NudgeLeft => self.nudge(-1, 0),
            Action::NudgeRight => self.nudge(1, 0),
            Action::NudgeUp => self.nudge(0, -1),
            Action::NudgeDown => self.nudge(0, 1),
            Action::NudgeLeftTen => self.nudge(-10, 0),
            Action::NudgeRightTen => self.nudge(10, 0),
            Action::NudgeUpTen => self.nudge(0, -10),
            Action::NudgeDownTen => self.nudge(0, 10),
            Action::SelectAll => {
                let _ = self.command("select_all", json!({}));
            }
            Action::SelectNone => {
                let _ = self.command("select_none", json!({}));
            }
            Action::InvertSelection => {
                let _ = self.command("invert_selection", json!({}));
            }
            Action::Cut => self.copy("cut", json!({}), ctx),
            Action::Copy => self.copy("copy", json!({}), ctx),
            Action::CopyMerged => self.copy("copy", json!({ "merged": true }), ctx),
            Action::Paste => self.request_paste(view, ctx),
            Action::Clear => {
                let _ = self.command("clear", json!({}));
            }
            Action::FlipHorizontal | Action::FlipVertical | Action::Rotate
                if self.free_key(action) => {}
            Action::FreeTransform => self.begin_free_transform(),
            Action::FlipHorizontal => self.transform(
                Clip::flip_horizontal,
                "flip",
                json!({ "direction": "horizontal" }),
            ),
            Action::FlipVertical => self.transform(
                Clip::flip_vertical,
                "flip",
                json!({ "direction": "vertical" }),
            ),
            Action::Rotate => self.transform(Clip::rotate_clockwise, "rotate", json!({})),
            Action::CropToSelection => {
                let _ = self.command("crop_to_selection", json!({}));
            }
            _ => return false,
        }
        true
    }

    /// What the status bar says about the selection, if anything.
    pub(super) fn selection_status(&self) -> Option<String> {
        if let Some(Gesture::Select { from, to, .. }) = self.gesture {
            let b = dragged(from, to);
            return Some(format!(
                "selecting {} × {} at {}, {}",
                b.width, b.height, b.x, b.y
            ));
        }
        if let Some((dx, dy)) = self.info.floating {
            return Some(format!("moved {dx}, {dy}: Enter puts down, Esc puts back"));
        }
        let (count, b) = self.info.selected?;
        let area = b.width as usize * b.height as usize;
        Some(if count == area {
            format!("selection {} × {} at {}, {}", b.width, b.height, b.x, b.y)
        } else {
            format!(
                "selection of {count} pixels within {} × {} at {}, {}",
                b.width, b.height, b.x, b.y
            )
        })
    }

    /// Draws the selection's outline, and the rectangle being dragged, as
    /// marching ants. `canvas` is the canvas on screen and `clip` the part
    /// of the screen to draw in. Returns whether anything was drawn.
    pub(super) fn paint_ants(
        &mut self,
        painter: &egui::Painter,
        canvas: Rect,
        clip: Rect,
        scale: f32,
        ppp: f32,
        time: f64,
    ) -> bool {
        let phase = if self.animate {
            (time / ANTS_STEP).floor() as f32
        } else {
            0.0
        };
        let mut ants = Ants::new(canvas.min, clip, scale, ppp, phase);
        match &self.selection {
            Some(mask) => {
                let fresh = matches!(&self.outline, Some((m, _)) if Arc::ptr_eq(m, mask));
                if !fresh {
                    self.outline = Some((mask.clone(), mask.outline()));
                }
                if let Some((_, runs)) = &self.outline {
                    for &(a, b) in runs {
                        ants.run(a, b);
                    }
                }
            }
            None => self.outline = None,
        }
        if let Some(Gesture::Select { from, to, .. }) = self.gesture {
            let b = dragged(from, to);
            let (x0, y0) = (b.x, b.y);
            let (x1, y1) = (b.x + b.width as i32, b.y + b.height as i32);
            ants.run((x0, y0), (x1, y0));
            ants.run((x0, y1), (x1, y1));
            ants.run((x0, y0), (x0, y1));
            ants.run((x1, y0), (x1, y1));
        }
        let drew = !ants.black.is_empty();
        painter.add(ants.black);
        painter.add(ants.white);
        drew
    }
}

/// Builds marching ants as two meshes of thin rectangles: black along
/// every run, white dashes over it.
struct Ants {
    origin: Pos2,
    clip: Rect,
    scale: f32,
    /// A line's thickness and a dash's length, in points.
    width: f32,
    dash: f32,
    /// How far the dashes have marched, in points.
    phase: f32,
    black: Mesh,
    white: Mesh,
}

impl Ants {
    fn new(origin: Pos2, clip: Rect, scale: f32, ppp: f32, steps: f32) -> Self {
        // One point thick, rounded to whole physical pixels.
        let width = ppp.round().max(1.0) / ppp;
        let dash = DASH * width;
        Self {
            origin,
            clip,
            scale,
            width,
            dash,
            phase: (steps * width).rem_euclid(2.0 * dash),
            black: Mesh::default(),
            white: Mesh::default(),
        }
    }

    /// One straight run of pixel edges, from corner `a` to corner `b`.
    fn run(&mut self, a: (i32, i32), b: (i32, i32)) {
        let at = |p: (i32, i32)| self.origin + egui::vec2(p.0 as f32, p.1 as f32) * self.scale;
        let (p, q) = (at(a), at(b));
        let w = self.width;
        let level = a.1 == b.1;
        let rect = if level {
            Rect::from_min_max(pos2(p.x.min(q.x), p.y), pos2(p.x.max(q.x) + w, p.y + w))
        } else {
            Rect::from_min_max(pos2(p.x, p.y.min(q.y)), pos2(p.x + w, p.y.max(q.y) + w))
        };
        let rect = rect.intersect(self.clip);
        if !rect.is_positive() {
            return;
        }
        self.black.add_colored_rect(rect, Color32::BLACK);
        // Dashes run diagonally across the canvas, so that neighbouring runs
        // line up, and march as the phase grows.
        let period = 2.0 * self.dash;
        let (from, to, across) = if level {
            (rect.min.x, rect.max.x, rect.min.y)
        } else {
            (rect.min.y, rect.max.y, rect.min.x)
        };
        let shift = across + self.phase;
        let mut start = from - (from + shift).rem_euclid(period);
        while start < to {
            let (s, e) = (start.max(from), (start + self.dash).min(to));
            if s < e {
                let dash = if level {
                    Rect::from_min_max(pos2(s, rect.min.y), pos2(e, rect.max.y))
                } else {
                    Rect::from_min_max(pos2(rect.min.x, s), pos2(rect.max.x, e))
                };
                self.white.add_colored_rect(dash, Color32::WHITE);
            }
            start += period;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drags_and_modes() {
        assert_eq!(
            dragged((5, 2), (1, 4)),
            Bounds {
                x: 1,
                y: 2,
                width: 5,
                height: 3
            }
        );
        assert_eq!(mode(Modifiers::SHIFT, false), "add");
        assert_eq!(mode(Modifiers::NONE, true), "subtract");
        assert_eq!(mode(Modifiers::ALT | Modifiers::SHIFT, false), "subtract");
        assert_eq!(mode(Modifiers::NONE, false), "replace");
    }

    #[test]
    fn transparent_pixels_compare_equal() {
        let a = Image {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 0, 9, 9, 9, 255],
        };
        let mut b = a.clone();
        b.rgba[0] = 200;
        assert!(same_picture(&a, &b));
        b.rgba[4] = 1;
        assert!(!same_picture(&a, &b));
    }

    #[test]
    fn ants_dash_a_run_and_skip_what_is_off_screen() {
        let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
        let mut ants = Ants::new(Pos2::ZERO, clip, 4.0, 1.0, 0.0);
        ants.run((0, 0), (4, 0));
        // 17 points long with the corner, dashes of 4 every 8: at 0, 8, 16.
        assert_eq!(ants.black.vertices.len(), 4);
        assert_eq!(ants.white.vertices.len(), 12);
        ants.run((40, 0), (40, 10));
        assert_eq!(ants.black.vertices.len(), 4, "off screen");
    }
}
