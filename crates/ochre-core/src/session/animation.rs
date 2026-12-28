//! The session's animation commands: naming runs of slots as
//! animations, rearranging their frames, and exporting them as an animated
//! GIF, separate PNG frames or a sprite sheet with its JSON.

use std::path::Path;

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::animation::{self, Animation, Direction, FRAME_MS, MAX_ANIMATIONS};
use crate::document::Canvas;
use crate::history::Op;
use crate::render::{self, Backdrop, Image, RenderOptions};
use crate::tiles::{Grid, TileRef, oriented};
use crate::{Error, Rgba};

/// What `set_animation` changes; anything left `None` stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnimationChange {
    pub rename: Option<String>,
    /// A pixel in the slot of the first frame.
    pub start: Option<(i32, i32)>,
    pub frames: Option<usize>,
    /// Every frame's time, or only `frame`'s when that is given.
    pub frame_time: Option<u32>,
    pub frame: Option<usize>,
    pub speed: Option<u32>,
    pub direction: Option<Direction>,
}

/// How a frame command rearranges an animation's slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameEdit {
    /// An empty frame before this one (or after the last).
    Insert(usize),
    /// A copy of this frame, just after it.
    Duplicate(usize),
    Delete(usize),
    Move {
        from: usize,
        to: usize,
    },
}

impl Session {
    fn animation_grid(&self, what: &str) -> Result<Grid, Error> {
        self.doc.grid().ok_or_else(|| {
            Error::state(format!(
                "{what}: animations need a tiled document, each frame one slot; give a grid with set_tile_grid"
            ))
        })
    }

    fn find_animation(&self, what: &str, name: &str) -> Result<(usize, Animation), Error> {
        self.doc
            .animation(name)
            .map(|(i, a)| (i, a.clone()))
            .ok_or_else(|| {
                let names: Vec<&str> = self
                    .doc
                    .animations()
                    .iter()
                    .map(|a| a.name.as_str())
                    .collect();
                Error::invalid(if names.is_empty() {
                    format!("{what}: there is no animation \"{name}\"; the document has none")
                } else {
                    format!(
                        "{what}: there is no animation \"{name}\"; there are: {}",
                        names.join(", ")
                    )
                })
            })
    }

    /// The slot holding (x, y) as the start of `frames` frames, checked.
    fn animation_start(&self, what: &str, x: i32, y: i32, frames: usize) -> Result<usize, Error> {
        self.animation_grid(what)?;
        let start = self.doc.slot_at(x, y).ok_or_else(|| {
            Error::invalid(format!(
                "{what}: ({x}, {y}) is off the {}x{} canvas",
                self.doc.width(),
                self.doc.height()
            ))
        })?;
        self.check_run(what, start, frames)?;
        Ok(start)
    }

    fn check_run(&self, what: &str, start: usize, frames: usize) -> Result<(), Error> {
        let (cols, rows) = self.doc.slot_counts();
        let total = (cols * rows) as usize;
        if start + frames > total {
            return Err(Error::invalid(format!(
                "{what}: {frames} frames from slot {} (column {}, row {}) run past the last slot; the canvas has {total} slots, {cols} across",
                start,
                start % cols as usize,
                start / cols as usize
            )));
        }
        Ok(())
    }

    fn set_animations_step(&mut self, label: &str, after: Vec<Animation>) {
        let before = self.doc.animations().to_vec();
        self.apply(label, vec![Op::Animations(Box::new([before, after]))]);
    }

    pub(super) fn add_animation(
        &mut self,
        name: &str,
        (x, y): (i32, i32),
        frames: usize,
        frame_time: Option<u32>,
        speed: Option<u32>,
        direction: Option<Direction>,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "add_animation";
        animation::check_name(name)?;
        let start = self.animation_start(WHAT, x, y, frames)?;
        if self.doc.animation(name).is_some() {
            return Err(Error::invalid(format!(
                "{WHAT}: there is already an animation \"{name}\"; change it with set_animation or pick another name"
            )));
        }
        if self.doc.animations().len() >= MAX_ANIMATIONS {
            return Err(Error::state(format!(
                "{WHAT}: a document holds at most {MAX_ANIMATIONS} animations"
            )));
        }
        let mut a = Animation::new(name, start, frames, frame_time.unwrap_or(FRAME_MS));
        a.speed = speed.unwrap_or(100);
        a.direction = direction.unwrap_or_default();
        let summary = format!("Added animation {}", self.describe(&a));
        let mut all = self.doc.animations().to_vec();
        all.push(a);
        self.set_animations_step("Add animation", all);
        Ok(self.animation_outcome(summary, name))
    }

    pub(super) fn set_animation(
        &mut self,
        name: &str,
        change: AnimationChange,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "set_animation";
        let (i, before) = self.find_animation(WHAT, name)?;
        let mut a = before.clone();
        if let Some(new) = &change.rename {
            animation::check_name(new)?;
            if new != name && self.doc.animation(new).is_some() {
                return Err(Error::invalid(format!(
                    "{WHAT}: there is already an animation \"{new}\""
                )));
            }
            a.name.clone_from(new);
        }
        if let Some(n) = change.frames {
            let last = *a.times.last().expect("an animation has frames");
            a.times.resize(n, last);
        }
        if let Some((x, y)) = change.start {
            a.start = self.animation_start(WHAT, x, y, a.len())?;
        } else {
            self.check_run(WHAT, a.start, a.len())?;
        }
        match (change.frame, change.frame_time) {
            (Some(f), Some(ms)) => {
                self.check_frame(WHAT, &a, f)?;
                a.times[f] = ms;
            }
            (None, Some(ms)) => a.times.fill(ms),
            (Some(_), None) => {
                return Err(Error::invalid(format!(
                    "{WHAT}: \"frame\" says which frame's time to set; give frame_time too"
                )));
            }
            (None, None) => {}
        }
        if let Some(s) = change.speed {
            a.speed = s;
        }
        if let Some(d) = change.direction {
            a.direction = d;
        }
        if a == before {
            return Ok(self.animation_outcome(
                format!("Animation {} is already so", self.describe(&a)),
                name,
            ));
        }
        let summary = format!("Animation {}", self.describe(&a));
        let new_name = a.name.clone();
        let mut all = self.doc.animations().to_vec();
        all[i] = a;
        self.set_animations_step("Change animation", all);
        Ok(self.animation_outcome(summary, &new_name))
    }

    pub(super) fn delete_animation(&mut self, name: &str) -> Result<Outcome, Error> {
        let (i, _) = self.find_animation("delete_animation", name)?;
        let mut all = self.doc.animations().to_vec();
        all.remove(i);
        self.set_animations_step("Delete animation", all);
        Ok(Outcome::text(self.note_transaction(format!(
            "Deleted animation \"{name}\"; its frames' pixels stay on the canvas"
        ))))
    }

    fn check_frame(&self, what: &str, a: &Animation, frame: usize) -> Result<(), Error> {
        if frame >= a.len() {
            return Err(Error::invalid(format!(
                "{what}: \"{}\" has {} frames, 0 to {}; there is no frame {frame}",
                a.name,
                a.len(),
                a.len() - 1
            )));
        }
        Ok(())
    }

    /// Whether every layer has colour 0 and no tile link in `slot`.
    fn slot_is_empty(&self, slot: usize) -> bool {
        let b = self
            .doc
            .slot_bounds(slot)
            .expect("animations are on tiled documents");
        let w = self.doc.width() as usize;
        self.doc.layers().iter().all(|l| {
            l.slot(slot).is_none()
                && (b.y..b.y + b.height as i32).all(|y| {
                    let row = y as usize * w + b.x as usize;
                    l.pixels()[row..row + b.width as usize]
                        .iter()
                        .all(|&p| p == 0)
                })
        })
    }

    /// Rearranges an animation's frames: their pixels and tile links on
    /// every layer move between slots, with their times, in one step.
    pub(super) fn edit_frames(&mut self, name: &str, edit: FrameEdit) -> Result<Outcome, Error> {
        let what = match edit {
            FrameEdit::Insert(_) => "insert_frame",
            FrameEdit::Duplicate(_) => "duplicate_frame",
            FrameEdit::Delete(_) => "delete_frame",
            FrameEdit::Move { .. } => "move_frame",
        };
        let (i, a) = self.find_animation(what, name)?;
        let n = a.len();
        let edit = match edit {
            FrameEdit::Insert(usize::MAX) => FrameEdit::Insert(n),
            e => e,
        };
        // For each slot of the new run, which old frame it shows (None:
        // empty), and the new times.
        let mut sources: Vec<Option<usize>> = (0..n).map(Some).collect();
        let mut times = a.times.clone();
        // A new size for the canvas, when a frame is added after the last
        // slot there is.
        let mut grow = None;
        let (label, summary) = match edit {
            FrameEdit::Insert(f) | FrameEdit::Duplicate(f) => {
                let copy = matches!(edit, FrameEdit::Duplicate(_));
                if copy {
                    self.check_frame(what, &a, f)?;
                } else if f > n {
                    return Err(Error::invalid(format!(
                        "{what}: \"{name}\" has {n} frames; insert at 0 to {n}"
                    )));
                }
                let end = a.start + n;
                let (cols, rows) = self.doc.slot_counts();
                if end == (cols * rows) as usize {
                    grow = Some(self.room_for_a_frame(what)?);
                } else if !self.slot_is_empty(end) {
                    let cols = self.doc.slot_counts().0 as usize;
                    return Err(Error::state(format!(
                        "{what}: the slot after the last frame (column {}, row {}) is not empty, and adding a frame would cover it; clear or move it first",
                        end % cols,
                        end / cols
                    )));
                }
                let at = if copy { f + 1 } else { f };
                sources.insert(at, copy.then_some(f));
                times.insert(
                    at,
                    if copy {
                        a.times[f]
                    } else {
                        a.times[f.min(n - 1)]
                    },
                );
                if copy {
                    (
                        "Duplicate frame",
                        format!("Copied frame {f} of \"{name}\" to frame {at}"),
                    )
                } else {
                    (
                        "Insert frame",
                        format!("Inserted an empty frame {at} in \"{name}\""),
                    )
                }
            }
            FrameEdit::Delete(f) => {
                self.check_frame(what, &a, f)?;
                if n == 1 {
                    return Err(Error::invalid(format!(
                        "{what}: \"{name}\" has only one frame; delete the animation instead"
                    )));
                }
                sources.remove(f);
                times.remove(f);
                sources.push(None);
                (
                    "Delete frame",
                    format!(
                        "Deleted frame {f} of \"{name}\"; later frames moved back one and the slot after the new last frame was cleared"
                    ),
                )
            }
            FrameEdit::Move { from, to } => {
                self.check_frame(what, &a, from)?;
                self.check_frame(what, &a, to)?;
                if from == to {
                    return Ok(Outcome::text(format!(
                        "Frame {from} of \"{name}\" is already there"
                    )));
                }
                let s = sources.remove(from);
                sources.insert(to, s);
                let t = times.remove(from);
                times.insert(to, t);
                (
                    "Move frame",
                    format!("Moved frame {from} of \"{name}\" to {to}"),
                )
            }
        };
        let before = self.doc.canvas();
        let (source, width, summary) = match grow {
            Some((w, h)) => (
                self.doc.resized(w, h, 0),
                w,
                format!("{summary}; the canvas grew to {w}x{h} to make room"),
            ),
            None => (before.clone(), self.doc.width(), summary),
        };
        let mut after = source.clone();
        copy_slots(&source, &mut after, width, &a, &sources);
        after.animations[i].times = times;
        self.apply(
            label,
            vec![Op::Canvas {
                before: Box::new(before),
                after: Box::new(after),
            }],
        );
        Ok(self.animation_outcome(summary, name))
    }

    /// The canvas size with room for one more slot after the last: a tile
    /// wider when it is one row of tiles, else a row taller, so every slot
    /// keeps its number.
    fn room_for_a_frame(&self, what: &str) -> Result<(u32, u32), Error> {
        let g = self.doc.grid().expect("animations are on tiled documents");
        let (w, h) = (self.doc.width(), self.doc.height());
        let (_, rows) = self.doc.slot_counts();
        let size = if rows == 1 {
            (w + g.tile_width, h)
        } else {
            (w, h + g.tile_height)
        };
        if size.0 > crate::MAX_SIDE || size.1 > crate::MAX_SIDE {
            return Err(Error::state(format!(
                "{what}: the animation ends at the last slot, and the canvas cannot grow past {} pixels a side to make room",
                crate::MAX_SIDE
            )));
        }
        Ok(size)
    }

    fn describe(&self, a: &Animation) -> String {
        let cols = self.doc.slot_counts().0 as usize;
        let same = a.times.iter().all(|&t| t == a.times[0]);
        let times = if same {
            format!("{} ms each", a.times[0])
        } else {
            format!(
                "{} ms in all",
                a.times.iter().map(|&t| t as u64).sum::<u64>()
            )
        };
        let mut s = format!(
            "\"{}\": {} frames from column {}, row {}, {times}",
            a.name,
            a.len(),
            a.start % cols,
            a.start / cols
        );
        if a.speed != 100 {
            s.push_str(&format!(", speed {}%", a.speed));
        }
        if a.direction != Direction::Forward {
            s.push_str(&format!(", {}", a.direction.name().replace('_', "-")));
        }
        s
    }

    fn animation_outcome(&self, summary: String, name: &str) -> Outcome {
        Outcome {
            summary: self.note_transaction(summary),
            data: self
                .doc
                .animation(name)
                .map(|(_, a)| self.animation_json(a)),
            ..Outcome::default()
        }
    }

    fn animation_json(&self, a: &Animation) -> Value {
        let cols = self.doc.slot_counts().0 as usize;
        json!({
            "name": a.name,
            "column": a.start % cols,
            "row": a.start / cols,
            "frames": a.len(),
            "times": a.times,
            "speed": a.speed,
            "direction": a.direction.name(),
            "round_ms": a.round_ms(),
        })
    }

    /// The animation facts for `info`.
    pub(super) fn animations_json(&self) -> Value {
        self.doc
            .animations()
            .iter()
            .map(|a| self.animation_json(a))
            .collect()
    }

    /// Each frame of `a` as shown (visible layers, no backdrop), scaled.
    fn frame_images(&self, a: &Animation, scale: u32) -> Result<Vec<Image>, Error> {
        a.slots()
            .map(|slot| {
                render::render(
                    &self.doc,
                    &RenderOptions {
                        zoom: scale,
                        region: self.doc.slot_bounds(slot),
                        grid: false,
                        backdrop: Backdrop::None,
                        reference: false,
                    },
                )
            })
            .collect()
    }

    /// An animated GIF of `a` in its play order, looping forever.
    fn animation_gif(&self, a: &Animation, scale: u32) -> Result<Vec<u8>, Error> {
        let images = self.frame_images(a, scale)?;
        let order = a.order();
        let frames: Vec<&Image> = order.iter().map(|&i| &images[i]).collect();
        let times: Vec<u32> = order.iter().map(|&i| a.duration(i)).collect();
        animation::encode_gif(&frames, &times)
    }

    pub(super) fn export_gif(&self, path: &str, name: &str, scale: u32) -> Result<Outcome, Error> {
        let (_, a) = self.find_animation("export_gif", name)?;
        let bytes = self.animation_gif(&a, scale)?;
        write(path, &bytes)?;
        Ok(Outcome {
            summary: format!(
                "Exported \"{name}\" as a GIF of {} frames at scale {scale} to {path} ({} bytes)",
                a.order().len(),
                bytes.len()
            ),
            data: Some(json!({ "path": path, "bytes": bytes.len() })),
            ..Outcome::default()
        })
    }

    pub(super) fn export_frames(
        &self,
        folder: &str,
        name: &str,
        scale: u32,
    ) -> Result<Outcome, Error> {
        let (_, a) = self.find_animation("export_frames", name)?;
        std::fs::create_dir_all(folder)
            .map_err(|e| Error::Io(format!("could not make the folder {folder}: {e}")))?;
        let stem = file_stem(name);
        let digits = a.len().to_string().len().max(2);
        let mut paths = Vec::new();
        for (i, image) in self.frame_images(&a, scale)?.iter().enumerate() {
            let path = Path::new(folder).join(format!("{stem}-{i:0digits$}.png"));
            let shown = path.display().to_string();
            write(&shown, &render::encode_png(image)?)?;
            paths.push(shown);
        }
        Ok(Outcome {
            summary: format!(
                "Exported {} frames of \"{name}\" at scale {scale} to {folder}, {} to {}",
                paths.len(),
                Path::new(&paths[0])
                    .file_name()
                    .unwrap_or_default()
                    .display(),
                Path::new(&paths[paths.len() - 1])
                    .file_name()
                    .unwrap_or_default()
                    .display()
            ),
            data: Some(json!({ "paths": paths })),
            ..Outcome::default()
        })
    }

    /// A sprite sheet: one row per animation, its frames left to right,
    /// and a JSON file beside it saying where each frame is and how long
    /// it shows.
    /// What `copy_frame` holds, if anything: for carrying a frame to
    /// another document's session.
    pub fn frame_clip(&self) -> Option<&FrameClip> {
        self.frame_clip.as_ref()
    }

    pub fn set_frame_clip(&mut self, clip: Option<FrameClip>) {
        self.frame_clip = clip;
    }

    pub(super) fn copy_frame(&mut self, name: &str, frame: usize) -> Result<Outcome, Error> {
        const WHAT: &str = "copy_frame";
        let g = self.animation_grid(WHAT)?;
        let (_, a) = self.find_animation(WHAT, name)?;
        self.check_frame(WHAT, &a, frame)?;
        let slot = a.start + frame;
        let (x, y) = g.slot_origin(slot, self.doc.width());
        let (w, tw, th) = (
            self.doc.width() as usize,
            g.tile_width as usize,
            g.tile_height as usize,
        );
        let layers: Vec<(Vec<u8>, Option<TileRef>)> = self
            .doc
            .layers()
            .iter()
            .map(|l| {
                let mut pixels = Vec::with_capacity(tw * th);
                for row in 0..th {
                    let at = (y as usize + row) * w + x as usize;
                    pixels.extend_from_slice(&l.pixels()[at..at + tw]);
                }
                (pixels, l.slot(slot))
            })
            .collect();
        let count = layers.len();
        self.frame_clip = Some(FrameClip {
            width: g.tile_width,
            height: g.tile_height,
            layers,
            source: format!("frame {frame} of \"{name}\""),
        });
        Ok(Outcome::text(format!(
            "Copied frame {frame} of \"{name}\" ({count} layer{}); paste it over a frame with paste_frame",
            if count == 1 { "" } else { "s" }
        )))
    }

    pub(super) fn paste_frame(&mut self, name: &str, frame: usize) -> Result<Outcome, Error> {
        const WHAT: &str = "paste_frame";
        let Some(clip) = self.frame_clip.clone() else {
            return Err(Error::state(format!(
                "{WHAT}: nothing to paste; copy a frame first with copy_frame. Nothing changed"
            )));
        };
        let g = self.animation_grid(WHAT)?;
        if (clip.width, clip.height) != (g.tile_width, g.tile_height) {
            return Err(Error::invalid(format!(
                "{WHAT}: the copied frame is {}x{} and this document's frames are {}x{}",
                clip.width, clip.height, g.tile_width, g.tile_height
            )));
        }
        let (_, a) = self.find_animation(WHAT, name)?;
        self.check_frame(WHAT, &a, frame)?;
        let slot = a.start + frame;
        let width = self.doc.width();
        let (x, y) = g.slot_origin(slot, width);
        let (w, tw, th) = (
            width as usize,
            g.tile_width as usize,
            g.tile_height as usize,
        );
        let before = self.doc.canvas();
        let mut after = before.clone();
        let count = (g.columns(before.width) * g.rows(before.height)) as usize;
        let mut links = 0;
        for (layer, pixels) in after.layers.iter_mut().enumerate() {
            let copied = clip.layers.get(layer);
            for row in 0..th {
                let at = (y as usize + row) * w + x as usize;
                match copied {
                    Some((p, _)) => {
                        pixels[at..at + tw].copy_from_slice(&p[row * tw..(row + 1) * tw]);
                    }
                    None => pixels[at..at + tw].fill(0),
                }
            }
            // A link stays only while its tile still shows these pixels.
            let link = copied.and_then(|(p, link)| {
                link.filter(|r| {
                    before
                        .tiles
                        .get(r.tile as usize)
                        .is_some_and(|t| oriented(t, r.orient, &g) == *p)
                })
            });
            links += usize::from(link.is_some());
            let slots = &mut after.slots[layer];
            if link.is_some() && slots.len() < count {
                slots.resize(count, None);
            }
            if let Some(s) = slots.get_mut(slot) {
                *s = link;
            }
        }
        if after == before {
            return Ok(Outcome::text(format!(
                "Frame {frame} of \"{name}\" already shows {}; nothing changed",
                clip.source
            )));
        }
        self.apply(
            "Paste frame",
            vec![Op::Canvas {
                before: Box::new(before),
                after: Box::new(after),
            }],
        );
        let layers = self.doc.layers().len();
        let mut summary = format!("Pasted {} over frame {frame} of \"{name}\"", clip.source);
        if links > 0 {
            summary.push_str(&format!(
                ", {links} tile link{} kept",
                if links == 1 { "" } else { "s" }
            ));
        }
        match clip.layers.len().cmp(&layers) {
            std::cmp::Ordering::Less => summary.push_str(&format!(
                "; it had {} layers and this document {layers}, so the frame was cleared on the layers above",
                clip.layers.len()
            )),
            std::cmp::Ordering::Greater => summary.push_str(&format!(
                "; it had {} layers and this document {layers}, so its top layers were left out",
                clip.layers.len()
            )),
            std::cmp::Ordering::Equal => {}
        }
        Ok(self.animation_outcome(summary, name))
    }

    pub(super) fn export_sheet(
        &self,
        path: &str,
        name: Option<&str>,
        scale: u32,
        columns: Option<u32>,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "export_sheet";
        let g = self.animation_grid(WHAT)?;
        let chosen: Vec<Animation> = match name {
            Some(n) => vec![self.find_animation(WHAT, n)?.1],
            None => self.doc.animations().to_vec(),
        };
        if chosen.is_empty() {
            return Err(Error::state(format!(
                "{WHAT}: the document has no animations; add one with add_animation"
            )));
        }
        let (fw, fh) = (g.tile_width * scale, g.tile_height * scale);
        let longest = chosen.iter().map(Animation::len).max().unwrap_or(1) as u32;
        // Each animation starts a row; with columns, its frames wrap.
        let across = columns.map_or(longest, |c| c.min(longest).max(1));
        let rows_of = |a: &Animation| (a.len() as u32).div_ceil(across);
        let down: u32 = chosen.iter().map(rows_of).sum();
        let (w, h) = (fw * across, fh * down);
        if w > crate::MAX_SIDE * 4 || h > crate::MAX_SIDE * 4 {
            return Err(Error::invalid(format!(
                "{WHAT}: the sheet would be {w}x{h}; use a smaller scale or fewer animations"
            )));
        }
        let mut sheet = Image {
            width: w,
            height: h,
            rgba: vec![0; (w * h * 4) as usize],
        };
        let mut entries = Vec::new();
        let mut first_row = 0;
        for a in &chosen {
            let mut frames = Vec::new();
            for (i, image) in self.frame_images(a, scale)?.iter().enumerate() {
                let (col, row) = (i as u32 % across, first_row + i as u32 / across);
                let (ox, oy) = (col * fw, row * fh);
                for y in 0..fh {
                    let src = (y * fw * 4) as usize;
                    let dst = (((oy + y) * w + ox) * 4) as usize;
                    sheet.rgba[dst..dst + (fw * 4) as usize]
                        .copy_from_slice(&image.rgba[src..src + (fw * 4) as usize]);
                }
                frames.push(json!({
                    "x": ox, "y": oy, "width": fw, "height": fh,
                    "duration": a.duration(i),
                }));
            }
            first_row += rows_of(a);
            entries.push(json!({
                "name": a.name,
                "direction": a.direction.name(),
                "speed": a.speed,
                "frames": frames,
                "order": a.order(),
            }));
        }
        let json_path = Path::new(path).with_extension("json");
        if json_path == Path::new(path) {
            return Err(Error::invalid(format!(
                "{WHAT}: {path} is where the JSON goes; name the sheet .png"
            )));
        }
        let image_name = Path::new(path)
            .file_name()
            .map_or_else(|| path.to_owned(), |f| f.display().to_string());
        let description = json!({
            "image": image_name,
            "width": w,
            "height": h,
            "frame_width": fw,
            "frame_height": fh,
            "columns": across,
            "scale": scale,
            "animations": entries,
        });
        let png = render::encode_png(&sheet)?;
        write(path, &png)?;
        let json_shown = json_path.display().to_string();
        let text = serde_json::to_string_pretty(&description).expect("JSON values always print");
        write(&json_shown, text.as_bytes())?;
        Ok(Outcome {
            summary: format!(
                "Exported a {w}x{h} sheet of {}, {fw}x{fh} frames, to {path} and {json_shown}",
                match chosen.len() {
                    1 => "1 animation".to_owned(),
                    n => format!("{n} animations"),
                }
            ),
            data: Some(json!({ "path": path, "json": json_shown, "bytes": png.len() })),
            ..Outcome::default()
        })
    }

    /// A strip of the frames left to right with a gap between them, and,
    /// if asked, the animation as GIF bytes.
    pub(super) fn view_animation(
        &self,
        name: &str,
        zoom: Option<u32>,
        gif: bool,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "view_animation";
        let g = self.animation_grid(WHAT)?;
        let (_, a) = self.find_animation(WHAT, name)?;
        let n = a.len() as u32;
        let zoom = zoom.unwrap_or_else(|| {
            RenderOptions::auto_zoom(g.tile_width * n, g.tile_height, super::AUTO_VIEW_FIT)
        });
        let (fw, fh) = (g.tile_width * zoom, g.tile_height * zoom);
        let gap = zoom.clamp(2, 8);
        let w = n * fw + (n - 1) * gap;
        let mut strip = Image {
            width: w,
            height: fh,
            rgba: vec![0; (w * fh * 4) as usize],
        };
        // Checks behind each frame, plain grey in the gaps.
        let check = |x: u32, y: u32| -> Rgba {
            let light = ((x / 8) + (y / 8)).is_multiple_of(2);
            if light {
                Rgba::new(0xcc, 0xcc, 0xcc, 255)
            } else {
                Rgba::new(0x99, 0x99, 0x99, 255)
            }
        };
        for (i, image) in self.frame_images(&a, zoom)?.iter().enumerate() {
            let ox = i as u32 * (fw + gap);
            for y in 0..fh {
                for x in 0..fw {
                    let s = ((y * fw + x) * 4) as usize;
                    let src = Rgba::new(
                        image.rgba[s],
                        image.rgba[s + 1],
                        image.rgba[s + 2],
                        image.rgba[s + 3],
                    );
                    let c = render::over(src, check(x, y));
                    let d = ((y * w + ox + x) * 4) as usize;
                    strip.rgba[d..d + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
                }
            }
            if i + 1 < n as usize {
                for y in 0..fh {
                    for x in ox + fw..ox + fw + gap {
                        let d = ((y * w + x) * 4) as usize;
                        strip.rgba[d..d + 4].copy_from_slice(&[0x44, 0x44, 0x44, 255]);
                    }
                }
            }
        }
        let bytes = if gif {
            Some(self.animation_gif(&a, zoom)?)
        } else {
            None
        };
        let mut summary = format!(
            "View of {} at zoom {zoom}: {}x{} strip, one round {} ms",
            self.describe(&a),
            strip.width,
            strip.height,
            a.round_ms()
        );
        if let Some(b) = &bytes {
            summary.push_str(&format!(", and a {}-byte GIF", b.len()));
        }
        Ok(Outcome {
            summary,
            data: Some(self.animation_json(&a)),
            image: Some(strip),
            gif: bytes,
            ..Outcome::default()
        })
    }
}

/// Copies frames from `before` into `after`: slot `a.start + k` of the new
/// run gets old frame `sources[k]`, or colour 0 and no link for `None`.
/// A frame taken by `copy_frame`: each layer's pixels in its slot, row by
/// row, with the slot's tile link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameClip {
    width: u32,
    height: u32,
    layers: Vec<(Vec<u8>, Option<TileRef>)>,
    /// Where it came from, for messages: "frame 2 of \"walk\"".
    source: String,
}

impl FrameClip {
    /// Where it came from, such as `frame 2 of "walk"`.
    pub fn source(&self) -> &str {
        &self.source
    }
}

fn copy_slots(
    before: &Canvas,
    after: &mut Canvas,
    width: u32,
    a: &Animation,
    sources: &[Option<usize>],
) {
    let g = before.grid.expect("animations are on tiled documents");
    let (tw, th) = (g.tile_width as usize, g.tile_height as usize);
    let w = width as usize;
    let count = (g.columns(before.width) * g.rows(before.height)) as usize;
    for (layer, pixels) in after.layers.iter_mut().enumerate() {
        let old = &before.layers[layer];
        let old_slots = &before.slots[layer];
        let slots = &mut after.slots[layer];
        let linked = old_slots.iter().any(Option::is_some);
        if linked && slots.len() < count {
            slots.resize(count, None);
        }
        for (k, source) in sources.iter().enumerate() {
            let to = a.start + k;
            let (tx, ty) = g.slot_origin(to, width);
            for y in 0..th {
                let dst = (ty as usize + y) * w + tx as usize;
                match source {
                    Some(f) => {
                        let (fx, fy) = g.slot_origin(a.start + f, width);
                        let src = (fy as usize + y) * w + fx as usize;
                        pixels[dst..dst + tw].copy_from_slice(&old[src..src + tw]);
                    }
                    None => pixels[dst..dst + tw].fill(0),
                }
            }
            if linked {
                slots[to] = source.and_then(|f| old_slots.get(a.start + f).copied().flatten());
            }
        }
    }
}

fn write(path: &str, bytes: &[u8]) -> Result<(), Error> {
    std::fs::write(path, bytes).map_err(|e| Error::Io(format!("could not write {path}: {e}")))
}

/// A name made safe for a file name: letters, digits, '-' and '_' kept,
/// anything else '_'.
fn file_stem(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "frame".into() } else { s }
}
