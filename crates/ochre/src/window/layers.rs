//! The layers panel: each layer with its visibility, thumbnail, name, solo
//! and mute; buttons to add, duplicate, delete and merge; and the current
//! layer's opacity and blend mode. Everything that changes the document
//! runs a registry command, except the opacity slider, which changes the
//! layer live while it is dragged and lands as one undo step.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, ColorImage, Rect, Sense, StrokeKind, TextureHandle, TextureOptions, UiBuilder,
    vec2,
};
use ochre_core::{Blend, render};
use serde_json::json;

use super::App;
use super::icons::{self, Icon};
use crate::keymap::{self, Action};
use crate::link::{self, Dirty};

/// Thumbnails are at most this many pixels on their longer side.
const THUMB: u32 = 32;
/// The thumbnail's box in the panel, in points.
const THUMB_BOX: f32 = 26.0;
const ROW: f32 = 32.0;
/// How far a group's layers are set in under its header.
const INDENT: f32 = 14.0;
/// A group header's height.
const GROUP_ROW: f32 = 26.0;

/// A row of the layers panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Group(usize),
    Layer(usize),
}
/// How often thumbnails follow the canvas while it changes.
const THUMB_EVERY: Duration = Duration::from_millis(150);

/// What a blend mode is called in the panel.
pub(super) fn blend_label(blend: Blend) -> &'static str {
    match blend {
        Blend::Normal => "Normal",
        Blend::Multiply => "Multiply",
        Blend::Screen => "Screen",
        Blend::Add => "Add",
        Blend::Darken => "Darken",
        Blend::Lighten => "Lighten",
        Blend::Difference => "Difference",
    }
}

/// An opacity of 0 to 255 as a percentage, and back.
pub(super) fn percent(opacity: u8) -> u32 {
    (opacity as u32 * 100 + 127) / 255
}

fn opacity(percent: u32) -> u8 {
    ((percent.min(100) * 255 + 50) / 100) as u8
}

/// The layers' thumbnails, redrawn now and then while the canvas changes.
#[derive(Default)]
pub(super) struct Thumbnails {
    textures: Vec<TextureHandle>,
    /// The document changed since they were drawn.
    stale: bool,
    drawn: Option<Instant>,
}

impl Thumbnails {
    pub(super) fn mark_stale(&mut self) {
        self.stale = true;
    }
}

impl App {
    /// How many thumbnails there are, for tests.
    #[cfg(test)]
    pub(super) fn thumbnails_drawn(&self) -> usize {
        self.thumbnails.textures.len()
    }

    /// Redraws the thumbnails if the document changed, at most every
    /// [`THUMB_EVERY`] while it keeps changing.
    pub(super) fn update_thumbnails(&mut self, ctx: &egui::Context) {
        let thumbs = &mut self.thumbnails;
        if !thumbs.stale {
            return;
        }
        let wait = thumbs
            .drawn
            .map_or(Duration::ZERO, |d| THUMB_EVERY.saturating_sub(d.elapsed()));
        if !wait.is_zero() && thumbs.textures.len() == self.info.layers.len() {
            ctx.request_repaint_after(wait);
            return;
        }
        let images: Vec<ColorImage> = {
            let state = link::lock(&self.shared);
            let doc = state.session.document();
            (0..doc.layers().len())
                .map(|i| {
                    let t = render::thumbnail(doc, i, THUMB);
                    ColorImage::from_rgba_unmultiplied(
                        [t.width as usize, t.height as usize],
                        &t.rgba,
                    )
                })
                .collect()
        };
        thumbs.textures.truncate(images.len());
        for (i, image) in images.into_iter().enumerate() {
            match thumbs.textures.get_mut(i) {
                Some(t) => t.set(image, TextureOptions::NEAREST),
                None => thumbs.textures.push(ctx.load_texture(
                    format!("layer-thumbnail-{i}"),
                    image,
                    TextureOptions::NEAREST,
                )),
            }
        }
        thumbs.stale = false;
        thumbs.drawn = Some(Instant::now());
    }

    pub(super) fn layers_panel(&mut self, ui: &mut egui::Ui) {
        let count = self.info.layers.len();
        let mut rows: Vec<(Row, Rect)> = Vec::with_capacity(count);
        let mut dropped = None;
        for row in self.panel_rows() {
            let rect = match row {
                Row::Group(g) => self.group_row(ui, g),
                Row::Layer(i) => self.layer_row(ui, i),
            };
            rows.push((row, rect));
        }
        // Dragging a row: a line shows where it would go, or a group's
        // header lights up to take it in.
        if let Some(from) = self.layer_drag {
            let pointer = ui.ctx().pointer_latest_pos();
            let target = pointer.and_then(|p| {
                rows.iter()
                    .min_by(|a, b| {
                        let d = |r: &Rect| (r.center().y - p.y).abs();
                        d(&a.1).total_cmp(&d(&b.1))
                    })
                    .copied()
            });
            let stroke = (2.0, ui.visuals().selection.stroke.color);
            match target {
                Some((Row::Layer(to), rect)) if to != from => {
                    let y = if to > from { rect.top() } else { rect.bottom() };
                    ui.painter().hline(rect.x_range(), y, stroke);
                }
                Some((Row::Group(g), rect)) if self.info.layers[from].group != Some(g as u16) => {
                    ui.painter()
                        .rect_stroke(rect.shrink(1.0), 3, stroke, StrokeKind::Inside);
                }
                _ => {}
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.layer_drag = None;
                dropped = target.map(|(row, _)| (from, row));
            }
        }
        match dropped {
            Some((from, Row::Layer(to))) if to != from => {
                let _ = self.command("move_layer", json!({ "layer": from, "to": to }));
            }
            Some((from, Row::Group(g))) if self.info.layers[from].group != Some(g as u16) => {
                let _ = self.command("set_layer", json!({ "layer": from, "group": g }));
            }
            _ => {}
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let current = self.info.current;
            // Delete takes away what is chosen: a group, or else the layer.
            let delete = if self.selected_group.is_some() {
                (Action::DeleteGroup, true)
            } else {
                (Action::DeleteLayer, count > 1)
            };
            for (action, enabled) in [
                (Action::AddLayer, true),
                (Action::DuplicateLayer, true),
                delete,
                (Action::MergeDown, current > 0),
                (Action::LayerUp, current + 1 < count),
                (Action::LayerDown, current > 0),
                (Action::AddGroup, true),
            ] {
                let tip = match keymap::shortcut(action) {
                    Some(keys) => format!("{} ({keys})", action.label()),
                    None => action.label().to_owned(),
                };
                let icon = match action {
                    Action::AddLayer => Icon::Add,
                    Action::DuplicateLayer => Icon::Duplicate,
                    Action::DeleteLayer | Action::DeleteGroup => Icon::Delete,
                    Action::LayerUp => Icon::Up,
                    Action::LayerDown => Icon::Down,
                    Action::AddGroup => Icon::Group,
                    _ => Icon::MergeDown,
                };
                // Named in full: "Duplicate" and "Delete" are also frame and
                // colour buttons.
                if icons::button(ui, icon, action.label(), &tip, enabled, false).clicked() {
                    self.act(action, None, &ui.ctx().clone());
                }
            }
        });
        self.layer_settings(ui);
    }

    /// The group Delete group takes away: the one chosen in the panel, or
    /// else the current layer's.
    pub(super) fn group_to_delete(&self) -> Option<usize> {
        self.selected_group.or_else(|| {
            let layer = self.info.layers.get(self.info.current)?;
            layer.group.map(usize::from)
        })
    }

    /// Deletes that group; its layers stay.
    pub(super) fn delete_group(&mut self) {
        if let Some(g) = self.group_to_delete()
            && self.command("delete_group", json!({ "group": g })).is_ok()
        {
            self.selected_group = None;
            self.renaming_group = None;
        }
    }

    /// One layer's row; returns where it is.
    fn layer_row(&mut self, ui: &mut egui::Ui, i: usize) -> Rect {
        let layer = &self.info.layers[i];
        let (name, visible, solo, mute) =
            (layer.name.clone(), layer.visible, layer.solo, layer.mute);
        let layer = &self.info.layers[i];
        let in_group = layer.group;
        // A hidden or muted group dims its layers' names too.
        let group_off = in_group
            .and_then(|g| self.info.groups.get(g as usize))
            .is_some_and(|g| !g.visible || g.mute);
        let width = ui.available_width();
        let (rect, row) = ui.allocate_exact_size(vec2(width, ROW), Sense::click_and_drag());
        let visuals = ui.visuals();
        // Paler than a pressed S or M, so those still show on this row.
        let fill = if i == self.info.current && self.selected_group.is_none() {
            visuals.selection.bg_fill.gamma_multiply(0.45)
        } else if row.hovered() || self.layer_drag == Some(i) {
            visuals.widgets.hovered.weak_bg_fill
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 3, fill);
        row.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Layer row {name}"))
        });

        let mut toggled = None;
        let mut renamed = None;
        let mut inner = rect.shrink2(vec2(4.0, 3.0));
        if in_group.is_some() {
            inner.min.x += INDENT;
        }
        ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal_centered(|ui| {
                let mut shown = visible;
                let eye = ui
                    .add(egui::Checkbox::without_text(&mut shown))
                    .on_hover_text("Visible: shown on the canvas and in exports");
                eye.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        true,
                        visible,
                        format!("{name} visible"),
                    )
                });
                if eye.changed() {
                    toggled = Some(("visible", shown));
                }

                let (thumb, _) = ui.allocate_exact_size(vec2(THUMB_BOX, THUMB_BOX), Sense::hover());
                self.paint_thumbnail(ui, thumb, i);

                // S and M at the right, the name filling the rest.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (key, on, what, tip) in [
                        (
                            "M",
                            mute,
                            "mute",
                            "Mute: hide for now, apart from visibility",
                        ),
                        (
                            "S",
                            solo,
                            "solo",
                            "Solo: while any layer is soloed, only soloed layers show",
                        ),
                    ] {
                        let button = ui
                            .add(egui::Button::selectable(on, key).small())
                            .on_hover_text(tip);
                        button.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::CheckBox,
                                true,
                                on,
                                format!("{name} {what}"),
                            )
                        });
                        if button.clicked() {
                            toggled = Some((what, !on));
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        match &mut self.renaming {
                            Some((r, text)) if *r == i => {
                                let edit = ui.add(
                                    egui::TextEdit::singleline(text)
                                        .desired_width(ui.available_width()),
                                );
                                edit.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::TextInput,
                                        true,
                                        "Layer name",
                                    )
                                });
                                if !edit.has_focus() && !edit.lost_focus() {
                                    edit.request_focus();
                                }
                                let keys = ui.input(|k| {
                                    (
                                        k.key_pressed(egui::Key::Enter),
                                        k.key_pressed(egui::Key::Escape),
                                    )
                                });
                                if keys.1 {
                                    renamed = Some(None);
                                } else if keys.0 || edit.lost_focus() {
                                    renamed = Some(Some(text.trim().to_owned()));
                                }
                            }
                            _ => {
                                // One line, cut short with "…" when narrow:
                                // the name, then opacity and blend if not
                                // the usual.
                                let l = &self.info.layers[i];
                                let style = ui.style();
                                let font = egui::TextStyle::Body.resolve(style);
                                let (strong, weak) =
                                    (style.visuals.text_color(), style.visuals.weak_text_color());
                                let mut job = egui::text::LayoutJob::default();
                                let format = |color| egui::TextFormat::simple(font.clone(), color);
                                job.append(
                                    &name,
                                    0.0,
                                    format(if !visible || mute || group_off {
                                        weak
                                    } else {
                                        strong
                                    }),
                                );
                                if l.opacity < 255 {
                                    job.append(
                                        &format!("{}%", percent(l.opacity)),
                                        8.0,
                                        format(weak),
                                    );
                                }
                                if l.blend != Blend::Normal {
                                    job.append(blend_label(l.blend), 8.0, format(weak));
                                }
                                ui.add(egui::Label::new(job).truncate().selectable(false));
                            }
                        }
                    });
                });
            });
        });

        // A quick third click (after selecting the row) also renames.
        if row.double_clicked() || row.triple_clicked() {
            self.renaming = Some((i, name.clone()));
        } else if row.clicked() {
            self.selected_group = None;
            if i != self.info.current {
                let _ = self.command("select_layer", json!({ "layer": i }));
            }
        }
        if row.drag_started() {
            self.layer_drag = Some(i);
        }
        if let Some((what, on)) = toggled {
            let mut args = json!({ "layer": i });
            args[what] = on.into();
            let _ = self.command("set_layer", args);
        }
        match renamed {
            Some(Some(new)) if !new.is_empty() && new != name => {
                self.renaming = None;
                let _ = self.command("set_layer", json!({ "layer": i, "name": new }));
            }
            Some(_) => self.renaming = None,
            None => {}
        }
        rect
    }

    /// The panel's rows, top first: each group's header above its layers
    /// (left out while the group is folded), groups with no layers at the
    /// top.
    pub(super) fn panel_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        let used: Vec<bool> = (0..self.info.groups.len())
            .map(|g| self.info.layers.iter().any(|l| l.group == Some(g as u16)))
            .collect();
        rows.extend(
            (0..self.info.groups.len())
                .filter(|&g| !used[g])
                .map(Row::Group),
        );
        let mut last = None;
        for i in (0..self.info.layers.len()).rev() {
            let group = self.info.layers[i].group;
            if let Some(g) = group
                && last != group
            {
                rows.push(Row::Group(g as usize));
            }
            last = group;
            let open = group
                .and_then(|g| self.info.groups.get(g as usize))
                .is_none_or(|g| g.open);
            if open {
                rows.push(Row::Layer(i));
            }
        }
        rows
    }

    /// A group's header: fold, visibility, name and opacity, solo and mute.
    fn group_row(&mut self, ui: &mut egui::Ui, g: usize) -> Rect {
        let Some(group) = self.info.groups.get(g) else {
            return Rect::NOTHING;
        };
        let (name, visible, open, solo, mute, opacity) = (
            group.name.clone(),
            group.visible,
            group.open,
            group.solo,
            group.mute,
            group.opacity,
        );
        let width = ui.available_width();
        let (rect, row) = ui.allocate_exact_size(vec2(width, GROUP_ROW), Sense::click());
        let visuals = ui.visuals();
        let fill = if self.selected_group == Some(g) {
            visuals.selection.bg_fill.gamma_multiply(0.45)
        } else if row.hovered() {
            visuals.widgets.hovered.weak_bg_fill
        } else {
            visuals.faint_bg_color
        };
        ui.painter().rect_filled(rect, 3, fill);
        row.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Group row {name}"))
        });
        let mut changed: Option<(&str, serde_json::Value)> = None;
        let mut renamed = None;
        ui.scope_builder(
            UiBuilder::new().max_rect(rect.shrink2(vec2(4.0, 2.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    let (fold, tip) = if open {
                        (Icon::Collapse, "Fold the group")
                    } else {
                        (Icon::Expand, "Unfold the group")
                    };
                    let what = format!("{name} {}", if open { "fold" } else { "unfold" });
                    if icons::sized_button(ui, fold, &what, tip, true, false, 18.0).clicked() {
                        changed = Some(("open", (!open).into()));
                    }
                    let mut shown = visible;
                    let eye = ui
                        .add(egui::Checkbox::without_text(&mut shown))
                        .on_hover_text("Visible: the group's layers show");
                    eye.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::Role::CheckBox,
                            true,
                            visible,
                            format!("{name} visible"),
                        )
                    });
                    if eye.changed() {
                        changed = Some(("visible", shown.into()));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        for (key, on, what, tip) in [
                            ("M", mute, "mute", "Mute the group's layers for now"),
                            (
                                "S",
                                solo,
                                "solo",
                                "Solo: while anything is soloed, only soloed layers and groups show",
                            ),
                        ] {
                            let button = ui
                                .add(egui::Button::selectable(on, key).small())
                                .on_hover_text(tip);
                            button.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::CheckBox,
                                    true,
                                    on,
                                    format!("{name} {what}"),
                                )
                            });
                            if button.clicked() {
                                changed = Some((what, (!on).into()));
                            }
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            match &mut self.renaming_group {
                                Some((r, text)) if *r == g => {
                                    let edit = ui.add(
                                        egui::TextEdit::singleline(text)
                                            .desired_width(ui.available_width()),
                                    );
                                    edit.widget_info(|| {
                                        egui::WidgetInfo::labeled(
                                            egui::Role::TextInput,
                                            true,
                                            "Group name",
                                        )
                                    });
                                    if !edit.has_focus() && !edit.lost_focus() {
                                        edit.request_focus();
                                    }
                                    let keys = ui.input(|k| {
                                        (
                                            k.key_pressed(egui::Key::Enter),
                                            k.key_pressed(egui::Key::Escape),
                                        )
                                    });
                                    if keys.1 {
                                        renamed = Some(None);
                                    } else if keys.0 || edit.lost_focus() {
                                        renamed = Some(Some(text.trim().to_owned()));
                                    }
                                }
                                _ => {
                                    let mut text = egui::RichText::new(&name).strong();
                                    if !visible || mute {
                                        text = text.weak();
                                    }
                                    ui.add(egui::Label::new(text).truncate().selectable(false));
                                    if opacity < 255 {
                                        ui.weak(format!("{}%", percent(opacity)));
                                    }
                                }
                            }
                        });
                    });
                });
            },
        );
        if row.double_clicked() {
            self.renaming_group = Some((g, name.clone()));
        } else if row.clicked() {
            self.selected_group = Some(g);
        }
        if let Some((what, value)) = changed {
            let mut args = json!({ "group": g });
            args[what] = value;
            let _ = self.command("set_group", args);
        }
        match renamed {
            Some(Some(new)) if !new.is_empty() && new != name => {
                self.renaming_group = None;
                let _ = self.command("set_group", json!({ "group": g, "name": new }));
            }
            Some(_) => self.renaming_group = None,
            None => {}
        }
        rect
    }

    fn paint_thumbnail(&self, ui: &egui::Ui, rect: Rect, i: usize) {
        let painter = ui.painter();
        let Some(texture) = self.thumbnails.textures.get(i) else {
            return;
        };
        let [w, h] = texture.resolution().map(|s| s as f32);
        let scale = (THUMB_BOX / w).min(THUMB_BOX / h);
        let shown = Rect::from_center_size(rect.center(), vec2(w, h) * scale);
        let cells = (shown.width() / 4.0).max(1.0);
        let uv = Rect::from_min_max(
            egui::Pos2::ZERO,
            egui::pos2(cells / 2.0, shown.height() / 4.0 / 2.0),
        );
        painter.image(self.checker.id(), shown, uv, Color32::WHITE);
        let full = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        painter.image(texture.id(), shown, full, Color32::WHITE);
        painter.rect_stroke(shown, 0, (1.0, Color32::from_gray(90)), StrokeKind::Outside);
    }

    /// The current layer's opacity and blend mode.
    fn layer_settings(&mut self, ui: &mut egui::Ui) {
        if let Some(g) = self.selected_group
            && let Some(group) = self.info.groups.get(g)
        {
            ui.add_space(4.0);
            let now = percent(group.opacity);
            let mut value = self.group_opacity.unwrap_or(now);
            let slider = ui.add(
                egui::Slider::new(&mut value, 0..=100)
                    .suffix("%")
                    .text("Group opacity"),
            );
            if slider.dragged() {
                self.group_opacity = Some(value);
            }
            // One undo step once the slider is let go (or set by a click or
            // typing).
            if (slider.drag_stopped() || (slider.changed() && !slider.dragged()))
                && opacity(value) != group.opacity
            {
                self.group_opacity = None;
                let _ = self.command(
                    "set_group",
                    json!({ "group": g, "opacity": opacity(value) }),
                );
            } else if slider.drag_stopped() {
                self.group_opacity = None;
            }
            ui.weak("Multiplies each layer's own opacity.");
            return;
        }
        let i = self.info.current;
        let Some(layer) = self.info.layers.get(i) else {
            return;
        };
        let (now, blend) = (layer.opacity, layer.blend);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut value = percent(now);
            let slider = ui.add(
                egui::Slider::new(&mut value, 0..=100)
                    .suffix("%")
                    .text("Opacity"),
            );
            if slider.changed() && opacity(value) != now {
                let mut props = {
                    let state = link::lock(&self.shared);
                    state.session.document().layers()[i].props.clone()
                };
                props.opacity = opacity(value);
                self.edit(|s| match s.adjust_layer(i, props) {
                    Ok(changed) if !changed.is_empty() => Dirty::All,
                    _ => Dirty::Nothing,
                });
            }
            // One undo step once the slider is let go (or set by a click or
            // typing).
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                self.end_live();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Blend");
            let mut chosen = blend;
            egui::ComboBox::from_id_salt("ochre-blend")
                .selected_text(blend_label(blend))
                .show_ui(ui, |ui| {
                    for b in Blend::ALL {
                        ui.selectable_value(&mut chosen, b, blend_label(b));
                    }
                })
                .response
                .on_hover_text("How this layer's colours mix with the layers below")
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Blend mode")
                });
            if chosen != blend {
                let _ = self.command("set_layer", json!({ "layer": i, "blend": chosen.name() }));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_round_trip() {
        for p in 0..=100 {
            assert_eq!(percent(opacity(p)), p);
        }
        assert_eq!(percent(255), 100);
        assert_eq!(percent(128), 50);
        assert_eq!(opacity(100), 255);
    }
}
