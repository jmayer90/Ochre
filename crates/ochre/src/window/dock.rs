//! The workspace around the canvas: the dock on the right, where
//! every panel is in view at once as a stack of resizable groups, some with
//! tabs, and the animation timeline along the bottom.

use eframe::egui::{self, Rect, RichText};

use super::App;
use super::icons::{self, Icon};
use crate::prefs::Dock;

/// A panel's body.
type Body = fn(&mut App, &mut egui::Ui);

/// Which tab a group shows, kept in the preferences.
type Current = fn(&mut Dock) -> &mut usize;

const PREVIEW: &[(&str, Body)] = &[("Preview", App::preview_panel)];
const PALETTE: &[(&str, Body)] = &[("Palette", App::palette_panel)];
const TILES: &[(&str, Body)] = &[("Tiles", App::tiles_panel), ("Terrain", App::terrain_panel)];
const LAYERS: &[(&str, Body)] = &[
    ("Layers", App::layers_panel),
    ("History", App::history_panel),
];
const INFO: &[(&str, Body)] = &[
    ("Info", App::info_panel),
    ("Agent", App::agent_panel),
    ("Reference", App::reference_panel),
];

/// The smallest a group may be dragged to, in points.
const MIN_GROUP: f32 = 56.0;

impl App {
    /// The dock: preview, palette, tiles (on tiled documents) and info
    /// groups stacked from the top, layers filling what is left.
    pub(super) fn side_panel(&mut self, ui: &mut egui::Ui) {
        let tiled = self.tiled();
        let heights = self.prefs.dock.heights;
        let mut seen = heights;
        seen[0] = self.top_group(ui, "dock-preview", heights[0], PREVIEW, None);
        seen[1] = self.top_group(ui, "dock-palette", heights[1], PALETTE, None);
        if tiled {
            seen[2] = self.top_group(
                ui,
                "dock-tiles",
                heights[2],
                TILES,
                Some(|d: &mut Dock| &mut d.tiles_tab),
            );
        }
        egui::Panel::bottom("dock-info")
            .resizable(true)
            .default_size(heights[3])
            .min_size(MIN_GROUP)
            .show(ui, |ui| {
                self.group(ui, "dock-info", INFO, Some(|d: &mut Dock| &mut d.info_tab));
            });
        seen[3] = panel_height(ui, "dock-info");
        egui::CentralPanel::no_frame().show(ui, |ui| {
            self.group(
                ui,
                "dock-layers",
                LAYERS,
                Some(|d: &mut Dock| &mut d.layers_tab),
            );
        });
        for (h, s) in self.prefs.dock.heights.iter_mut().zip(seen).take(4) {
            if s > 0.0 {
                *h = s;
            }
        }
    }

    /// One resizable group at the top of the dock; returns its height.
    fn top_group(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        height: f32,
        tabs: &[(&'static str, Body)],
        current: Option<Current>,
    ) -> f32 {
        egui::Panel::top(id)
            .resizable(true)
            .default_size(height)
            .min_size(MIN_GROUP)
            .show(ui, |ui| self.group(ui, id, tabs, current));
        panel_height(ui, id)
    }

    /// A group: its tab strip (or title), then the chosen panel, scrolling
    /// inside the group if it is taller than the room it has.
    fn group(
        &mut self,
        ui: &mut egui::Ui,
        id: &'static str,
        tabs: &[(&'static str, Body)],
        current: Option<Current>,
    ) {
        let chosen = current
            .map_or(0, |c| *c(&mut self.prefs.dock))
            .min(tabs.len() - 1);
        let header = egui::Frame::new()
            .fill(ui.visuals().faint_bg_color)
            .corner_radius(3)
            .inner_margin(egui::Margin::symmetric(4, 2));
        header.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.x = 2.0;
                if tabs.len() == 1 {
                    ui.label(RichText::new(tabs[0].0).strong());
                    return;
                }
                for (i, (name, _)) in tabs.iter().enumerate() {
                    let text = if i == chosen {
                        RichText::new(*name).strong()
                    } else {
                        RichText::new(*name).weak()
                    };
                    let tab = ui.add(egui::Button::selectable(i == chosen, text).small());
                    tab.widget_info(|| {
                        let mut info =
                            egui::WidgetInfo::labeled(egui::Role::Tab, true, format!("{name} tab"));
                        info.selected = Some(i == chosen);
                        info
                    });
                    if tab.on_hover_text(format!("Show {name}")).clicked()
                        && let Some(c) = current
                    {
                        *c(&mut self.prefs.dock) = i;
                    }
                }
            })
        });
        ui.add_space(2.0);
        let body = tabs[chosen].1;
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show(ui, |ui| body(self, ui));
    }

    /// The timeline along the bottom, on tiled documents: a header that
    /// opens and closes it, and the animation's frames and controls.
    pub(super) fn timeline(&mut self, ui: &mut egui::Ui) -> Option<Rect> {
        if !self.tiled() {
            return None;
        }
        let open = self.prefs.dock.timeline;
        let panel = if open {
            egui::Panel::bottom("timeline")
                .resizable(true)
                .default_size(self.prefs.dock.heights[4])
                .min_size(MIN_GROUP)
        } else {
            egui::Panel::bottom("timeline-closed").resizable(false)
        };
        let rect = panel
            .show(ui, |ui| {
                // Fill the height given, so the panel keeps its size rather
                // than shrinking to what it holds.
                if open {
                    ui.set_min_height(ui.available_height());
                }
                ui.horizontal(|ui| {
                    let (icon, name) = if open {
                        (Icon::Collapse, "Hide the timeline")
                    } else {
                        (Icon::Expand, "Show the timeline")
                    };
                    if icons::button(ui, icon, name, name, true, false).clicked() {
                        self.prefs.dock.timeline = !open;
                    }
                    ui.label(RichText::new("Animation").strong());
                    if let Some(status) = self.timeline_status() {
                        ui.add_space(8.0);
                        ui.weak(status);
                    }
                });
                if open {
                    // The strip fits the height left; it scrolls sideways.
                    self.animation_panel(ui);
                }
            })
            .response
            .rect;
        let height = panel_height(ui, "timeline");
        if open && height > 0.0 {
            self.prefs.dock.heights[4] = height;
        }
        Some(rect)
    }
}

/// A panel's height as egui keeps it (its outer size, margins included),
/// which is what `default_size` takes; 0 before it has been shown. The
/// response's rect leaves the margins out, so saving that would shrink the
/// panel a little at every start.
fn panel_height(parent: &egui::Ui, id: &'static str) -> f32 {
    egui::PanelState::load(parent.ctx(), parent.scope_id().with(id)).map_or(0.0, |s| s.size().y)
}
