//! The side panel's sections that report rather than edit (preview, info,
//! history), the fading notices, the Settings window, autosave and the
//! offer to restore a recovery copy.

use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Id, Pos2, Rect, Sense, StrokeKind, pos2, vec2};
use ochre_core::Session;
use serde_json::json;

use super::{App, FAILED};
use crate::keymap::{self, Action, Keymap};
use crate::link::{self, Dirty};
use crate::prefs::{MAX_AUTOSAVE_MINUTES, MAX_PREVIEW_ZOOM, MIN_BRUSH_LIMIT, SWATCH_SIZES};
use crate::recovery::Recovery;
use crate::tools::Tool;
use ochre_core::shapes::MAX_BRUSH;

/// How long a notice shows, in seconds, before it fades.
const NOTICE_SECONDS: f64 = 2.5;
/// Failures stay longer: there is more to read and it matters more.
const ERROR_SECONDS: f64 = 6.0;
/// How long the fade takes, in seconds.
const FADE_SECONDS: f64 = 0.4;
/// The preview is never taller than this when fitting, in points.
const PREVIEW_HEIGHT: f32 = 128.0;
/// The history list's height before it scrolls, in points.
const HISTORY_HEIGHT: f32 = 180.0;

impl App {
    /// Shows a notice: what the last action did, or why it failed.
    pub(super) fn tell(&mut self, notice: (String, bool)) {
        self.notice = Some(notice);
        self.notice_at = None;
    }

    /// The whole picture at its own zoom, with the part the canvas shows
    /// outlined. Clicking or dragging in it moves the canvas's view there.
    pub(super) fn preview_panel(&mut self, ui: &mut egui::Ui) {
        let [w, h] = self.size.map(|s| s as f32);
        if w == 0.0 {
            return;
        }
        let ppp = ui.ctx().pixels_per_point();
        ui.horizontal(|ui| {
            ui.label("Zoom");
            let name = |z: u32| match z {
                0 => "Fit".to_owned(),
                z => format!("{z}×"),
            };
            egui::ComboBox::from_id_salt("ochre-preview-zoom")
                .selected_text(name(self.prefs.preview_zoom))
                .show_ui(ui, |ui| {
                    for z in 0..=MAX_PREVIEW_ZOOM {
                        ui.selectable_value(&mut self.prefs.preview_zoom, z, name(z));
                    }
                })
                .response
                .on_hover_text("The preview's own zoom; Fit shows the whole picture.")
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Preview zoom")
                });
            if self.tiled() {
                ui.checkbox(&mut self.prefs.seamless, "Seamless 3×3")
                    .on_hover_text(
                        "Show the tile under the pointer nine times, to check that its edges meet.",
                    );
            }
        });
        let room = ui.available_width().max(16.0);
        // Points per canvas pixel: whole screen pixels where they fit.
        let scale = match self.prefs.preview_zoom {
            0 => {
                let fit = (room / w).min(PREVIEW_HEIGHT / h);
                if fit * ppp >= 1.0 {
                    (fit * ppp).floor() / ppp
                } else {
                    fit
                }
            }
            z => z as f32 / ppp,
        };
        let size = vec2(w, h) * scale;
        egui::ScrollArea::both()
            .id_salt("ochre-preview")
            .max_height(PREVIEW_HEIGHT.max(size.y.min(400.0)))
            .scroll_source(
                egui::scroll_area::ScrollSource::MOUSE_WHEEL
                    | egui::scroll_area::ScrollSource::SCROLL_BAR,
            )
            .show(ui, |ui| {
                let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                let painter = ui.painter_at(rect);
                let cells = (size / 8.0).max(vec2(1.0, 1.0));
                let uv = Rect::from_min_max(Pos2::ZERO, pos2(cells.x / 2.0, cells.y / 2.0));
                painter.image(self.checker.id(), rect, uv, Color32::WHITE);
                if let Some(texture) = &self.canvas {
                    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
                    painter.image(texture.id(), rect, uv, Color32::WHITE);
                }
                // The part of the picture the canvas shows.
                let main = self.zoom as f32 / ppp;
                let seen = self.canvas_rect.intersect(self.view_rect);
                if seen.is_positive() && seen != self.canvas_rect {
                    let to_preview = |p: Pos2| rect.min + (p - self.canvas_rect.min) / main * scale;
                    let outline = Rect::from_min_max(to_preview(seen.min), to_preview(seen.max));
                    painter.rect_stroke(
                        outline,
                        0,
                        (1.5, ui.visuals().selection.stroke.color),
                        StrokeKind::Inside,
                    );
                }
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Image, true, "Preview picture")
                });
                let response = response.on_hover_text(
                    "The whole picture. Click or drag to move the canvas's view there.",
                );
                if (response.clicked() || response.dragged())
                    && let Some(p) = response.interact_pointer_pos()
                    && self.view_rect.is_positive()
                {
                    let pixel = (p - rect.min) / scale;
                    self.offset = self.view_rect.size() / 2.0 - pixel * main;
                }
            });
        if self.tiled() && self.prefs.seamless {
            self.seamless_preview(ui);
        }
    }

    /// Size, zoom, the pixel under the pointer and the selection.
    pub(super) fn info_panel(&mut self, ui: &mut egui::Ui) {
        let [w, h] = self.size;
        egui::Grid::new("ochre-info")
            .num_columns(2)
            .spacing(vec2(12.0, 2.0))
            .show(ui, |ui| {
                ui.label("Size");
                ui.label(format!("{w} × {h} pixels"));
                ui.end_row();
                ui.label("Zoom");
                ui.label(format!("{}×", self.zoom));
                ui.end_row();
                ui.label("Cursor");
                match &self.hover {
                    Some(hover) => ui.label(format!("x {}, y {}", hover.x, hover.y)),
                    None => ui.weak("off the canvas"),
                };
                ui.end_row();
                ui.label("Pixel colour");
                match self.hover.as_ref().and_then(|h| h.index) {
                    Some(index) => {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            self.swatch(ui, rect, index);
                            ui.label(self.color_name(index));
                        })
                        .response
                        .on_hover_text("The colour under the pointer, on the current layer.");
                    }
                    None => {
                        ui.weak("none");
                    }
                }
                ui.end_row();
                if self.tiled() {
                    let (slot, tile) = self
                        .slot_words()
                        .unwrap_or_else(|| ("off the canvas".into(), "none".into()));
                    ui.label("Slot");
                    ui.label(slot);
                    ui.end_row();
                    ui.label("In the tile");
                    match self.in_tile_words() {
                        Some(at) => ui.label(at),
                        None => ui.weak("none"),
                    }
                    .on_hover_text("The pointer's place inside its slot, from the top left.");
                    ui.end_row();
                    ui.label("Tile");
                    ui.label(tile).on_hover_text(
                        "The tile the slot under the pointer shows, on the current layer.",
                    );
                    ui.end_row();
                }
                ui.label("Selection");
                match self.info.selected {
                    Some((count, b)) => ui.label(format!(
                        "{} × {} at {}, {} ({count} pixels)",
                        b.width, b.height, b.x, b.y
                    )),
                    None => ui.weak("nothing selected"),
                };
                ui.end_row();
                ui.label("Current layer");
                let current = self.info.current;
                let name = self
                    .info
                    .layers
                    .get(current)
                    .map_or("", |l| l.name.as_str());
                ui.label(format!(
                    "{name} ({} of {})",
                    current + 1,
                    self.info.layers.len()
                ));
                ui.end_row();
                ui.label("Palette");
                ui.label(format!("{} colours", self.info.colors.len()));
                ui.end_row();
            });
    }

    /// Every undo step, oldest first, then the steps that can be redone.
    /// Clicking a step undoes or redoes back to just after it.
    pub(super) fn history_panel(&mut self, ui: &mut egui::Ui) {
        let current = self.info.undo_steps.len();
        let mut chosen = None;
        // Only when the step changes, so the list can be scrolled.
        let follow = self.history_at.replace(current) != Some(current);
        egui::ScrollArea::vertical()
            .id_salt("ochre-history")
            .max_height(HISTORY_HEIGHT)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let start = ui
                    .selectable_label(current == 0, "Start")
                    .on_hover_text("Undo everything, back to the document as opened or made.");
                if start.clicked() {
                    chosen = Some(0);
                }
                for (i, label) in self.info.undo_steps.iter().enumerate() {
                    let row = i + 1;
                    let text = format!("{row}  {label}");
                    let r = ui.selectable_label(row == current, text);
                    if row == current && follow {
                        r.scroll_to_me(None);
                    }
                    let r = r.on_hover_text(if row == current {
                        "The last step done"
                    } else {
                        "Go back to just after this step"
                    });
                    if r.clicked() {
                        chosen = Some(row);
                    }
                }
                for (i, label) in self.info.redo_steps.iter().enumerate() {
                    let row = current + i + 1;
                    let text = egui::RichText::new(format!("{row}  {label}")).weak();
                    let r = ui
                        .selectable_label(false, text)
                        .on_hover_text("Undone; click to redo up to here");
                    if r.clicked() {
                        chosen = Some(row);
                    }
                }
            });
        if let Some(row) = chosen
            && row != current
        {
            let (name, steps) = if row < current {
                ("undo", current - row)
            } else {
                ("redo", row - current)
            };
            let _ = self.command(name, json!({ "steps": steps }));
        }
    }

    /// The last notice, over the bottom of the canvas, fading after a
    /// moment.
    pub(super) fn notices(&mut self, ctx: &egui::Context) {
        let Some((text, ok)) = self.notice.clone() else {
            return;
        };
        let now = ctx.input(|i| i.time);
        let at = *self.notice_at.get_or_insert(now);
        let last = if ok { NOTICE_SECONDS } else { ERROR_SECONDS };
        let age = now - at;
        let mut opacity = 1.0;
        // Tests run without animation, and notices stay until replaced.
        if self.animate {
            if age >= last {
                self.notice = None;
                return;
            }
            let fade_from = last - FADE_SECONDS;
            if age >= fade_from {
                opacity = ((last - age) / FADE_SECONDS) as f32;
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(fade_from - age));
            }
        }
        if !self.view_rect.is_positive() {
            return;
        }
        let at = pos2(self.view_rect.center().x, self.view_rect.max.y - 14.0);
        egui::Area::new(Id::unique("ochre-notice"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .pivot(Align2::CENTER_BOTTOM)
            .fixed_pos(at)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(self.view_rect.width() - 40.0);
                    if ok {
                        ui.label(&text);
                    } else {
                        ui.colored_label(FAILED, &text);
                    }
                });
            });
    }

    /// The Settings window: autosave, the grid, and the keymap file.
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        let mut reload = false;
        let mut list = false;
        egui::Window::new("Settings")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .default_width(380.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Autosave every");
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.autosave_minutes)
                            .range(0..=MAX_AUTOSAVE_MINUTES)
                            .suffix(" min"),
                    )
                    .on_hover_text(
                        "How often a copy of unsaved work goes to the recovery folder. 0 turns autosave off.",
                    );
                });
                ui.weak(match self.prefs.autosave_minutes {
                    0 => "Autosave is off: work since the last save is lost if Ochre stops.".to_owned(),
                    _ => "A copy, never over your own file; it is removed when you save or close.".to_owned(),
                });
                ui.checkbox(&mut self.prefs.grid, "Show the pixel grid when zoomed in")
                    .on_hover_text("The grid shows from 4× up.");
                ui.separator();
                ui.strong("Drawing");
                ui.horizontal(|ui| {
                    ui.label("Largest brush");
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.brush_limit)
                            .range(MIN_BRUSH_LIMIT..=MAX_BRUSH)
                            .suffix(" px"),
                    )
                    .on_hover_text("The top of the size bar and of [ and ]. A smaller limit makes small sizes easier to pick.");
                });
                ui.checkbox(
                    &mut self.prefs.other_button_cancels,
                    "The other mouse button cancels a stroke",
                )
                .on_hover_text("While drawing with one button, press the other to take back the stroke or shape so far. Esc does the same.");
                ui.horizontal(|ui| {
                    ui.label("Palette swatches");
                    ui.add(
                        egui::DragValue::new(&mut self.prefs.swatch)
                            .range(SWATCH_SIZES)
                            .suffix(" pt"),
                    )
                    .on_hover_text("The size of each colour in the Palette panel.");
                });
                ui.separator();
                ui.strong("Tiles");
                ui.checkbox(&mut self.prefs.hex_tile_numbers, "Tile numbers in hexadecimal")
                    .on_hover_text("The numbers drawn on linked slots (View > Show tile numbers): 10 shows as A.");
                ui.checkbox(
                    &mut self.prefs.double_click_tile,
                    "Double-click with the selection tool selects a tile",
                )
                .on_hover_text("On a tiled document, a double click selects the whole slot under the pointer.");
                ui.separator();
                ui.strong("Keyboard shortcuts");
                match &self.keymap_file {
                    Some(path) => {
                        ui.label("Edit this file to change them:");
                        ui.add(egui::Label::new(egui::RichText::new(path.display().to_string()).monospace()).wrap());
                    }
                    None => {
                        ui.weak("No keymap file: the built-in keys are in use.");
                    }
                }
                ui.horizontal(|ui| {
                    reload = ui
                        .add_enabled(self.keymap_file.is_some(), egui::Button::new("Reload keys"))
                        .on_hover_text("Read the keymap file again after editing it.")
                        .clicked();
                    if ui
                        .add_enabled(self.keymap_file.is_some(), egui::Button::new("Open folder"))
                        .on_hover_text("Show the settings folder, with the keymap file and recovery copies.")
                        .clicked()
                        && let Some(dir) = self.keymap_file.as_deref().and_then(|p| p.parent())
                    {
                        open_folder(dir);
                    }
                    list = ui
                        .button("List shortcuts")
                        .on_hover_text(keymap::shortcut(Action::Shortcuts).map_or_else(
                            || "Every shortcut in use".to_owned(),
                            |k| format!("Every shortcut in use ({k})"),
                        ))
                        .clicked();
                });
                if !self.keymap_problems.is_empty() {
                    ui.colored_label(FAILED, "Lines skipped in the keymap file:");
                    for p in &self.keymap_problems {
                        ui.colored_label(FAILED, p);
                    }
                }
            });
        self.settings_open = open;
        // A lower limit brings brushes above it down.
        let limit = self.prefs.brush_limit;
        for tool in [Tool::Pen, Tool::Eraser] {
            if let Some(b) = self.settings.brush_mut(tool) {
                b.size = b.size.min(limit);
            }
        }
        if reload {
            self.reload_keys();
        }
        if list {
            self.act(Action::Shortcuts, None, ctx);
        }
    }

    /// Reads the keymap file again and puts it in use.
    pub(super) fn reload_keys(&mut self) {
        let Some(path) = &self.keymap_file else {
            return;
        };
        let (keymap, problems) = Keymap::load(path);
        let bad = problems.len();
        keymap::install(keymap);
        self.keymap_problems = problems;
        self.tell(match bad {
            0 => ("Keys reloaded".into(), true),
            1 => ("Keys reloaded; 1 line skipped (see Settings)".into(), false),
            n => (
                format!("Keys reloaded; {n} lines skipped (see Settings)"),
                false,
            ),
        });
    }

    /// Writes a recovery copy when it is time and something changed, and
    /// removes it once the document is saved.
    pub(super) fn autosave(&mut self, ctx: &egui::Context) {
        let Some(recovery) = &self.recovery else {
            return;
        };
        if !self.info.unsaved {
            // Ask the session before removing the copy: the panels' copy
            // may be a frame old (a document was just restored).
            if self.recovery_copy && !link::lock(&self.shared).session.has_unsaved_changes() {
                recovery.clear();
                self.recovery_copy = false;
            }
            self.autosaved = self.shown;
            return;
        }
        if self.prefs.autosave_minutes == 0 || self.autosaved == self.shown {
            return;
        }
        let every = Duration::from_secs(self.prefs.autosave_minutes as u64 * 60);
        let since = self.last_autosave.elapsed();
        if since < every {
            ctx.request_repaint_after(every - since);
            return;
        }
        let (doc, path, name) = {
            let state = link::lock(&self.shared);
            let s = &state.session;
            (s.document().clone(), s.path().map(Into::into), s.name())
        };
        if recovery.write(doc, path, name) {
            self.autosaved = self.shown;
            self.last_autosave = Instant::now();
            self.recovery_copy = true;
        }
    }

    /// Asks whether to restore the recovery copies a previous run left.
    pub(super) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        if self.found.is_empty() {
            return;
        }
        let mut restore = None;
        let mut discard = None;
        let mut later = false;
        egui::Modal::new(Id::unique("ochre-recovery")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.heading("Restore unsaved work?");
            ui.label(
                "Ochre stopped last time without closing normally. It kept a copy of the unsaved work:",
            );
            ui.add_space(6.0);
            for (i, found) in self.found.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(found.describe());
                    if ui
                        .button("Restore")
                        .on_hover_text(match &found.path {
                            Some(p) => format!("Open the copy; saving writes it to {}", p.display()),
                            None => "Open the copy as a new, unsaved document".into(),
                        })
                        .clicked()
                    {
                        restore = Some(i);
                    }
                    if ui
                        .button("Discard copy")
                        .on_hover_text("Delete this recovery copy; it cannot be brought back.")
                        .clicked()
                    {
                        discard = Some(i);
                    }
                });
            }
            ui.add_space(6.0);
            later = ui
                .button("Decide later")
                .on_hover_text("Keep the copies; Ochre asks again next time it starts.")
                .clicked();
        });
        if let Some(i) = discard {
            Recovery::discard(&self.found.remove(i));
        }
        if let Some(i) = restore {
            self.restore(i);
        }
        if later {
            self.found.clear();
        }
    }

    /// Opens recovery copy `i`: in place of an untouched new document, or
    /// else in a tab of its own. The other copies stay offered.
    fn restore(&mut self, i: usize) {
        let found = self.found.remove(i);
        let Some(recovery) = &self.recovery else {
            return;
        };
        let blank = {
            let state = link::lock(&self.shared);
            let s = &state.session;
            s.path().is_none()
                && !s.has_unsaved_changes()
                && s.history().undo_depth() == 0
                && s.history().redo_depth() == 0
        };
        let recovered = |doc| Session::recovered(doc, found.path.clone(), Some(found.name.clone()));
        if blank {
            match recovery.take(&found) {
                Ok(doc) => {
                    let mut state = link::lock(&self.shared);
                    state.session = recovered(doc);
                    state.dirty.add(Dirty::All);
                    state.revision += 1;
                    self.recovery_copy = true;
                }
                Err(e) => return self.tell((e, false)),
            }
        } else {
            // The copy becomes the new tab's own recovery copy.
            let id = link::lock(&self.shared).add_tab(Session::default());
            let own = recovery.sibling(id);
            match own.take(&found) {
                Ok(doc) => {
                    link::lock(&self.shared).session = recovered(doc);
                    let mut view = self.fresh_view(id);
                    view.set_recovery(own, true);
                    self.views.insert(id, view);
                }
                Err(e) => {
                    link::lock(&self.shared).close_front();
                    return self.tell((e, false));
                }
            }
        }
        self.tell((format!("Restored {}; save it to keep it", found.name), true));
    }

    /// Remembers the window's size and the side panel's width.
    pub(super) fn remember_layout(&mut self, ctx: &egui::Context, side: Rect) {
        let (inner, maximized) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized));
        if let Some(maximized) = maximized {
            self.prefs.maximized = maximized;
        }
        if let Some(inner) = inner
            && !self.prefs.maximized
        {
            self.prefs.size = Some([inner.width(), inner.height()]);
        }
        if side.is_positive() {
            self.prefs.side_width = side.width();
        }
    }

    /// Writes the preferences, if this window keeps any.
    pub(super) fn save_prefs(&mut self) {
        self.prefs.tools = self.settings.clone();
        if let Some(file) = &self.prefs_file {
            self.prefs.save(file);
        }
    }
}

/// Shows a folder in the system's file manager.
pub(super) fn open_folder(dir: &std::path::Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program).arg(dir).spawn();
}
