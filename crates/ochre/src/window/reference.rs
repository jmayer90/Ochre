//! The reference picture in the window: drawn under or over the
//! canvas at full screen resolution, a side panel section to set it, and
//! moving it with the mouse. Every change is a `set_reference` command, so
//! the window does nothing an agent cannot; while a slider or the mouse is
//! dragging, the window shows the change and runs the command on release,
//! as one undo step.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, pos2, vec2,
};
use ochre_core::{Image, MAX_REFERENCE_SCALE, Reference};
use serde_json::{Map, Value, json};

use super::{App, Gesture, Request};
use crate::keymap::{self, Action};

/// Big references stay sharp when zoomed in and smooth when zoomed out.
const TEXTURE: TextureOptions = TextureOptions {
    magnification: egui::TextureFilter::Nearest,
    minification: egui::TextureFilter::Linear,
    wrap_mode: egui::TextureWrapMode::ClampToEdge,
    mipmap_mode: None,
};

/// The reference's picture on the GPU, and which picture it is.
pub(super) struct RefTexture {
    image: Arc<Image>,
    texture: TextureHandle,
}

impl App {
    /// The reference as shown: being changed by a drag, or as saved.
    pub(super) fn shown_reference(&self) -> Option<&Reference> {
        self.reference_preview
            .as_ref()
            .or(self.info.reference.as_ref())
    }

    /// Uploads the reference's picture when it changes.
    pub(super) fn update_reference_texture(&mut self, ctx: &egui::Context) {
        let Some(image) = self.info.reference.as_ref().map(|r| r.image.clone()) else {
            self.reference_texture = None;
            return;
        };
        if self
            .reference_texture
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(&t.image, &image))
        {
            return;
        }
        let size = [image.width as usize, image.height as usize];
        let color = ColorImage::from_rgba_unmultiplied(size, &image.rgba);
        let texture = ctx.load_texture("reference", color, TEXTURE);
        self.reference_texture = Some(RefTexture { image, texture });
    }

    /// Paints the reference over `canvas` (the canvas on screen, `scale`
    /// points per canvas pixel) if it shows on this side of the drawing.
    pub(super) fn paint_reference(
        &self,
        painter: &egui::Painter,
        canvas: Rect,
        scale: f32,
        above: bool,
    ) {
        let (Some(r), Some(t)) = (self.shown_reference(), &self.reference_texture) else {
            return;
        };
        if !r.visible || r.above != above || r.opacity == 0 {
            return;
        }
        let per_pixel = scale * r.scale as f32 / 100.0;
        let min = canvas.min + vec2(r.x as f32, r.y as f32) * scale;
        let size = vec2(r.image.width as f32, r.image.height as f32) * per_pixel;
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let tint = Color32::from_white_alpha(r.opacity);
        painter.image(t.texture.id(), Rect::from_min_size(min, size), uv, tint);
    }

    /// The side panel's Reference section.
    pub(super) fn reference_panel(&mut self, ui: &mut egui::Ui) {
        let Some(saved) = self.info.reference.clone() else {
            ui.weak("A picture to trace or compare against. It is saved with the document but never exported.");
            if ui
                .button(Action::LoadReference.label())
                .on_hover_text(tip(Action::LoadReference, "Choose a PNG"))
                .clicked()
            {
                self.requests.push(Request::LoadReference);
            }
            return;
        };
        let mut r = self.shown_reference().cloned().unwrap_or(saved.clone());
        let mut dragging = false;
        let mut release = false;
        let watch = |response: egui::Response, dragging: &mut bool, release: &mut bool| {
            *dragging |= response.dragged() || response.has_focus();
            *release |= response.drag_stopped()
                || response.lost_focus()
                || (response.changed() && !response.dragged() && !response.has_focus());
        };
        ui.horizontal(|ui| {
            let response = ui
                .checkbox(&mut r.visible, "Show")
                .on_hover_text(tip(Action::ToggleReference, "Show or hide the reference"));
            watch(response, &mut dragging, &mut release);
            let response = ui
                .checkbox(&mut r.above, "Over the drawing")
                .on_hover_text("Show it over the drawing instead of under it");
            watch(response, &mut dragging, &mut release);
        });
        ui.horizontal(|ui| {
            let mut percent = (r.opacity as f32 / 255.0 * 100.0).round() as u32;
            let response = ui
                .add(egui::Slider::new(&mut percent, 0..=100).suffix("%"))
                .on_hover_text("How solid the reference is");
            // Only when moved: not every opacity is a whole percentage.
            if response.changed() {
                r.opacity = (percent as f32 / 100.0 * 255.0).round() as u8;
            }
            watch(response, &mut dragging, &mut release);
            ui.label("Opacity");
        });
        ui.horizontal(|ui| {
            ui.label("Size");
            let response = ui
                .add(
                    egui::DragValue::new(&mut r.scale)
                        .range(1..=MAX_REFERENCE_SCALE)
                        .suffix("%"),
                )
                .on_hover_text("100% is one of its pixels per canvas pixel");
            watch(response, &mut dragging, &mut release);
            ui.label("At");
            let response = ui
                .add(egui::DragValue::new(&mut r.x).prefix("x "))
                .on_hover_text("Its left edge, in canvas pixels");
            watch(response, &mut dragging, &mut release);
            let response = ui
                .add(egui::DragValue::new(&mut r.y).prefix("y "))
                .on_hover_text("Its top edge, in canvas pixels");
            watch(response, &mut dragging, &mut release);
        });
        let (w, h) = r.size_on_canvas();
        ui.weak(format!(
            "{} × {} pixels, {w} × {h} on the canvas",
            r.image.width, r.image.height
        ));
        if r != saved {
            self.reference_preview = Some(r);
        }
        if release {
            self.commit_reference();
        } else if !dragging && self.reference_preview.is_some() && !self.moving_reference_now() {
            // A change that did not come from a drag (typing, a click).
            self.commit_reference();
        }
        ui.horizontal_wrapped(|ui| {
            let moving = self.moving_reference;
            let button = ui.selectable_label(moving, "Move");
            button.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, moving, "Move reference")
            });
            if button
                .on_hover_text(tip(
                    Action::MoveReference,
                    "While on, dragging on the canvas moves the reference instead of drawing",
                ))
                .clicked()
            {
                self.moving_reference = !moving;
                self.moving_axes &= moving;
            }
            for action in [
                Action::FitReference,
                Action::LoadReference,
                Action::ClearReference,
            ] {
                let (text, what) = match action {
                    Action::FitReference => ("Fit", "Scale and centre it to fit the canvas"),
                    Action::LoadReference => ("Replace…", "Use another picture"),
                    _ => ("Remove", "Take the reference away (Undo brings it back)"),
                };
                if ui.button(text).on_hover_text(tip(action, what)).clicked() {
                    self.reference_action(action);
                }
            }
        });
    }

    fn moving_reference_now(&self) -> bool {
        matches!(self.gesture, Some(Gesture::Reference { .. }))
    }

    /// Runs `set_reference` with whatever the preview changed, as one undo
    /// step, and drops the preview.
    pub(super) fn commit_reference(&mut self) {
        let (Some(new), Some(old)) = (self.reference_preview.take(), self.info.reference.clone())
        else {
            return;
        };
        let mut args = Map::new();
        let mut put = |name: &str, value: Value| {
            args.insert(name.into(), value);
        };
        if new.x != old.x {
            put("x", new.x.into());
        }
        if new.y != old.y {
            put("y", new.y.into());
        }
        if new.scale != old.scale {
            put("scale", new.scale.into());
        }
        if new.opacity != old.opacity {
            put("opacity", new.opacity.into());
        }
        if new.above != old.above {
            put("above", new.above.into());
        }
        if new.visible != old.visible {
            put("visible", new.visible.into());
        }
        if !args.is_empty() {
            // Shown until the next frame copies the document again.
            self.info.reference = Some(new);
            let _ = self.command("set_reference", Value::Object(args));
        }
    }

    /// Starts dragging the reference with the mouse from `pos`.
    pub(super) fn begin_reference_drag(&mut self, pos: Pos2) -> Option<Gesture> {
        let start = self.info.reference.as_ref().map(|r| (r.x, r.y))?;
        self.end_live();
        Some(Gesture::Reference { from: pos, start })
    }

    /// Follows the mouse while dragging the reference.
    pub(super) fn drag_reference(&mut self, pos: Pos2, from: Pos2, start: (i32, i32), ppp: f32) {
        let Some(mut r) = self.info.reference.clone() else {
            return;
        };
        let moved = (pos - from) * ppp / self.zoom as f32;
        r.x = start.0 + moved.x.round() as i32;
        r.y = start.1 + moved.y.round() as i32;
        self.reference_preview = Some(r);
    }

    /// Runs a reference menu item or shortcut; returns false for other
    /// actions.
    pub(super) fn reference_action(&mut self, action: Action) -> bool {
        let has = self.info.reference.is_some();
        match action {
            Action::LoadReference => self.requests.push(Request::LoadReference),
            Action::ToggleReference if has => {
                let visible = self.info.reference.as_ref().is_some_and(|r| r.visible);
                let _ = self.command("set_reference", json!({ "visible": !visible }));
            }
            Action::FitReference if has => {
                let _ = self.command("set_reference", json!({ "fit": true }));
            }
            Action::MoveReference if has => {
                self.moving_reference = !self.moving_reference;
                self.moving_axes &= !self.moving_reference;
            }
            Action::ClearReference if has => {
                self.moving_reference = false;
                let _ = self.command("clear_reference", json!({}));
            }
            Action::ToggleReference
            | Action::FitReference
            | Action::MoveReference
            | Action::ClearReference => {
                self.tell(("There is no reference; load one first".into(), false));
            }
            _ => return false,
        }
        true
    }
}

/// A tooltip with the action's key, if it has one.
fn tip(action: Action, what: &str) -> String {
    match keymap::shortcut(action) {
        Some(key) => format!("{what} ({key})"),
        None => what.to_owned(),
    }
}
