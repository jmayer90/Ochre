//! The palette panel and the Colour menu's windows: swatches in a grid,
//! with ramps joined; the colour editor; the question a colour in use asks
//! when deleted; and the palette swap preview. Everything that changes the
//! document runs a registry command. The editor and the swap preview only
//! change how the canvas is drawn until a command makes them real.

use eframe::egui::{
    self, Color32, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2, pos2, vec2,
};
use ochre_core::{PRESETS, Ramp, Rgba};
use serde_json::json;

use super::App;
use super::icons::{self, Icon};
use crate::keymap::Action;

const GAP: f32 = 2.0;
/// The editor's saturation and value square, and its bars, in points.
const SQUARE: f32 = 168.0;
const BAR: f32 = 14.0;

/// The colour editor, open on one palette colour.
#[derive(Clone, Debug)]
pub(super) struct Editor {
    pub index: u8,
    pub old: Rgba,
    /// Hue in degrees, saturation and value 0 to 1: kept as numbers so the
    /// hue survives dragging through grey.
    pub hue: f32,
    pub saturation: f32,
    pub value: f32,
    pub alpha: u8,
    pub hex: String,
}

impl Editor {
    fn new(index: u8, old: Rgba) -> Self {
        let (hue, saturation, value) = old.hsv();
        Self {
            index,
            old,
            hue,
            saturation,
            value,
            alpha: old.a,
            hex: old.to_hex(),
        }
    }

    pub fn color(&self) -> Rgba {
        Rgba::from_hsv(self.hue, self.saturation, self.value, self.alpha)
    }

    /// Takes a colour typed as numbers or hex, keeping the hue of greys.
    fn set(&mut self, c: Rgba) {
        let (h, s, v) = c.hsv();
        if s > 0.0 && v > 0.0 {
            self.hue = h;
        }
        if v > 0.0 {
            self.saturation = s;
        }
        self.value = v;
        self.alpha = c.a;
    }
}

/// Deleting a colour pixels use: which colour they become.
#[derive(Clone, Debug)]
pub(super) struct DeleteAsk {
    pub index: u8,
    pub used: u64,
    pub into: u8,
}

/// A palette shown in place of the document's, from a file.
#[derive(Clone, Debug)]
pub(super) struct Swap {
    pub colors: Vec<Rgba>,
    pub name: String,
}

fn color32(c: Rgba) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

/// A preset's name as the menu shows it.
pub(super) fn preset_label(name: &str) -> &'static str {
    match name {
        "starter" => "Starter (16 colours)",
        "black_and_white" => "Black and white (3)",
        "greys_4" => "4 greys (5)",
        "greys_16" => "16 greys (17)",
        "ramps_48" => "Ramps (48 colours)",
        _ => "Other",
    }
}

impl App {
    /// The colours the canvas shows in place of the palette's, if any: the
    /// colour being edited, or a palette swap preview.
    pub(super) fn preview_colors(&self) -> Option<Vec<Rgba>> {
        if let Some(e) = &self.editor {
            let mut colors = self.info.colors.clone();
            *colors.get_mut(e.index as usize)? = e.color();
            return Some(colors);
        }
        self.swap.as_ref().map(|s| s.colors.clone())
    }

    /// Closes what no longer fits a palette that changed under it.
    pub(super) fn check_palette_windows(&mut self) {
        let len = self.info.colors.len();
        // The editor stays with its colour when the palette is reordered,
        // and closes when that colour is no longer there.
        if let Some(e) = &mut self.editor {
            let was = usize::from(e.index);
            let now = (0..len)
                .filter(|&i| self.info.colors[i] == e.old)
                .min_by_key(|i| i.abs_diff(was));
            match now {
                Some(i) => e.index = i as u8,
                None => {
                    self.editor = None;
                    self.tell((
                        "Colour editor closed: its colour was changed or removed".into(),
                        false,
                    ));
                }
            }
        }
        if self
            .delete_ask
            .as_ref()
            .is_some_and(|d| d.index as usize >= len)
        {
            self.delete_ask = None;
        }
        if self.swap.as_ref().is_some_and(|s| s.colors.len() != len) {
            self.swap = None;
            self.tell((
                "Palette swap preview stopped: the palette changed size".into(),
                false,
            ));
        }
        self.primary = self.primary.min(len as u8 - 1);
        self.secondary = self.secondary.min(len as u8 - 1);
    }

    pub(super) fn palette_panel(&mut self, ui: &mut egui::Ui) {
        let swatch = self.prefs.swatch as f32;
        let count = self.info.palette.len();
        let mut rects: Vec<Rect> = Vec::with_capacity(count);
        let mut picked = None;
        let mut edit = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for i in 0..count {
                let index = i as u8;
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::splat(swatch), Sense::click_and_drag());
                rects.push(rect);
                self.swatch(ui, rect, index);
                let name = self.color_name(index);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        format!("Palette colour {name}"),
                    )
                });
                let ramp = self
                    .info
                    .ramps
                    .iter()
                    .find(|r| r.contains(index))
                    .map_or(String::new(), |r| {
                        format!("\nIn the ramp {} to {}.", r.start, r.end)
                    });
                let response = response.on_hover_text(format!(
                    "{name}{ramp}\nLeft-click: primary colour. Right-click: secondary colour.\n\
                     Double-click: edit. Drag: move it in the palette."
                ));
                if response.double_clicked() {
                    edit = Some(index);
                } else if response.clicked() {
                    picked = Some((index, true));
                } else if response.secondary_clicked() {
                    picked = Some((index, false));
                }
                if response.drag_started() {
                    self.palette_drag = Some(index);
                }
            }
        });
        self.paint_ramps(ui, &rects);
        self.paint_marks(ui, &rects);

        // Dragging a colour: a line shows where it would go.
        if let Some(from) = self.palette_drag {
            let pointer = ui.ctx().pointer_latest_pos();
            let target = pointer.and_then(|p| {
                rects
                    .iter()
                    .position(|r| r.expand(GAP / 2.0).contains(p))
                    .map(|i| i as u8)
            });
            if let Some(to) = target
                && to != from
            {
                let r = rects[to as usize];
                let x = if to > from {
                    r.right() + 1.0
                } else {
                    r.left() - 1.0
                };
                ui.painter()
                    .vline(x, r.y_range(), (2.0, ui.visuals().selection.stroke.color));
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.palette_drag = None;
                if let Some(to) = target
                    && to != from
                {
                    let moved = self.command("move_color", json!({ "from": from, "to": to }));
                    if moved.is_ok() {
                        self.follow_move(from, to);
                    }
                }
            }
        }
        match picked {
            Some((index, true)) => self.primary = index,
            Some((index, false)) => self.secondary = index,
            None => {}
        }
        if let Some(index) = edit {
            self.primary = index;
            self.open_editor(index);
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            let in_ramp = self.ramp_of(self.primary).is_some();
            let buttons = [
                (
                    Action::AddColor,
                    "Add",
                    count < 256,
                    "Add a copy of the primary colour after it",
                ),
                (Action::EditColor, "Edit", true, "Edit the primary colour"),
                (
                    Action::AddGradient,
                    "Gradient",
                    count < 256 && self.primary != self.secondary,
                    "Add colours stepping from the primary to the secondary, as a ramp",
                ),
                (
                    Action::DeleteColor,
                    "Delete",
                    count > 1,
                    "Delete the primary colour; the picture stays as it is",
                ),
                if in_ramp {
                    (
                        Action::UnmarkRamp,
                        "Unramp",
                        true,
                        "Unmark the ramp the primary colour is in",
                    )
                } else {
                    (
                        Action::MarkRamp,
                        "Ramp",
                        self.primary != self.secondary,
                        "Mark the colours from the primary to the secondary as a ramp, dark to light, for the pen's shade mode",
                    )
                },
            ];
            for (action, _text, enabled, tip) in buttons {
                let icon = match action {
                    Action::AddColor => Icon::Add,
                    Action::EditColor => Icon::Edit,
                    Action::DeleteColor => Icon::Delete,
                    Action::AddGradient => Icon::Gradient,
                    _ => Icon::Ramp,
                };
                // Named in full: "Edit" and "Delete" are also a menu and a
                // layer button.
                if icons::button(ui, icon, action.label(), tip, enabled, false).clicked() {
                    self.act(action, None, &ui.ctx().clone());
                }
            }
        });
        if let Some(swap) = &self.swap {
            ui.add_space(4.0);
            let name = swap.name.clone();
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, format!("Previewing {name}"));
                if ui
                    .small_button("Stop")
                    .on_hover_text("Show the document's own palette again")
                    .clicked()
                {
                    self.swap = None;
                }
                if ui
                    .small_button("Apply")
                    .on_hover_text("Make these the document's colours (one undo step)")
                    .clicked()
                {
                    self.apply_swap();
                }
            });
        }
    }

    /// Ramps show as one strip: the gaps between their swatches filled and
    /// a line beneath.
    fn paint_ramps(&self, ui: &egui::Ui, rects: &[Rect]) {
        let painter = ui.painter();
        let line = ui.visuals().strong_text_color();
        for r in &self.info.ramps {
            for i in r.start..r.end {
                let (a, b) = (rects.get(i as usize), rects.get(i as usize + 1));
                if let (Some(a), Some(b)) = (a, b)
                    && (a.top() - b.top()).abs() < 0.5
                {
                    let gap =
                        Rect::from_min_max(pos2(a.right(), a.top()), pos2(b.left(), a.bottom()));
                    painter.rect_filled(gap, 0, Color32::from_gray(30));
                }
            }
            for i in r.start..=r.end {
                if let Some(a) = rects.get(i as usize) {
                    let right = match rects.get(i as usize + 1) {
                        Some(b) if i < r.end && (a.top() - b.top()).abs() < 0.5 => b.left(),
                        _ => a.right(),
                    };
                    painter.hline(a.left()..=right, a.bottom() + 1.0, (1.5, line));
                }
            }
        }
    }

    /// The primary colour framed, the secondary marked in its corner.
    fn paint_marks(&self, ui: &egui::Ui, rects: &[Rect]) {
        let painter = ui.painter();
        if let Some(&rect) = rects.get(self.primary as usize) {
            painter.rect_stroke(rect, 0, (2.0, Color32::WHITE), StrokeKind::Inside);
        }
        if let Some(&rect) = rects.get(self.secondary as usize) {
            let corner = Rect::from_min_size(rect.max - vec2(7.0, 7.0), vec2(7.0, 7.0));
            painter.rect_filled(corner, 0, Color32::BLACK);
            painter.rect_stroke(corner, 0, (1.0, Color32::WHITE), StrokeKind::Inside);
        }
    }

    fn ramp_of(&self, index: u8) -> Option<Ramp> {
        self.info.ramps.iter().copied().find(|r| r.contains(index))
    }

    /// The primary and secondary colours follow a colour that moved.
    fn follow_move(&mut self, from: u8, to: u8) {
        let follow = |i: u8| {
            if i == from {
                to
            } else if from < to && (from + 1..=to).contains(&i) {
                i - 1
            } else if to < from && (to..from).contains(&i) {
                i + 1
            } else {
                i
            }
        };
        self.primary = follow(self.primary);
        self.secondary = follow(self.secondary);
    }

    pub(super) fn open_editor(&mut self, index: u8) {
        if let Some(&c) = self.info.colors.get(index as usize) {
            self.delete_ask = None;
            self.editor = Some(Editor::new(index, c));
        }
    }

    /// Runs a Colour menu item, or a palette button. Returns whether the
    /// action was one of these.
    pub(super) fn palette_action(&mut self, action: Action) -> bool {
        let (primary, secondary) = (self.primary, self.secondary);
        match action {
            Action::EditColor => self.open_editor(primary),
            Action::AddColor => {
                let Some(c) = self.info.colors.get(primary as usize) else {
                    return true;
                };
                let at = primary as usize + 1;
                let added = self.command("add_color", json!({ "hex": c.to_hex(), "at": at }));
                if added.is_ok() {
                    if self.secondary as usize >= at {
                        self.secondary += 1;
                    }
                    self.primary = at as u8;
                }
            }
            Action::DeleteColor => {
                let used =
                    crate::link::lock(&self.shared).session.document().usage()[primary as usize];
                if used == 0 {
                    self.delete_color(primary, None);
                } else {
                    let into = if secondary != primary {
                        secondary
                    } else if primary > 0 {
                        0
                    } else {
                        1
                    };
                    self.editor = None;
                    self.delete_ask = Some(DeleteAsk {
                        index: primary,
                        used,
                        into,
                    });
                }
            }
            Action::AddGradient => {
                if primary == secondary {
                    self.tell((
                        "A gradient goes from the primary colour to a different secondary".into(),
                        true,
                    ));
                } else {
                    let (steps, hue_shift) = self.last_gradient;
                    self.form = Some(super::Form::Gradient { steps, hue_shift });
                }
            }
            Action::MarkRamp => {
                let _ = self.command("set_ramp", json!({ "from": primary, "to": secondary }));
            }
            Action::UnmarkRamp => {
                let _ = self.command(
                    "set_ramp",
                    json!({ "from": primary, "to": primary, "ramp": false }),
                );
            }
            Action::ReplaceColor => {
                let _ = self.command("replace_color", json!({ "from": primary, "to": secondary }));
            }
            Action::SortByHue | Action::SortByLightness => {
                let by = if action == Action::SortByHue {
                    "hue"
                } else {
                    "lightness"
                };
                self.keep_colors_through(|app| app.command("sort_palette", json!({ "by": by })));
            }
            Action::MergeDuplicateColors => {
                self.keep_colors_through(|app| app.command("merge_duplicate_colors", json!({})));
            }
            Action::ImportPalette => self.requests.push(super::menus::Request::ImportPalette),
            Action::ExportPalette => self.requests.push(super::menus::Request::ExportPalette),
            Action::PreviewSwap => self.requests.push(super::menus::Request::PreviewSwap),
            Action::StopSwap => self.swap = None,
            _ => return false,
        }
        true
    }

    /// Runs a command that may renumber colours, keeping the primary and
    /// secondary on the same colours (found again by value).
    pub(super) fn keep_colors_through(
        &mut self,
        run: impl FnOnce(&mut Self) -> Result<ochre_core::Outcome, String>,
    ) {
        let get = |app: &Self, i: u8| app.info.colors.get(i as usize).copied();
        let (p, s) = (get(self, self.primary), get(self, self.secondary));
        if run(self).is_err() {
            return;
        }
        let colors: Vec<Rgba> = {
            let state = crate::link::lock(&self.shared);
            state.session.document().palette().colors().to_vec()
        };
        let find = |c: Option<Rgba>, old: u8| {
            c.and_then(|c| colors.iter().position(|&d| d == c))
                .map_or(old, |i| i as u8)
        };
        self.primary = find(p, self.primary);
        self.secondary = find(s, self.secondary);
    }

    fn delete_color(&mut self, index: u8, into: Option<u8>) {
        let mut args = json!({ "index": index });
        if let Some(into) = into {
            args["replace_with"] = into.into();
        }
        if self.command("delete_color", args).is_ok() {
            let after = |i: u8| if i > index { i - 1 } else { i };
            self.primary = after(self.primary);
            self.secondary = after(self.secondary);
        }
    }

    /// Loads a preset from the Colour menu: pixels take its nearest colours.
    pub(super) fn load_preset(&mut self, name: &str) {
        let _ = self.command("set_palette", json!({ "preset": name, "remap": true }));
    }

    pub(super) fn preset_items(&mut self, ui: &mut egui::Ui) {
        for name in PRESETS {
            if ui
                .button(preset_label(name))
                .on_hover_text("Use this palette; each pixel takes its nearest colour")
                .clicked()
            {
                self.load_preset(name);
                ui.close();
            }
        }
    }

    /// Shows the canvas under a palette file's colours, if it has as many
    /// as the document's palette.
    pub(super) fn preview_swap(&mut self, path: &std::path::Path) {
        let len = self.info.colors.len();
        match ochre_core::palette_file::read(path) {
            Ok(colors) if colors.len() == len => {
                let name = path
                    .file_name()
                    .map_or("a palette".into(), |n| n.to_string_lossy().into_owned());
                self.tell((format!("Previewing the palette {name}"), true));
                self.swap = Some(Swap { colors, name });
            }
            Ok(colors) => {
                self.tell((
                    format!(
                        "That palette has {} colours; a swap needs {len}, as many as this one",
                        colors.len()
                    ),
                    false,
                ));
            }
            Err(e) => self.tell((e.to_string(), false)),
        }
    }

    fn apply_swap(&mut self) {
        let Some(swap) = self.swap.take() else { return };
        let hex: Vec<String> = swap.colors.iter().map(|c| c.to_hex()).collect();
        let _ = self.command("set_palette", json!({ "colors": hex }));
    }

    /// The colour editor and the delete question, when open.
    pub(super) fn palette_windows(&mut self, ctx: &egui::Context) {
        let swatch = self.prefs.swatch as f32;
        if let Some(mut editor) = self.editor.take() {
            let mut done = None;
            egui::Window::new(format!("Colour {}", editor.index))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| done = editor_ui(ui, &mut editor, &self.checker));
            match done {
                Some(true) => {
                    let new = editor.color();
                    if new != editor.old {
                        let _ = self.command(
                            "set_color",
                            json!({ "index": editor.index, "hex": new.to_hex() }),
                        );
                    }
                }
                Some(false) => {}
                None => self.editor = Some(editor),
            }
        }
        if let Some(mut ask) = self.delete_ask.take() {
            let mut done = None;
            let colors = self.info.colors.clone();
            egui::Window::new("Delete colour")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "Colour {} is used by {} pixels. Choose the colour they become:",
                        ask.index, ask.used
                    ));
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
                        for (i, &c) in colors.iter().enumerate() {
                            let i = i as u8;
                            let (rect, response) =
                                ui.allocate_exact_size(Vec2::splat(swatch), Sense::click());
                            paint_color(ui, rect, c, &self.checker);
                            if i == ask.index {
                                ui.painter().line_segment(
                                    [rect.left_bottom(), rect.right_top()],
                                    (2.0, Color32::RED),
                                );
                            }
                            if i == ask.into {
                                ui.painter().rect_stroke(
                                    rect,
                                    0,
                                    (2.0, Color32::WHITE),
                                    StrokeKind::Inside,
                                );
                            }
                            let label = format!("Replacement colour {i} {}", c.to_hex());
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::Role::RadioButton,
                                    i != ask.index,
                                    i == ask.into,
                                    label.clone(),
                                )
                            });
                            if response.clicked() && i != ask.index {
                                ask.into = i;
                            }
                        }
                    });
                    ui.add_space(8.0);
                    let keys = ui.input(|k| {
                        (
                            k.key_pressed(egui::Key::Enter),
                            k.key_pressed(egui::Key::Escape),
                        )
                    });
                    ui.horizontal(|ui| {
                        let delete = ui.button("Delete").on_hover_text("Enter");
                        delete.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, "Confirm delete")
                        });
                        if delete.clicked() || keys.0 {
                            done = Some(true);
                        }
                        if ui.button("Cancel").on_hover_text("Esc").clicked() || keys.1 {
                            done = Some(false);
                        }
                    });
                });
            match done {
                Some(true) => self.delete_color(ask.index, Some(ask.into)),
                Some(false) => {}
                None => self.delete_ask = Some(ask),
            }
        }
    }
}

/// A colour over a checkerboard where it is see-through.
fn paint_color(ui: &egui::Ui, rect: Rect, c: Rgba, checker: &egui::TextureHandle) {
    let painter = ui.painter();
    if c.a < 255 {
        let cells = (rect.width() / 6.0).max(1.0);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(cells / 2.0, cells / 2.0));
        painter.image(checker.id(), rect, uv, Color32::WHITE);
    }
    painter.rect_filled(rect, 0, color32(c));
    painter.rect_stroke(rect, 0, (1.0, Color32::from_gray(30)), StrokeKind::Inside);
}

/// The editor's contents. Returns `Some(true)` for OK, `Some(false)` for
/// Cancel, `None` while still editing.
fn editor_ui(ui: &mut egui::Ui, e: &mut Editor, checker: &egui::TextureHandle) -> Option<bool> {
    ui.horizontal(|ui| {
        sv_square(ui, e);
        hue_bar(ui, e);
    });
    alpha_bar(ui, e, checker);
    ui.add_space(6.0);

    let mut typed = None;
    let c = e.color();
    egui::Grid::new("ochre-colour-numbers")
        .num_columns(4)
        .spacing(vec2(8.0, 4.0))
        .show(ui, |ui| {
            let mut rgba = [c.r, c.g, c.b, c.a];
            let mut changed = false;
            for (k, (short, long)) in [("R", "Red"), ("G", "Green"), ("B", "Blue"), ("A", "Alpha")]
                .into_iter()
                .enumerate()
            {
                changed |= number(ui, short, long, &mut rgba[k], 0..=255);
            }
            if changed {
                typed = Some(Rgba::new(rgba[0], rgba[1], rgba[2], rgba[3]));
            }
            ui.end_row();
            let mut h = e.hue.round() as u16 % 360;
            let mut s = (e.saturation * 100.0).round() as u16;
            let mut v = (e.value * 100.0).round() as u16;
            let mut hsv = false;
            hsv |= number(ui, "H", "Hue", &mut h, 0..=359);
            hsv |= number(ui, "S", "Saturation", &mut s, 0..=100);
            hsv |= number(ui, "V", "Value", &mut v, 0..=100);
            if hsv {
                e.hue = h as f32;
                e.saturation = s as f32 / 100.0;
                e.value = v as f32 / 100.0;
            }
            ui.end_row();
        });
    if let Some(c) = typed {
        e.set(c);
    }

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Hex");
        let field = ui.add(egui::TextEdit::singleline(&mut e.hex).desired_width(90.0));
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Hex"));
        if field.changed()
            && let Ok(c) = Rgba::parse_hex(e.hex.trim())
        {
            e.set(c);
        }
        if !field.has_focus() {
            e.hex = e.color().to_hex();
        }
    });

    // Old and new side by side.
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(vec2(SQUARE + BAR + 8.0, 28.0), Sense::hover());
    let half = rect.width() / 2.0;
    let old = Rect::from_min_size(rect.min, vec2(half, rect.height()));
    let new = Rect::from_min_size(rect.min + vec2(half, 0.0), vec2(half, rect.height()));
    paint_color(ui, old, e.old, checker);
    paint_color(ui, new, e.color(), checker);
    ui.horizontal(|ui| {
        ui.weak(format!("Old {}", e.old.to_hex()));
        ui.add_space(half - 70.0);
        ui.weak(format!("New {}", e.color().to_hex()));
    });

    ui.add_space(8.0);
    let editing_hex = ui.memory(|m| m.focused().is_some());
    let keys = ui.input(|k| {
        (
            k.key_pressed(egui::Key::Enter),
            k.key_pressed(egui::Key::Escape),
        )
    });
    let mut done = None;
    ui.horizontal(|ui| {
        if ui
            .button("OK")
            .on_hover_text("Enter: keep the new colour")
            .clicked()
            || (keys.0 && !editing_hex)
        {
            done = Some(true);
        }
        if ui
            .button("Cancel")
            .on_hover_text("Esc: keep the old colour")
            .clicked()
            || keys.1
        {
            done = Some(false);
        }
    });
    done
}

/// A labelled number field with an accessible name.
fn number(
    ui: &mut egui::Ui,
    short: &str,
    long: &str,
    value: &mut impl egui::emath::Numeric,
    range: std::ops::RangeInclusive<u16>,
) -> bool {
    ui.horizontal(|ui| {
        ui.label(short);
        let field = ui.add(
            egui::DragValue::new(value)
                .range(*range.start() as f64..=*range.end() as f64)
                .speed(1.0),
        );
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, long));
        field.changed()
    })
    .inner
}

/// Saturation across, value up, at the editor's hue.
fn sv_square(ui: &mut egui::Ui, e: &mut Editor) {
    let (rect, response) = ui.allocate_exact_size(vec2(SQUARE, SQUARE), Sense::click_and_drag());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Slider, true, "Saturation and value")
    });
    if let Some(p) = response.interact_pointer_pos() {
        e.saturation = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        e.value = 1.0 - ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
    }
    const N: usize = 16;
    let mut mesh = Mesh::default();
    for row in 0..=N {
        for col in 0..=N {
            let (s, v) = (col as f32 / N as f32, 1.0 - row as f32 / N as f32);
            let at = pos2(
                rect.left() + s * rect.width(),
                rect.top() + (1.0 - v) * rect.height(),
            );
            mesh.colored_vertex(at, color32(Rgba::from_hsv(e.hue, s, v, 255)));
        }
    }
    for row in 0..N as u32 {
        for col in 0..N as u32 {
            let i = row * (N as u32 + 1) + col;
            let w = N as u32 + 1;
            mesh.add_triangle(i, i + 1, i + w);
            mesh.add_triangle(i + 1, i + w + 1, i + w);
        }
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(mesh));
    let at = pos2(
        rect.left() + e.saturation * rect.width(),
        rect.top() + (1.0 - e.value) * rect.height(),
    );
    painter.circle_stroke(at, 5.0, Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(at, 6.5, Stroke::new(1.0, Color32::BLACK));
}

/// Hue, top to bottom.
fn hue_bar(ui: &mut egui::Ui, e: &mut Editor) {
    let (rect, response) = ui.allocate_exact_size(vec2(BAR, SQUARE), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Hue"));
    if let Some(p) = response.interact_pointer_pos() {
        e.hue = ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0) * 359.0;
    }
    const N: usize = 36;
    let mut mesh = Mesh::default();
    for k in 0..=N {
        let t = k as f32 / N as f32;
        let y = rect.top() + t * rect.height();
        let c = color32(Rgba::from_hsv(t * 360.0, 1.0, 1.0, 255));
        mesh.colored_vertex(pos2(rect.left(), y), c);
        mesh.colored_vertex(pos2(rect.right(), y), c);
    }
    for k in 0..N as u32 {
        let i = 2 * k;
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(mesh));
    let y = rect.top() + e.hue / 360.0 * rect.height();
    let mark = Rect::from_min_max(
        pos2(rect.left() - 2.0, y - 2.0),
        pos2(rect.right() + 2.0, y + 2.0),
    );
    painter.rect_stroke(mark, 1, (1.5, Color32::WHITE), StrokeKind::Middle);
}

/// Alpha, left to right, over a checkerboard.
fn alpha_bar(ui: &mut egui::Ui, e: &mut Editor, checker: &egui::TextureHandle) {
    let (rect, response) = ui.allocate_exact_size(
        vec2(SQUARE + BAR + ui.spacing().item_spacing.x, BAR),
        Sense::click_and_drag(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Alpha"));
    if let Some(p) = response.interact_pointer_pos() {
        e.alpha = (((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    let painter = ui.painter();
    let cells = rect.width() / 6.0;
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(cells / 2.0, rect.height() / 12.0));
    painter.image(checker.id(), rect, uv, Color32::WHITE);
    let solid = Rgba {
        a: 255,
        ..e.color()
    };
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.left_bottom(), Color32::TRANSPARENT);
    mesh.colored_vertex(rect.right_top(), color32(solid));
    mesh.colored_vertex(rect.right_bottom(), color32(solid));
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
    let x = rect.left() + e.alpha as f32 / 255.0 * rect.width();
    let mark = Rect::from_min_max(
        pos2(x - 2.0, rect.top() - 2.0),
        pos2(x + 2.0, rect.bottom() + 2.0),
    );
    painter.rect_stroke(mark, 1, (1.5, Color32::WHITE), StrokeKind::Middle);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_keeps_the_hue_of_greys() {
        let mut e = Editor::new(1, Rgba::opaque(200, 56, 44));
        let hue = e.hue;
        e.set(Rgba::opaque(128, 128, 128));
        assert_eq!(e.hue, hue, "grey has no hue of its own");
        assert_eq!(e.color(), Rgba::opaque(128, 128, 128));
        e.set(Rgba::new(0, 0, 0, 10));
        assert_eq!((e.hue, e.alpha), (hue, 10));
        assert_eq!(e.color(), Rgba::new(0, 0, 0, 10));
    }
}
