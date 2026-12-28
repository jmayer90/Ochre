//! Several documents open at once, in tabs above the canvas.
//!
//! The shared state keeps the front document where every command finds it
//! and the others beside it ([`crate::link::Shared`]); this module keeps
//! the window's own view of each tab (zoom, place, animation, tiles,
//! terrain brush, last export and recovery copy) while it is not in front,
//! and draws the tab strip.

use eframe::egui::{self, Vec2};
use ochre_core::{Outcome, Session};
use serde_json::{Map, Value};

use super::icons::{self, Icon};
use super::menus::{LastExport, Pending};
use super::{App, animation, terrain, tiles};
use crate::keymap::Action;
use crate::link::{self, Shared};
use crate::recovery::Recovery;

/// The window's view of a tab not in front.
#[derive(Default)]
pub(super) struct TabView {
    zoom: u32,
    offset: Vec2,
    fit: bool,
    size: [u32; 2],
    pub anim: animation::AnimView,
    tiles: tiles::TileView,
    terrain: terrain::TerrainView,
    last_export: Option<LastExport>,
    recovery: Option<Recovery>,
    recovery_copy: bool,
}

impl TabView {
    /// This tab's recovery copy, and whether one is on disk.
    pub(super) fn set_recovery(&mut self, recovery: Recovery, copy: bool) {
        self.recovery = Some(recovery);
        self.recovery_copy = copy;
    }

    /// Removes this tab's recovery copy.
    pub(super) fn clear_recovery(&self) {
        if let Some(r) = &self.recovery {
            r.clear();
        }
    }
}

impl App {
    /// A view for a tab not seen before: fitted, with its own recovery copy.
    pub(super) fn fresh_view(&self, id: u64) -> TabView {
        TabView {
            zoom: 1,
            fit: true,
            recovery: self.recovery.as_ref().map(|r| r.sibling(id)),
            ..TabView::default()
        }
    }

    fn stash_view(&mut self) -> TabView {
        TabView {
            zoom: self.zoom,
            offset: self.offset,
            fit: self.fit,
            size: self.size,
            anim: std::mem::take(&mut self.anim),
            tiles: std::mem::take(&mut self.tiles),
            terrain: std::mem::take(&mut self.terrain),
            last_export: self.last_export.take(),
            recovery: self.recovery.take(),
            recovery_copy: std::mem::take(&mut self.recovery_copy),
        }
    }

    fn restore_view(&mut self, view: TabView) {
        self.zoom = view.zoom.max(1);
        self.offset = view.offset;
        self.fit = view.fit;
        self.size = view.size;
        self.anim = view.anim;
        self.tiles = view.tiles;
        self.terrain = view.terrain;
        self.last_export = view.last_export;
        self.recovery = view.recovery;
        self.recovery_copy = view.recovery_copy;
    }

    /// Another tab came to the front (from the window or an agent): puts
    /// this tab's view away and takes out the new one's. Run from `sync`,
    /// with the shared state locked.
    pub(super) fn change_tab(&mut self, state: &Shared) {
        let old = self.front_id;
        let id = state.front_id;
        let mut view = self.stash_view();
        let fresh = self.fresh_view_from(&view, id);
        match state.tab(old) {
            Some(session) => {
                // Unsaved work left behind gets its recovery copy now, so
                // a crash loses nothing that was in any tab.
                if session.has_unsaved_changes()
                    && let Some(r) = &view.recovery
                    && r.write(
                        session.document().clone(),
                        session.path().map(Into::into),
                        session.name(),
                    )
                {
                    view.recovery_copy = true;
                }
                self.views.insert(old, view);
            }
            // Closed: its work was saved or let go on purpose.
            None => {
                if let Some(r) = &view.recovery {
                    r.clear();
                }
            }
        }
        let open: Vec<u64> = state.tabs().iter().map(|t| t.0).collect();
        self.views.retain(|id, v| {
            let keep = open.contains(id);
            if !keep && let Some(r) = &v.recovery {
                r.clear();
            }
            keep
        });
        let view = self.views.remove(&id).unwrap_or(fresh);
        self.restore_view(view);
        self.front_id = id;
        // What the window held about the old document goes with it.
        self.gesture = None;
        self.previewed = None;
        self.free = None;
        self.renaming = None;
        self.renaming_group = None;
        self.selected_group = None;
        self.history_at = None;
        self.group_opacity = None;
        self.layer_drag = None;
        self.palette_drag = None;
        self.editor = None;
        self.delete_ask = None;
        self.swap = None;
        self.reference_texture = None;
        self.reference_preview = None;
        self.moving_reference = false;
        self.axes_preview = None;
        self.moving_axes = false;
        self.hover = None;
        self.last_point = None;
        self.selection = None;
        self.outline = None;
    }

    fn fresh_view_from(&self, view: &TabView, id: u64) -> TabView {
        TabView {
            zoom: 1,
            fit: true,
            recovery: view.recovery.as_ref().map(|r| r.sibling(id)),
            ..TabView::default()
        }
    }

    /// Brings tab `k` to the front.
    pub(super) fn switch_tab(&mut self, k: usize) {
        self.end_live();
        let switched = link::lock(&self.shared).switch_to(k);
        if !switched {
            self.tell((format!("There is no tab {k}"), false));
        }
    }

    /// The next tab to the right (or left), round the end.
    pub(super) fn step_tab(&mut self, forward: bool) {
        let (count, front) = {
            let state = link::lock(&self.shared);
            (state.tab_count(), state.front)
        };
        if count > 1 {
            let k = if forward {
                (front + 1) % count
            } else {
                (front + count - 1) % count
            };
            self.switch_tab(k);
        }
    }

    /// Runs `name` (`new_document` or `open`) on a document of its own in
    /// a new tab, which comes to the front. An untouched new document in
    /// front gives way instead of staying as a tab. Returns the outcome
    /// and the new tab's id.
    pub(super) fn open_tab(&mut self, name: &str, args: Value) -> Result<(Outcome, u64), String> {
        self.end_live();
        let args = match args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        let ran = {
            let mut state = link::lock(&self.shared);
            let mut session = Session::default();
            session
                .run(name, &args)
                .map_err(|e| e.to_string())
                .map(|outcome| {
                    let blank = state.session.path().is_none()
                        && !state.session.has_unsaved_changes()
                        && state.session.history().undo_depth() == 0
                        && state.session.history().redo_depth() == 0;
                    let id = if blank {
                        state.replace_front(session)
                    } else {
                        state.add_tab(session)
                    };
                    (outcome, id)
                })
        };
        self.tell(match &ran {
            // The document has a tab of its own, so no one's undo history
            // went anywhere; the core's note about clearing it would mislead.
            Ok((outcome, _)) => (outcome.summary.replace("; undo history cleared", ""), true),
            Err(e) => (e.clone(), false),
        });
        ran
    }

    /// Opens the file in its own tab, or brings its tab forward if it is
    /// open already.
    pub(super) fn open_path(&mut self, path: &std::path::Path) {
        let open = link::lock(&self.shared).tab_with_path(path);
        if let Some(k) = open {
            self.switch_tab(k);
            self.tell((format!("{} is open already", path.display()), true));
            return;
        }
        let opened = self.open_tab(
            "open",
            serde_json::json!({ "path": path.display().to_string() }),
        );
        if opened.is_err() && !path.exists() {
            self.recent.remove(path);
        }
    }

    /// Closes the front tab, its changes saved or let go.
    pub(super) fn close_tab(&mut self) {
        self.end_live();
        let last = {
            let mut state = link::lock(&self.shared);
            let last = state.tab_count() == 1;
            state.close_front();
            last
        };
        if last {
            self.tell(("Closed; this is a new untitled document".into(), true));
        }
    }

    /// Closing the window: the front tab is saved or let go; if another
    /// tab still has unsaved changes, close this one and ask about that
    /// one. True when the window may close now.
    pub(super) fn close_window_step(&mut self, ctx: &egui::Context) -> bool {
        let unsaved_elsewhere = {
            let state = link::lock(&self.shared);
            state.others.iter().any(|(_, s)| s.has_unsaved_changes())
        };
        if !unsaved_elsewhere {
            return true;
        }
        self.close_tab();
        self.guard(Pending::CloseWindow, ctx);
        false
    }

    /// Before closing the window: brings an unsaved tab forward to ask
    /// about it, if the front one has none. True if one was found.
    pub(super) fn front_unsaved_tab(&mut self) -> bool {
        let k = {
            let state = link::lock(&self.shared);
            if state.session.has_unsaved_changes() {
                return true;
            }
            state.tabs().iter().position(|t| t.2)
        };
        match k {
            Some(k) => {
                self.switch_tab(k);
                true
            }
            None => false,
        }
    }

    /// The strip of tabs above the canvas. When there are more tabs than
    /// fit, the strip scrolls (the mouse wheel scrolls it sideways), the tab
    /// in front is brought into view whenever another comes forward, and a
    /// button at the end lists them all. The new-tab and list buttons stay
    /// at the end, outside the part that scrolls.
    pub(super) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let frame =
            egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::symmetric(6, 3));
        egui::Panel::top("tabs").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let tabs = self.info.tabs.clone();
                let front_tab = self.info.front_tab;
                // Which tab was in front last time, to follow a change.
                let seen = egui::Id::unique("ochre-front-tab-seen");
                let front_id = tabs.get(front_tab).map(|t| t.0);
                let follow = ui.ctx().data(|d| d.get_temp::<u64>(seen)) != front_id;
                if let Some(id) = front_id {
                    ui.ctx().data_mut(|d| d.insert_temp(seen, id));
                }
                let mut chosen = None;
                let mut close = None;
                // Room at the end for the two buttons that never scroll.
                let ends = 2.0 * (TAB_BUTTON + ui.spacing().item_spacing.x) + 4.0;
                let strip = egui::ScrollArea::horizontal()
                    .id_salt("tab strip")
                    .max_width((ui.available_width() - ends).max(0.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (k, (_, name, unsaved)) in tabs.iter().enumerate() {
                                let front = k == front_tab;
                                let tab = ui
                                    .add(egui::Button::selectable(
                                        front,
                                        tab_label(name, *unsaved, front),
                                    ))
                                    .on_hover_text(if *unsaved {
                                        format!("{name}: unsaved changes")
                                    } else {
                                        name.clone()
                                    });
                                tab.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::Role::Tab,
                                        true,
                                        front,
                                        format!("Document tab {name}"),
                                    )
                                });
                                if front && follow {
                                    tab.scroll_to_me(None);
                                }
                                if tab.clicked() && !front {
                                    chosen = Some(k);
                                }
                                if tab.middle_clicked() {
                                    close = Some(k);
                                }
                                if icons::sized_button(
                                    ui,
                                    Icon::Close,
                                    &format!("Close {name}"),
                                    "Close this document (asks first if it has unsaved changes)",
                                    true,
                                    false,
                                    TAB_BUTTON,
                                )
                                .clicked()
                                {
                                    close = Some(k);
                                }
                                ui.add_space(6.0);
                            }
                        });
                    });
                if icons::sized_button(
                    ui,
                    Icon::Add,
                    "New document tab",
                    "A new document in its own tab",
                    true,
                    false,
                    TAB_BUTTON,
                )
                .clicked()
                {
                    let ctx = ui.ctx().clone();
                    self.act(Action::New, None, &ctx);
                }
                if strip.content_size.x > strip.inner_rect.width() + 0.5 {
                    let list = icons::sized_button(
                        ui,
                        Icon::Collapse,
                        "All tabs",
                        "Every open document; choose one to bring it forward",
                        true,
                        false,
                        TAB_BUTTON,
                    );
                    egui::Popup::menu(&list).show(|ui| {
                        for (k, (_, name, unsaved)) in tabs.iter().enumerate() {
                            let front = k == front_tab;
                            if ui
                                .add(egui::Button::selectable(
                                    front,
                                    tab_label(name, *unsaved, front),
                                ))
                                .clicked()
                                && !front
                            {
                                chosen = Some(k);
                            }
                        }
                    });
                }
                if let Some(k) = chosen {
                    self.switch_tab(k);
                }
                if let Some(k) = close {
                    let ctx = ui.ctx().clone();
                    if k != self.info.front_tab {
                        self.switch_tab(k);
                    }
                    self.guard(Pending::CloseDocument, &ctx);
                }
            });
        });
    }
}

/// The size of the buttons in the tab strip.
const TAB_BUTTON: f32 = 16.0;

/// A tab's name as the strip and the list of tabs show it: marked when it
/// has unsaved changes, and faint unless it is in front.
fn tab_label(name: &str, unsaved: bool, front: bool) -> egui::RichText {
    let label = egui::RichText::new(if unsaved {
        format!("{name} •")
    } else {
        name.to_owned()
    });
    if front { label } else { label.weak() }
}
