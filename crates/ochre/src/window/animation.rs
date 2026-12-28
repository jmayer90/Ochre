//! Animation in the window: the Animation panel (choose, add by
//! dragging across slots, rename, timing, direction and the frame tools),
//! the looping preview with play, pause, step and restart, onion skins,
//! frame edit, and the frames outlined on the canvas. Every change runs a
//! registry command (`add_animation`, `set_animation`, the frame commands),
//! so the window does nothing an agent cannot.

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, StrokeKind, Vec2, pos2, vec2};
use ochre_core::animation::{MAX_FRAME_MS, MAX_SPEED};
use ochre_core::shapes::Point;
use ochre_core::{Animation, Direction};
use serde_json::{Value, json};

use super::icons::{self, Icon};
use super::{App, FIT_MARGIN, Gesture, ZOOMS};
use crate::keymap::Action;
use crate::prefs::{MAX_ONION_FRAMES, MIN_ONION_OPACITY};

/// The chosen animation's frames on the canvas: orange.
const RUN_LINE: Color32 = Color32::from_rgb(0xe8, 0x9a, 0x3c);
/// Slots being dragged across for a new animation.
const RANGE_FILL: Color32 = Color32::from_rgba_unmultiplied_const(0xe8, 0x9a, 0x3c, 60);
/// Onion skins: the frames before tinted red, the frames after blue.
const ONION_PREVIOUS: Color32 = Color32::from_rgba_unmultiplied_const(255, 120, 120, 110);
const ONION_NEXT: Color32 = Color32::from_rgba_unmultiplied_const(120, 160, 255, 110);
/// Room kept right of the frame strip for the frame time, speed and
/// direction, in points.
const TIMING_WIDTH: f32 = 280.0;
/// A frame's cell in the strip is at least this wide, for its number and
/// time.
const MIN_CELL: f32 = 60.0;
/// The frame strip's thumbnails are at most this tall, in points.
const THUMB_HEIGHT: f32 = 64.0;
/// Frame numbers show once a slot is this many points across.
const NUMBERS_FROM: f32 = 20.0;

/// How the directions are named in the panel.
const DIRECTIONS: [(Direction, &str); 3] = [
    (Direction::Forward, "Forward"),
    (Direction::Reverse, "Reverse"),
    (Direction::PingPong, "Ping-pong"),
];

/// A frame's time being typed or dragged, and the frame it is for.
struct FrameTime {
    animation: String,
    frame: usize,
    ms: u32,
}

/// The window's own animation state.
#[derive(Default)]
pub(super) struct AnimView {
    /// The animation shown, by name; the first when it is gone.
    pub chosen: Option<String>,
    /// The frame being edited, counted from 0.
    pub frame: usize,
    pub playing: bool,
    /// While playing: where in the play order, and when (egui time) the
    /// next frame shows.
    step: usize,
    next_at: Option<f64>,
    /// Frame view: the canvas shows only the current frame (with its onion
    /// skins), plays there, and is drawn on there.
    pub frame_view: bool,
    /// Screen pixels per point when the canvas last drew, for moving the
    /// view between frames.
    pub ppp: f32,
    /// The canvas should move to the current frame next time it draws.
    pub refocus: bool,
    /// The next drag across slots on the canvas names a new animation.
    pub adding: bool,
    /// Text being typed in the panel, and numbers being dragged, until
    /// they are let go.
    rename: Option<String>,
    pending_time: Option<FrameTime>,
    pending_speed: Option<u32>,
    /// A frame being dragged along the strip, counted from 0.
    dragging: Option<usize>,
    /// A new animated sprite: frame view comes on once its animation shows.
    pub open_in_frame_view: bool,
    /// Onion skins drawn over the frame, made for what they were made from.
    pub(super) onion: Option<(OnionKey, Vec<Ghost>)>,
}

/// What over-the-frame onion skins were made from; a change remakes them.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct OnionKey {
    revision: u64,
    start: usize,
    len: usize,
    frame: usize,
    previous: bool,
    next: bool,
    frames: u32,
}

/// One onion skin over the frame: the pixels of a neighbouring frame that
/// differ from this one, tinted, and how strongly it shows (0 to 1).
pub(super) struct Ghost {
    texture: egui::TextureHandle,
    strength: f32,
}

/// The frames to ghost round `frame` of `len`, nearest first: (frame,
/// which side is "next", how far, 1 being next door). An animation loops,
/// so ghosts wrap round, but no frame shows twice or ghosts itself.
/// How strongly the `k`th ghost of `frames` shows: the nearest fully, the
/// farther ones fading.
fn fade(k: u32, frames: u32) -> f32 {
    (frames + 1 - k.min(frames)) as f32 / frames.max(1) as f32
}

pub(super) fn onion_frames(
    frame: usize,
    len: usize,
    previous: bool,
    next: bool,
    frames: u32,
) -> Vec<(usize, bool, u32)> {
    let mut out: Vec<(usize, bool, u32)> = Vec::new();
    for k in 1..=frames {
        let step = k as usize % len.max(1);
        for (on, after, other) in [
            (previous, false, (frame + len - step) % len.max(1)),
            (next, true, (frame + step) % len.max(1)),
        ] {
            if on && other != frame && !out.iter().any(|g| g.0 == other) {
                out.push((other, after, k));
            }
        }
    }
    out
}

/// A ghost's pixels: where `ghost` differs from `here` and is not its own
/// background (its commonest colour, such as a sky), its colour mixed
/// halfway to `tint`, fully opaque; elsewhere nothing. RGBA, unmultiplied.
/// So a ghost shows its moving shapes, never its sky over this frame's.
pub(super) fn ghost_pixels(ghost: &[u8], here: &[u8], tint: Color32) -> Vec<u8> {
    let mut counts: std::collections::HashMap<[u8; 4], usize> = std::collections::HashMap::new();
    for p in ghost.as_chunks::<4>().0 {
        *counts.entry(*p).or_default() += 1;
    }
    let background = counts.into_iter().max_by_key(|&(_, n)| n).map(|(c, _)| c);
    let mut out = vec![0; ghost.len()];
    for ((o, g), h) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(ghost.as_chunks::<4>().0)
        .zip(here.as_chunks::<4>().0)
    {
        if g == h || g[3] == 0 || Some(*g) == background {
            continue;
        }
        let mix = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
        o[0] = mix(g[0], tint.r());
        o[1] = mix(g[1], tint.g());
        o[2] = mix(g[2], tint.b());
        o[3] = 255;
    }
    out
}

/// What an animation export writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AnimExport {
    Sheet,
    Gif,
    Frames,
}

impl AnimExport {
    pub const ALL: [AnimExport; 3] = [AnimExport::Sheet, AnimExport::Gif, AnimExport::Frames];

    pub fn label(self) -> &'static str {
        match self {
            AnimExport::Sheet => "Sprite sheet (PNG and JSON)",
            AnimExport::Gif => "Animated GIF",
            AnimExport::Frames => "Each frame as a PNG",
        }
    }

    /// The registry command that writes it.
    pub fn command(self) -> &'static str {
        match self {
            AnimExport::Sheet => "export_sheet",
            AnimExport::Gif => "export_gif",
            AnimExport::Frames => "export_frames",
        }
    }

    /// The command's arguments for writing to `path`.
    /// The command's arguments; `columns` (0: none) wraps a sheet.
    pub fn args(self, path: &str, name: Option<&str>, scale: u32, columns: u32) -> Value {
        let mut args = match self {
            AnimExport::Frames => json!({ "folder": path, "scale": scale }),
            _ => json!({ "path": path, "scale": scale }),
        };
        if self == AnimExport::Sheet && columns > 0 {
            args["columns"] = json!(columns);
        }
        if let Some(n) = name {
            args["name"] = json!(n);
        }
        args
    }
}

/// A slot's place on screen, for a canvas at `canvas`, `scale` points per
/// pixel.
fn slot_screen(slot: usize, grid: ochre_core::Grid, width: u32, canvas: Rect, scale: f32) -> Rect {
    let (x, y) = grid.slot_origin(slot, width);
    let min = canvas.min + vec2(x as f32, y as f32) * scale;
    let size = vec2(grid.tile_width as f32, grid.tile_height as f32) * scale;
    Rect::from_min_size(min, size)
}

/// A slot's place in the canvas texture, in 0 to 1.
fn slot_uv(slot: usize, grid: ochre_core::Grid, [w, h]: [u32; 2]) -> Rect {
    let (x, y) = grid.slot_origin(slot, w);
    let (w, h) = (w as f32, h as f32);
    Rect::from_min_size(
        pos2(x as f32 / w, y as f32 / h),
        vec2(grid.tile_width as f32 / w, grid.tile_height as f32 / h),
    )
}

impl App {
    /// The animation shown: the chosen one, or else the first.
    pub(super) fn animation(&self) -> Option<&Animation> {
        let all = &self.info.animations;
        self.anim
            .chosen
            .as_ref()
            .and_then(|n| all.iter().find(|a| &a.name == n))
            .or(all.first())
    }

    /// Keeps the chosen animation and frame pointing at something that
    /// exists, after the document changed.
    pub(super) fn settle_animation(&mut self) {
        let Some((name, len)) = self.animation().map(|a| (a.name.clone(), a.len())) else {
            self.anim.chosen = None;
            self.anim.playing = false;
            self.anim.frame_view = false;
            return;
        };
        if self.anim.chosen.as_deref() != Some(&name) {
            self.anim.chosen = Some(name);
        }
        if self.anim.frame >= len {
            self.anim.frame = len - 1;
        }
        if std::mem::take(&mut self.anim.open_in_frame_view) {
            self.anim.frame = 0;
            self.anim.frame_view = false;
            self.set_frame_view(true);
        }
    }

    /// The slot of the frame being edited.
    pub(super) fn frame_slot(&self) -> Option<usize> {
        self.animation()
            .map(|a| a.start + self.anim.frame.min(a.len() - 1))
    }

    /// The frame the preview shows: the playing one, or the one edited.
    fn shown_frame(&self, a: &Animation) -> usize {
        if self.anim.playing {
            let order = a.order();
            order[self.anim.step % order.len()]
        } else {
            self.anim.frame.min(a.len() - 1)
        }
    }

    /// Whether drawing keeps to the current frame (frame edit is on).
    pub(super) fn keep_in_frame(&self) -> bool {
        self.anim.frame_view && self.frame_slot().is_some()
    }

    /// Whether `at` lies outside the frame being edited in frame edit.
    pub(super) fn outside_frame(&self, at: Point) -> bool {
        self.keep_in_frame() && self.slot_of(at) != self.frame_slot()
    }

    /// Drawing in a frame of the shown animation makes it the current one.
    pub(super) fn note_frame_at(&mut self, at: Point) {
        if let (Some(a), Some(slot)) = (self.animation(), self.slot_of(at))
            && a.slots().contains(&slot)
            && !self.anim.playing
        {
            self.anim.frame = slot - a.start;
        }
    }

    pub(super) fn go_to_frame(&mut self, frame: usize) {
        let from = self.frame_slot();
        self.anim.frame = frame;
        self.anim.playing = false;
        self.anim.next_at = None;
        // In frame view the new frame takes the old one's place on screen,
        // at the same zoom: the view moves by the distance between them.
        if self.anim.frame_view
            && let (Some(from), Some(to), Some(grid)) =
                (from, self.frame_slot(), self.info.tiles.grid)
            && from != to
        {
            let (fx, fy) = grid.slot_origin(from, self.size[0]);
            let (tx, ty) = grid.slot_origin(to, self.size[0]);
            let scale = self.zoom as f32 / self.anim.ppp.max(0.1);
            self.offset -= vec2(tx as f32 - fx as f32, ty as f32 - fy as f32) * scale;
        }
    }

    /// Pauses playing at the frame showing, as drawing on it does.
    pub(super) fn pause(&mut self) {
        if self.anim.playing
            && let Some(a) = self.animation()
        {
            let shown = self.shown_frame(a);
            self.go_to_frame(shown);
        }
    }

    /// In frame view, the current frame's place on screen for a canvas at
    /// `canvas`, `scale` points per pixel.
    pub(super) fn frame_rect(&self, canvas: Rect, scale: f32) -> Option<Rect> {
        let grid = self.info.tiles.grid?;
        let slot = self.frame_slot()?;
        self.anim
            .frame_view
            .then(|| slot_screen(slot, grid, self.size[0], canvas, scale))
    }

    /// While playing in frame view: the playing frame's place in the canvas
    /// texture, to be shown where the current frame is.
    pub(super) fn playing_uv(&self) -> Option<Rect> {
        let (a, grid) = (self.animation()?, self.info.tiles.grid?);
        (self.anim.frame_view && self.anim.playing)
            .then(|| slot_uv(a.start + self.shown_frame(a), grid, self.size))
    }

    /// Steps the edited frame by `by`, round from the end to the start.
    fn step_frame(&mut self, by: isize) {
        let Some(a) = self.animation() else { return };
        let len = a.len() as isize;
        let from = self.shown_frame(a) as isize;
        self.go_to_frame((from + by).rem_euclid(len) as usize);
    }

    pub(super) fn toggle_play(&mut self) {
        let Some(a) = self.animation() else { return };
        if self.anim.playing {
            self.pause();
        } else {
            let frame = self.anim.frame;
            let order = a.order();
            self.anim.step = order.iter().position(|&f| f == frame).unwrap_or(0);
            self.anim.playing = true;
            self.anim.next_at = None;
        }
    }

    /// Moves playing on to `now` (egui time, in seconds); returns how long
    /// until the next frame shows, while playing.
    pub(super) fn advance_playback(&mut self, now: f64) -> Option<f64> {
        if !self.anim.playing {
            return None;
        }
        let a = self.animation()?;
        let order = a.order();
        let times: Vec<f64> = order
            .iter()
            .map(|&f| a.duration(f) as f64 / 1000.0)
            .collect();
        let (step, next) = play_step(&times, self.anim.step, self.anim.next_at, now);
        self.anim.step = step;
        self.anim.next_at = Some(next);
        Some(next - now)
    }

    /// Runs an animation command; a failure shows in the status bar.
    fn animation_command(&mut self, name: &str, args: Value) -> bool {
        self.command(name, args).is_ok()
    }

    /// A frame command on the shown animation, keeping the edited frame on
    /// the frame it acted on.
    fn frame_command(&mut self, name: &str, mut args: Value, then: usize) {
        let Some(a) = self.animation() else { return };
        args["name"] = json!(a.name);
        if self.animation_command(name, args) {
            self.go_to_frame(then);
        }
    }

    pub(super) fn animation_action(&mut self, action: Action) -> bool {
        let frame = self.anim.frame;
        match action {
            Action::AddAnimation => {
                if self.tiled() {
                    self.anim.adding = true;
                    self.tell((
                        "Drag across the slots that are the new animation's frames".into(),
                        true,
                    ));
                }
            }
            Action::PlayPause => self.toggle_play(),
            Action::PreviousFrame => self.step_frame(-1),
            Action::NextFrame => self.step_frame(1),
            Action::FirstFrame => self.go_to_frame(0),
            Action::InsertFrame => {
                self.frame_command("insert_frame", json!({ "frame": frame }), frame)
            }
            Action::DuplicateFrame => {
                self.frame_command("duplicate_frame", json!({ "frame": frame }), frame + 1)
            }
            Action::CopyFrame => {
                if let Some(a) = self.animation() {
                    let name = a.name.clone();
                    let _ = self
                        .animation_command("copy_frame", json!({ "name": name, "frame": frame }));
                }
            }
            Action::PasteFrame => {
                self.frame_command("paste_frame", json!({ "frame": frame }), frame)
            }
            Action::DeleteFrame => self.frame_command(
                "delete_frame",
                json!({ "frame": frame }),
                frame.saturating_sub(1),
            ),
            Action::FrameEdit => {
                let on = !self.anim.frame_view;
                self.set_frame_view(on);
            }
            Action::OnionPrevious => self.prefs.onion_previous = !self.prefs.onion_previous,
            Action::OnionNext => self.prefs.onion_next = !self.prefs.onion_next,
            Action::ExportAnimation => {
                if self.animation().is_some() {
                    self.form = Some(self.animation_export_form());
                } else {
                    self.tell(("Nothing to export: add an animation first".into(), false));
                }
            }
            _ => return false,
        }
        true
    }

    /// Frame view on (one frame, as large as fits) or off (the whole sheet,
    /// fitted).
    pub(super) fn set_frame_view(&mut self, on: bool) {
        if self.animation().is_none() || on == self.anim.frame_view {
            return;
        }
        self.anim.frame_view = on;
        self.anim.refocus = on;
        self.fit = !on;
    }

    /// Moves and zooms the canvas so the current frame fills the view.
    pub(super) fn focus_frame(&mut self, view: Rect, ppp: f32) {
        let (Some(slot), Some(grid)) = (self.frame_slot(), self.info.tiles.grid) else {
            return;
        };
        let (tw, th) = (grid.tile_width as f32, grid.tile_height as f32);
        let room = (view.size() * ppp - Vec2::splat(2.0 * FIT_MARGIN)).max(Vec2::splat(1.0));
        let best = (room.x / tw).min(room.y / th).floor().max(1.0) as u32;
        self.zoom = ZOOMS
            .iter()
            .rev()
            .copied()
            .find(|&z| z <= best)
            .unwrap_or(1);
        let (x, y) = grid.slot_origin(slot, self.size[0]);
        let centre = vec2(x as f32 + tw / 2.0, y as f32 + th / 2.0) * (self.zoom as f32 / ppp);
        self.offset = view.size() / 2.0 - centre;
    }

    /// Onion skins under the current frame's own pixels (`over` false):
    /// the frames before and after, tinted, showing where this frame is
    /// transparent. Over the frame (`over` true): the ghosts made by
    /// [`App::update_onion`], so they show on an opaque frame too.
    pub(super) fn paint_onion(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        scale: f32,
        over: bool,
    ) {
        if over != self.prefs.onion_over {
            return;
        }
        let (Some(a), Some(grid), Some(texture)) =
            (self.animation(), self.info.tiles.grid, &self.canvas)
        else {
            return;
        };
        if self.anim.playing || a.len() < 2 {
            return;
        }
        let frame = self.anim.frame.min(a.len() - 1);
        let here = slot_screen(a.start + frame, grid, self.size[0], canvas, scale);
        let opacity = self.prefs.onion_opacity as f32 / 100.0;
        if over {
            if let Some((_, ghosts)) = &self.anim.onion {
                let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                // The farthest first, so the nearest lie on top.
                for g in ghosts.iter().rev() {
                    let tint = Color32::from_white_alpha((255.0 * opacity * g.strength) as u8);
                    painter.image(g.texture.id(), here, uv, tint);
                }
            }
            return;
        }
        let ghosts = onion_frames(
            frame,
            a.len(),
            self.prefs.onion_previous,
            self.prefs.onion_next,
            self.prefs.onion_frames,
        );
        for &(other, after, k) in ghosts.iter().rev() {
            let base = if after { ONION_NEXT } else { ONION_PREVIOUS };
            let strength = fade(k, self.prefs.onion_frames);
            let alpha = (255.0 * opacity * strength).clamp(0.0, 255.0) as u8;
            let tint = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
            let uv = slot_uv(a.start + other, grid, self.size);
            painter.image(texture.id(), here, uv, tint);
        }
    }

    /// The onion skin options: over or under the frame, strength, frames.
    fn onion_menu(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.prefs;
        ui.radio_value(&mut p.onion_over, true, "Over the frame")
            .on_hover_text("Shows the other frames' pixels that differ from this one, even on an opaque background");
        ui.radio_value(&mut p.onion_over, false, "Under the frame")
            .on_hover_text("Shows the other frames only where this one is transparent");
        ui.horizontal(|ui| {
            let label = ui.label("Strength");
            ui.add(egui::Slider::new(&mut p.onion_opacity, MIN_ONION_OPACITY..=100).suffix("%"))
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label("Frames each way");
            ui.add(egui::DragValue::new(&mut p.onion_frames).range(1..=MAX_ONION_FRAMES))
                .labelled_by(label.id)
                .on_hover_text("Farther frames fade");
        });
    }

    /// Makes the over-the-frame onion skins again when the frame, the
    /// document or the onion settings changed since they were made.
    pub(super) fn update_onion(&mut self, ctx: &egui::Context) {
        let wanted = (|| {
            if !self.prefs.onion_over || self.anim.playing {
                return None;
            }
            let a = self.animation()?;
            if a.len() < 2 || !(self.prefs.onion_previous || self.prefs.onion_next) {
                return None;
            }
            Some(OnionKey {
                revision: self.shown,
                start: a.start,
                len: a.len(),
                frame: self.anim.frame.min(a.len() - 1),
                previous: self.prefs.onion_previous,
                next: self.prefs.onion_next,
                frames: self.prefs.onion_frames,
            })
        })();
        let Some(key) = wanted else {
            self.anim.onion = None;
            return;
        };
        if self.anim.onion.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let Some(grid) = self.info.tiles.grid else {
            self.anim.onion = None;
            return;
        };
        let width = self.size[0];
        let region = |slot: usize| {
            let (x, y) = grid.slot_origin(slot, width);
            ochre_core::Bounds {
                x: x as i32,
                y: y as i32,
                width: grid.tile_width,
                height: grid.tile_height,
            }
        };
        let swap = self.shown_swap.clone();
        let shared = self.shared.clone();
        let state = crate::link::lock(&shared);
        let doc = state.session.document();
        let render = |slot: usize| {
            ochre_core::render::render_with(
                doc,
                swap.as_deref(),
                &super::render_options(Some(region(slot))),
            )
            .ok()
        };
        let Some(here) = render(key.start + key.frame) else {
            return;
        };
        let mut ghosts = Vec::new();
        for (other, after, k) in
            onion_frames(key.frame, key.len, key.previous, key.next, key.frames)
        {
            let Some(image) = render(key.start + other) else {
                continue;
            };
            let tint = if after { ONION_NEXT } else { ONION_PREVIOUS };
            let rgba = ghost_pixels(&image.rgba, &here.rgba, tint);
            let size = [image.width as usize, image.height as usize];
            let picture = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            ghosts.push(Ghost {
                texture: ctx.load_texture(format!("onion-{other}"), picture, super::TEXTURE),
                strength: fade(k, key.frames),
            });
        }
        drop(state);
        self.anim.onion = Some((key, ghosts));
    }

    /// The shown animation's frames outlined and numbered, the current
    /// frame boldly; slots being dragged across for a new animation; and,
    /// in frame view, a thin line round the one frame shown.
    pub(super) fn paint_animation(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        view: Rect,
        scale: f32,
        ppp: f32,
    ) {
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        let width = self.size[0];
        let line = 1.0 / ppp;
        if let Some(Gesture::Frames { from, to }) = self.gesture {
            for slot in from.min(to)..=from.max(to) {
                let r = slot_screen(slot, grid, width, canvas, scale);
                painter.rect_filled(r, 0, RANGE_FILL);
                painter.rect_stroke(r, 0, (2.0 * line, RUN_LINE), StrokeKind::Inside);
            }
        }
        let Some(a) = self.animation() else { return };
        let current = a.start + self.shown_frame(a);
        if self.anim.frame_view {
            let frame = slot_screen(current, grid, width, canvas, scale);
            painter.rect_stroke(
                frame,
                0,
                (line, Color32::from_gray(20)),
                StrokeKind::Outside,
            );
            return;
        }
        if !self.prefs.dock.timeline {
            return;
        }
        for (i, slot) in a.slots().enumerate() {
            let r = slot_screen(slot, grid, width, canvas, scale);
            if !r.intersects(view) {
                continue;
            }
            let width = if slot == current { 3.0 } else { 1.0 } * line;
            painter.rect_stroke(r, 0, (width, RUN_LINE), StrokeKind::Inside);
            if r.width() >= NUMBERS_FROM {
                painter.text(
                    r.min + vec2(3.0, 2.0),
                    egui::Align2::LEFT_TOP,
                    (i + 1).to_string(),
                    FontId::proportional(10.0),
                    RUN_LINE,
                );
            }
        }
    }

    /// Starts dragging across slots for a new animation.
    pub(super) fn begin_frames_gesture(&mut self, at: Point) -> Option<Gesture> {
        self.anim.adding = false;
        let slot = self.slot_of(at)?;
        Some(Gesture::Frames {
            from: slot,
            to: slot,
        })
    }

    pub(super) fn frames_over(&mut self, at: Point) {
        let slot = self.slot_of(at);
        if let (Some(Gesture::Frames { to, .. }), Some(slot)) = (&mut self.gesture, slot) {
            *to = slot;
        }
    }

    /// Names the slots dragged across as a new animation, and shows it.
    pub(super) fn finish_frames(&mut self, from: usize, to: usize) {
        let Some(grid) = self.info.tiles.grid else {
            return;
        };
        let (first, last) = (from.min(to), from.max(to));
        let taken = |n: &str| self.info.animations.iter().any(|a| a.name == n);
        let name = (1..)
            .map(|i| format!("Animation {i}"))
            .find(|n| !taken(n))
            .expect("a free name");
        let (x, y) = grid.slot_origin(first, self.size[0]);
        let args = json!({ "name": name, "x": x, "y": y, "frames": last - first + 1 });
        if self.animation_command("add_animation", args) {
            self.anim.chosen = Some(name);
            self.go_to_frame(0);
        }
    }

    /// A number field that changes the document only once let go, so a
    /// drag is one undo step.
    fn number_field(
        ui: &mut egui::Ui,
        name: &str,
        value: u32,
        range: std::ops::RangeInclusive<u32>,
        suffix: &str,
        pending: &mut Option<u32>,
    ) -> Option<u32> {
        let mut shown = pending.unwrap_or(value);
        let response = ui
            .add(egui::DragValue::new(&mut shown).range(range).suffix(suffix))
            .on_hover_text("Drag or type; the change is made when you let go.");
        let name = name.to_owned();
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, &name));
        if shown != pending.unwrap_or(value) {
            *pending = Some(shown);
        }
        if pending.is_some() && !response.dragged() && !response.has_focus() {
            return pending.take().filter(|&v| v != value);
        }
        None
    }

    /// The timeline's contents: the animation's controls in a row, then its
    /// frames as a strip of thumbnails.
    pub(super) fn animation_panel(&mut self, ui: &mut egui::Ui) {
        if self.info.animations.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("No animations yet. Add one, then drag across the slots that are its frames, in reading order. File > New can also make an animated sprite.");
                if ui
                    .button("Add animation")
                    .on_hover_text("Then drag across slots on the canvas")
                    .clicked()
                {
                    self.animation_action(Action::AddAnimation);
                }
                if self.anim.adding {
                    ui.colored_label(RUN_LINE, "Drag across the slots on the canvas.");
                }
            });
            return;
        }
        let Some(a) = self.animation().cloned() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            self.view_switch(ui);
            ui.separator();
            self.animation_choice(ui, &a);
            ui.separator();
            self.play_buttons(ui);
            ui.separator();
            let (onion, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            icons::paint(
                ui.painter(),
                onion,
                Icon::Onion,
                ui.visuals().weak_text_color(),
            );
            for (name, on, tip) in [
                (
                    "Previous",
                    self.prefs.onion_previous,
                    "Onion skin: the frames before, ghosted in red",
                ),
                (
                    "Next",
                    self.prefs.onion_next,
                    "Onion skin: the frames after, ghosted in blue",
                ),
            ] {
                if ui
                    .add(egui::Button::selectable(on, name))
                    .on_hover_text(tip)
                    .clicked()
                {
                    if name == "Previous" {
                        self.prefs.onion_previous = !on;
                    } else {
                        self.prefs.onion_next = !on;
                    }
                }
            }
            ui.menu_button("Onion…", |ui| self.onion_menu(ui))
                .response
                .on_hover_text("Where onion skins show, how strongly, and how many frames");
            ui.separator();
            if ui
                .button("Export animation…")
                .on_hover_text("Export this animation as a GIF, a sprite sheet or frames")
                .clicked()
            {
                self.animation_action(Action::ExportAnimation);
            }
        });
        if self.anim.adding {
            ui.colored_label(RUN_LINE, "Drag across the slots on the canvas.");
        }
        ui.horizontal(|ui| {
            self.frame_buttons(ui, &a);
            ui.separator();
            let strip = vec2(
                (ui.available_width() - TIMING_WIDTH).max(80.0),
                ui.available_height(),
            );
            ui.allocate_ui(strip, |ui| self.frame_strip(ui, &a));
            ui.separator();
            ui.vertical(|ui| self.timing(ui, &a));
        });
    }

    /// Frames | Sheet: one frame on the canvas, or the whole canvas.
    fn view_switch(&mut self, ui: &mut egui::Ui) {
        let on = self.anim.frame_view;
        let frames = ui
            .add(egui::Button::selectable(on, "Frames"))
            .on_hover_text(hint_with(
                Action::FrameEdit,
                "Frame view: only the current frame on the canvas, with its onion skins; play runs there",
            ));
        frames.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::Tab, true, "Frame view");
            info.selected = Some(on);
            info
        });
        if frames.clicked() {
            self.set_frame_view(true);
        }
        let sheet = ui
            .add(egui::Button::selectable(!on, "Sheet"))
            .on_hover_text("Sheet view: the whole canvas, every frame and tile together");
        sheet.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::Tab, true, "Sheet view");
            info.selected = Some(!on);
            info
        });
        if sheet.clicked() {
            self.set_frame_view(false);
        }
    }

    /// Which animation, adding and deleting one, and its name.
    fn animation_choice(&mut self, ui: &mut egui::Ui, a: &Animation) {
        let mut chosen = None;
        egui::ComboBox::from_id_salt("ochre-animation")
            .selected_text(&a.name)
            .width(96.0)
            .show_ui(ui, |ui| {
                for other in &self.info.animations {
                    if ui
                        .selectable_label(other.name == a.name, &other.name)
                        .clicked()
                    {
                        chosen = Some(other.name.clone());
                    }
                }
            })
            .response
            .on_hover_text("The animation shown")
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Animation"));
        if let Some(name) = chosen {
            self.anim.chosen = Some(name);
            self.go_to_frame(0);
        }
        if icons::button(
            ui,
            Icon::Add,
            "Add animation",
            "Add an animation: then drag across slots on the canvas",
            true,
            self.anim.adding,
        )
        .clicked()
        {
            self.animation_action(Action::AddAnimation);
        }
        if icons::button(
            ui,
            Icon::Delete,
            "Delete animation",
            "Forget this animation; its pixels stay",
            true,
            false,
        )
        .clicked()
        {
            self.animation_command("delete_animation", json!({ "name": a.name }));
        }
        let mut text = self.anim.rename.clone().unwrap_or_else(|| a.name.clone());
        let response = ui
            .add(egui::TextEdit::singleline(&mut text).desired_width(80.0))
            .on_hover_text("Rename: type, then press Enter or click away; Esc keeps the old name");
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Animation name")
        });
        if response.changed() {
            self.anim.rename = Some(text);
        }
        if response.lost_focus()
            && let Some(new) = self.anim.rename.take()
            && !ui.input(|i| i.key_pressed(egui::Key::Escape))
        {
            let new = new.trim().to_owned();
            if !new.is_empty()
                && new != a.name
                && self.animation_command("set_animation", json!({ "name": a.name, "rename": new }))
            {
                self.anim.chosen = Some(new);
            }
        }
    }

    /// Restart, back, play or pause, and next.
    fn play_buttons(&mut self, ui: &mut egui::Ui) {
        if icons::button(
            ui,
            Icon::Restart,
            "Restart",
            "Back to the first frame",
            true,
            false,
        )
        .clicked()
        {
            if self.anim.playing {
                self.anim.step = 0;
                self.anim.next_at = None;
            } else {
                self.go_to_frame(0);
            }
        }
        if icons::button(
            ui,
            Icon::StepBack,
            "Back",
            &hint(Action::PreviousFrame),
            true,
            false,
        )
        .clicked()
        {
            self.step_frame(-1);
        }
        let (play, icon) = if self.anim.playing {
            ("Pause", Icon::Pause)
        } else {
            ("Play", Icon::Play)
        };
        if icons::button(
            ui,
            icon,
            play,
            "Enter, when no pixels are being moved",
            true,
            self.anim.playing,
        )
        .clicked()
        {
            self.toggle_play();
        }
        if icons::button(
            ui,
            Icon::StepForward,
            "Next",
            &hint(Action::NextFrame),
            true,
            false,
        )
        .clicked()
        {
            self.step_frame(1);
        }
    }

    /// Gives a frame its time, if it still exists and the time is new.
    fn set_frame_time(&mut self, t: &FrameTime) {
        let now = self
            .info
            .animations
            .iter()
            .find(|a| a.name == t.animation)
            .and_then(|a| a.times.get(t.frame));
        if now.is_some_and(|&ms| ms != t.ms) {
            self.animation_command(
                "set_animation",
                json!({ "name": t.animation, "frame": t.frame, "frame_time": t.ms }),
            );
        }
    }

    /// The current frame's time, every frame's, speed and direction.
    fn timing(&mut self, ui: &mut egui::Ui, a: &Animation) {
        let frame = self.anim.frame.min(a.len() - 1);
        // Another frame was chosen before the number was let go: it still
        // goes to the frame it was typed for.
        if let Some(t) = self
            .anim
            .pending_time
            .take_if(|t| t.animation != a.name || t.frame != frame)
        {
            self.set_frame_time(&t);
        }
        ui.horizontal(|ui| {
            ui.label(format!("Frame {} time", frame + 1));
            let mut pending = self.anim.pending_time.as_ref().map(|t| t.ms);
            // Each frame has a field of its own, so text left in one never
            // reaches the next.
            let done = ui
                .push_id((&a.name, frame), |ui| {
                    Self::number_field(
                        ui,
                        "Frame time",
                        a.times[frame],
                        1..=MAX_FRAME_MS,
                        " ms",
                        &mut pending,
                    )
                })
                .inner;
            let time = |ms| FrameTime {
                animation: a.name.clone(),
                frame,
                ms,
            };
            if let Some(ms) = done {
                self.set_frame_time(&time(ms));
            }
            self.anim.pending_time = pending.map(time);
            if ui
                .small_button("All frames")
                .on_hover_text("Give every frame this frame's time")
                .clicked()
            {
                self.animation_command(
                    "set_animation",
                    json!({ "name": a.name, "frame_time": a.times[frame] }),
                );
            }
        });
        ui.horizontal(|ui| {
            ui.label("Speed");
            let mut pending = self.anim.pending_speed;
            if let Some(speed) =
                Self::number_field(ui, "Speed", a.speed, 1..=MAX_SPEED, " %", &mut pending)
            {
                self.animation_command("set_animation", json!({ "name": a.name, "speed": speed }));
            }
            self.anim.pending_speed = pending;
            let mut direction = a.direction;
            egui::ComboBox::from_id_salt("ochre-animation-direction")
                .selected_text(
                    DIRECTIONS
                        .iter()
                        .find(|d| d.0 == a.direction)
                        .map_or("", |d| d.1),
                )
                .width(80.0)
                .show_ui(ui, |ui| {
                    for (d, label) in DIRECTIONS {
                        ui.selectable_value(&mut direction, d, label);
                    }
                })
                .response
                .on_hover_text("Which way it plays")
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Direction"));
            if direction != a.direction {
                self.animation_command(
                    "set_animation",
                    json!({ "name": a.name, "direction": direction.name() }),
                );
            }
        });
    }

    /// Adding, copying and removing frames, beside the strip.
    fn frame_buttons(&mut self, ui: &mut egui::Ui, a: &Animation) {
        let frame = self.anim.frame.min(a.len() - 1);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                if icons::button(
                    ui,
                    Icon::Add,
                    "Add frame",
                    "An empty frame at the end; the canvas grows to make room when it must",
                    true,
                    false,
                )
                .clicked()
                {
                    let end = a.len();
                    self.frame_command("insert_frame", json!({}), end);
                }
                if icons::button(
                    ui,
                    Icon::Duplicate,
                    "Duplicate frame",
                    &hint_with(Action::DuplicateFrame, "A copy of this frame after it"),
                    true,
                    false,
                )
                .clicked()
                {
                    self.animation_action(Action::DuplicateFrame);
                }
            });
            ui.horizontal(|ui| {
                if icons::button(
                    ui,
                    Icon::CopyFrame,
                    "Copy frame",
                    &hint_with(
                        Action::CopyFrame,
                        "Copy this frame, every layer, to paste over another",
                    ),
                    true,
                    false,
                )
                .clicked()
                {
                    self.animation_action(Action::CopyFrame);
                }
                if icons::button(
                    ui,
                    Icon::PasteFrame,
                    "Paste frame",
                    &hint_with(Action::PasteFrame, "Paste the copied frame over this one"),
                    true,
                    false,
                )
                .clicked()
                {
                    self.animation_action(Action::PasteFrame);
                }
            });
            ui.horizontal(|ui| {
                if icons::button(
                    ui,
                    Icon::Film,
                    "Insert frame",
                    &hint_with(Action::InsertFrame, "An empty frame before this one"),
                    true,
                    false,
                )
                .clicked()
                {
                    self.animation_action(Action::InsertFrame);
                }
                if icons::button(
                    ui,
                    Icon::Delete,
                    "Delete frame",
                    &hint_with(
                        Action::DeleteFrame,
                        "Remove this frame; later frames move back",
                    ),
                    a.len() > 1,
                    false,
                )
                .clicked()
                {
                    self.animation_action(Action::DeleteFrame);
                }
            });
            ui.horizontal(|ui| {
                if icons::button(
                    ui,
                    Icon::Up,
                    "Move frame back",
                    "Swap with the frame before (or drag it in the strip)",
                    frame > 0,
                    false,
                )
                .clicked()
                {
                    self.frame_command(
                        "move_frame",
                        json!({ "from": frame, "to": frame - 1 }),
                        frame - 1,
                    );
                }
                if icons::button(
                    ui,
                    Icon::Down,
                    "Move frame on",
                    "Swap with the frame after (or drag it in the strip)",
                    frame + 1 < a.len(),
                    false,
                )
                .clicked()
                {
                    self.frame_command(
                        "move_frame",
                        json!({ "from": frame, "to": frame + 1 }),
                        frame + 1,
                    );
                }
            });
        });
    }

    /// The frames as thumbnails with their numbers and times: click one to
    /// go to it, drag one to move it.
    fn frame_strip(&mut self, ui: &mut egui::Ui, a: &Animation) {
        let (Some(grid), Some(texture)) = (self.info.tiles.grid, self.canvas.clone()) else {
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let (tw, th) = (grid.tile_width as f32, grid.tile_height as f32);
        // Room for the number and time under each picture, and a scroll bar.
        let room = (ui.available_height() - 34.0).clamp(24.0, THUMB_HEIGHT);
        let fit = (room / th).min(THUMB_HEIGHT * 1.5 / tw);
        let scale = if fit * ppp >= 1.0 {
            (fit * ppp).floor() / ppp
        } else {
            fit
        };
        let size = vec2(tw, th) * scale;
        let current = self.anim.frame.min(a.len() - 1);
        let playing = self.anim.playing.then(|| self.shown_frame(a));
        let mut go = None;
        let mut cells = Vec::with_capacity(a.len());
        egui::ScrollArea::horizontal()
            .id_salt("ochre-frame-strip")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for i in 0..a.len() {
                        let cell = vec2((size.x + 6.0).max(MIN_CELL), size.y + 20.0);
                        let (rect, response) =
                            ui.allocate_exact_size(cell, Sense::click_and_drag());
                        cells.push(rect);
                        let painter = ui.painter_at(rect.expand(1.0));
                        let picture = Rect::from_min_size(
                            pos2(rect.center().x - size.x / 2.0, rect.min.y + 3.0),
                            size,
                        );
                        let visuals = ui.visuals();
                        let fill = if i == current {
                            visuals.selection.bg_fill.gamma_multiply(0.5)
                        } else if response.hovered() {
                            visuals.widgets.hovered.weak_bg_fill
                        } else {
                            visuals.faint_bg_color
                        };
                        painter.rect_filled(rect, 3, fill);
                        let cells_uv = (picture.size() / 6.0).max(vec2(1.0, 1.0));
                        let checker = Rect::from_min_max(
                            Pos2::ZERO,
                            pos2(cells_uv.x / 2.0, cells_uv.y / 2.0),
                        );
                        painter.image(self.checker.id(), picture, checker, Color32::WHITE);
                        painter.image(
                            texture.id(),
                            picture,
                            slot_uv(a.start + i, grid, self.size),
                            Color32::WHITE,
                        );
                        if i == current {
                            painter.rect_stroke(rect, 3, (2.0, RUN_LINE), StrokeKind::Inside);
                        }
                        if playing == Some(i) {
                            let bar = Rect::from_min_size(
                                pos2(picture.min.x, picture.max.y + 1.0),
                                vec2(picture.width(), 2.0),
                            );
                            painter.rect_filled(bar, 0, RUN_LINE);
                        }
                        let weak = visuals.weak_text_color();
                        painter.text(
                            pos2(rect.min.x + 4.0, rect.max.y - 2.0),
                            egui::Align2::LEFT_BOTTOM,
                            (i + 1).to_string(),
                            FontId::proportional(11.0),
                            if i == current { RUN_LINE } else { weak },
                        );
                        painter.text(
                            pos2(rect.max.x - 4.0, rect.max.y - 2.0),
                            egui::Align2::RIGHT_BOTTOM,
                            format!("{} ms", a.times[i]),
                            FontId::proportional(10.0),
                            weak,
                        );
                        if response.drag_started() {
                            self.anim.dragging = Some(i);
                        }
                        if response.clicked() {
                            go = Some(i);
                        }
                        let name = format!("Go to frame {} ({} ms)", i + 1, a.times[i]);
                        response
                            .on_hover_text("Click to go to this frame; drag to move it")
                            .widget_info(|| {
                                let mut info =
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, &name);
                                info.selected = Some(i == current);
                                info
                            });
                    }
                });
            });
        // A frame being dragged: where it would land, and the move on release.
        if let Some(from) = self.anim.dragging {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let to = pointer.map(|p| {
                cells
                    .iter()
                    .position(|c| p.x < c.center().x)
                    .map_or(cells.len() - 1, |k| if k > from { k - 1 } else { k })
            });
            if let (Some(to), Some(&cell)) = (to, to.and_then(|t| cells.get(t)))
                && to != from
            {
                let x = if to > from {
                    cell.max.x + 2.0
                } else {
                    cell.min.x - 2.0
                };
                ui.painter()
                    .line_segment([pos2(x, cell.min.y), pos2(x, cell.max.y)], (2.0, RUN_LINE));
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.anim.dragging = None;
                match to {
                    Some(to) if to != from && from < a.len() => {
                        self.frame_command("move_frame", json!({ "from": from, "to": to }), to);
                    }
                    _ => go = go.or(Some(from)),
                }
            }
        }
        if let Some(i) = go {
            self.go_to_frame(i);
        }
    }

    /// Where the animation is: the frame showing, its time, and one round's.
    pub(super) fn timeline_status(&self) -> Option<String> {
        let a = self.animation()?;
        let shown = self.shown_frame(a);
        Some(format!(
            "Frame {} of {}, {} ms; one round {} ms",
            shown + 1,
            a.len(),
            a.duration(shown),
            a.round_ms()
        ))
    }

    pub(super) fn animation_export_form(&self) -> super::Form {
        let last = self.last_export.as_ref().and_then(|l| l.animation.clone());
        let names = &self.info.animations;
        let current = self.animation().map(|a| a.name.clone());
        let name = last
            .as_ref()
            .and_then(|l| l.name.clone())
            .or(current)
            .and_then(|n| names.iter().position(|a| a.name == n))
            .unwrap_or(0);
        super::Form::ExportAnimation {
            what: last.map_or(AnimExport::Gif, |l| l.what),
            name,
            all: false,
            scale: self.last_export.as_ref().map_or(1, |l| l.scale),
            columns: self.prefs.sheet_columns,
            open_after: self.prefs.open_after_export,
        }
    }
}

/// Playing at time `now` (seconds), having been at `step` of a play order
/// whose frames show for `times` seconds, the next due at `next` (none:
/// the step just began): the step showing now, and when the next is due.
/// A long gap (the window hidden) skips ahead rather than racing through.
fn play_step(times: &[f64], step: usize, next: Option<f64>, now: f64) -> (usize, f64) {
    let mut step = step % times.len();
    let mut next = next.unwrap_or(now + times[step]);
    if now - next > 10.0 {
        next = now;
    }
    while now >= next {
        step = (step + 1) % times.len();
        next += times[step];
    }
    (step, next)
}

/// A tooltip saying what a button does, then its action's shortcut.
fn hint_with(action: Action, what: &str) -> String {
    match crate::keymap::shortcut(action) {
        Some(keys) => format!("{what} ({keys})"),
        None => what.to_owned(),
    }
}

/// A tooltip naming an action's shortcut.
fn hint(action: Action) -> String {
    match crate::keymap::shortcut(action) {
        Some(keys) => format!("{} ({keys})", action.label()),
        None => action.label().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_steps_through_the_frames_on_time() {
        let times = [0.1, 0.1, 0.3];
        let (step, next) = play_step(&times, 0, None, 5.0);
        assert_eq!(step, 0);
        assert!((next - 5.1).abs() < 1e-9);
        assert_eq!(play_step(&times, 0, Some(5.1), 5.05).0, 0);
        assert_eq!(play_step(&times, 0, Some(5.1), 5.15).0, 1);
        let (step, next) = play_step(&times, 0, Some(5.1), 5.25);
        assert_eq!(step, 2, "the third frame shows from 5.2");
        assert!((next - 5.5).abs() < 1e-9);
        assert_eq!(play_step(&times, 2, Some(5.5), 5.55).0, 0, "round again");
        // After a long gap it carries on from now, a step at a time.
        assert_eq!(play_step(&times, 1, Some(5.0), 100.0), (2, 100.3));
    }

    #[test]
    fn exports_name_their_command_and_arguments() {
        assert_eq!(AnimExport::Gif.command(), "export_gif");
        assert_eq!(
            AnimExport::Frames.args("out", Some("walk"), 2, 4),
            json!({ "folder": "out", "scale": 2, "name": "walk" }),
            "columns only wrap sheets"
        );
        assert_eq!(
            AnimExport::Sheet.args("a.png", None, 1, 0),
            json!({ "path": "a.png", "scale": 1 })
        );
        assert_eq!(
            AnimExport::Sheet.args("a.png", None, 1, 3),
            json!({ "path": "a.png", "scale": 1, "columns": 3 })
        );
    }

    #[test]
    fn onion_skins_pick_frames_round_the_loop_without_repeats() {
        // One each way.
        assert_eq!(
            onion_frames(0, 4, true, true, 1),
            vec![(3, false, 1), (1, true, 1)]
        );
        // Two each way on five frames, nearest first.
        assert_eq!(
            onion_frames(2, 5, true, true, 2),
            vec![(1, false, 1), (3, true, 1), (0, false, 2), (4, true, 2)]
        );
        // Two frames: the one before is the one after; it shows once.
        assert_eq!(onion_frames(0, 2, true, true, 3), vec![(1, false, 1)]);
        assert!(onion_frames(0, 4, false, false, 2).is_empty());
        assert_eq!(fade(1, 2), 1.0);
        assert_eq!(fade(2, 2), 0.5);
    }

    #[test]
    fn a_ghost_keeps_only_what_differs_from_the_frame() {
        let sky = [100, 150, 250, 255];
        let ball = [200, 40, 40, 255];
        let ghost = [sky, ball, [0, 0, 0, 0], sky, sky].concat();
        let here = [sky, sky, sky, ball, sky].concat();
        let out = ghost_pixels(&ghost, &here, Color32::from_rgb(255, 0, 0));
        assert_eq!(&out[0..4], &[0, 0, 0, 0], "the same sky is left out");
        assert_eq!(&out[4..8], &[227, 20, 20, 255], "the ball, tinted");
        assert_eq!(&out[8..12], &[0, 0, 0, 0], "transparent stays so");
        assert_eq!(
            &out[12..16],
            &[0, 0, 0, 0],
            "its sky never covers this frame's ball"
        );
    }
}
