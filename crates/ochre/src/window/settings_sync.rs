//! The window's settings as the `settings` and `set_settings` commands see
//! them: the front document's session keeps a copy of the
//! window's settings for agents to read, and a change an agent makes there
//! comes back into the window.

use eframe::egui;
use ochre_core::TipShape;
use ochre_core::settings::TOOLS;
use ochre_core::texture::Pattern;
use serde_json::{Map, Value, json};

use super::App;
use crate::link::Shared;
use crate::prefs::{MIN_BRUSH_LIMIT, SWATCH_SIZES, Theme};
use crate::tools::{PenMode, Tool};

const TILES_TABS: [&str; 2] = ["tiles", "terrain"];
const LAYERS_TABS: [&str; 2] = ["layers", "history"];
const INFO_TABS: [&str; 3] = ["info", "agent", "reference"];

fn tool_name(tool: Tool) -> &'static str {
    let i = Tool::ALL.iter().position(|&t| t == tool).unwrap_or(0);
    TOOLS[i]
}

fn pen_mode_name(mode: PenMode) -> &'static str {
    match mode {
        PenMode::Draw => "draw",
        PenMode::Replace => "replace",
        PenMode::Shade => "shade",
    }
}

impl App {
    /// The window's settings, named as `set_settings` takes them.
    pub(super) fn settings_map(&self) -> Map<String, Value> {
        let s = &self.settings;
        let p = &self.prefs;
        let t = &s.texture;
        let dither = t.dither.map_or("none", Pattern::name);
        let v = json!({
            "tool": tool_name(self.tool),
            "primary_color": self.primary,
            "secondary_color": self.secondary,
            "pen_size": s.pen.size,
            "pen_shape": s.pen.shape.name(),
            "pen_pixel_perfect": s.pen.pixel_perfect,
            "pen_mode": pen_mode_name(s.pen_mode),
            "eraser_size": s.eraser.size,
            "eraser_shape": s.eraser.shape.name(),
            "eraser_pixel_perfect": s.eraser.pixel_perfect,
            "filled": s.filled,
            "fill_contiguous": s.contiguous,
            "wand_contiguous": s.wand_contiguous,
            "pick_all_layers": s.all_layers,
            "pick_reference": s.pick_reference,
            "keep_in_tile": s.keep_in_tile,
            "texture_density": t.density,
            "texture_scatter": t.scatter,
            "texture_dither": dither,
            "texture_dither_other": t.dither_other,
            "grid": p.grid,
            "tile_grid": p.tile_grid,
            "tile_numbers": p.tile_numbers,
            "hex_tile_numbers": p.hex_tile_numbers,
            "seamless": p.seamless,
            "onion_previous": p.onion_previous,
            "onion_next": p.onion_next,
            "onion_over": p.onion_over,
            "onion_opacity": p.onion_opacity,
            "onion_frames": p.onion_frames,
            "preview_zoom": p.preview_zoom,
            "timeline": p.dock.timeline,
            "tiles_tab": TILES_TABS[p.dock.tiles_tab.min(1)],
            "layers_tab": LAYERS_TABS[p.dock.layers_tab.min(1)],
            "info_tab": INFO_TABS[p.dock.info_tab.min(2)],
            "theme": p.theme.name(),
            "autosave_minutes": p.autosave_minutes,
            "brush_limit": p.brush_limit,
            "other_button_cancels": p.other_button_cancels,
            "swatch": p.swatch,
            "double_click_tile": p.double_click_tile,
        });
        match v {
            Value::Object(map) => map,
            _ => unreachable!("a JSON object"),
        }
    }

    /// Puts settings an agent changed into the window. Values were checked
    /// by the registry; a colour past the end of the palette, which has
    /// `colors` colours, is left as it was.
    fn apply_settings(&mut self, values: &Map<String, Value>, colors: usize, ctx: &egui::Context) {
        let word = |k: &str| values.get(k).and_then(Value::as_str);
        let flag = |k: &str| values.get(k).and_then(Value::as_bool);
        let num = |k: &str| values.get(k).and_then(Value::as_u64).map(|n| n as u32);
        let index =
            |list: &[&str], k: &str| word(k).and_then(|w| list.iter().position(|x| *x == w));

        if let Some(i) = index(TOOLS, "tool") {
            self.select(Tool::ALL[i]);
        }
        if let Some(c) = num("primary_color").filter(|&c| (c as usize) < colors) {
            self.primary = c as u8;
        }
        if let Some(c) = num("secondary_color").filter(|&c| (c as usize) < colors) {
            self.secondary = c as u8;
        }
        let s = &mut self.settings;
        for (brush, name) in [(&mut s.pen, "pen"), (&mut s.eraser, "eraser")] {
            if let Some(n) = num(&format!("{name}_size")) {
                brush.size = n;
            }
            if let Some(shape) = word(&format!("{name}_shape")).and_then(TipShape::parse) {
                brush.shape = shape;
            }
            if let Some(b) = flag(&format!("{name}_pixel_perfect")) {
                brush.pixel_perfect = b;
            }
        }
        if let Some(m) = word("pen_mode") {
            s.pen_mode = match m {
                "replace" => PenMode::Replace,
                "shade" => PenMode::Shade,
                _ => PenMode::Draw,
            };
        }
        for (field, k) in [
            (&mut s.filled, "filled"),
            (&mut s.contiguous, "fill_contiguous"),
            (&mut s.wand_contiguous, "wand_contiguous"),
            (&mut s.all_layers, "pick_all_layers"),
            (&mut s.pick_reference, "pick_reference"),
            (&mut s.keep_in_tile, "keep_in_tile"),
            (&mut s.texture.dither_other, "texture_dither_other"),
        ] {
            if let Some(b) = flag(k) {
                *field = b;
            }
        }
        if let Some(n) = num("texture_density") {
            s.texture.density = n;
        }
        if let Some(n) = num("texture_scatter") {
            s.texture.scatter = n;
        }
        if let Some(d) = word("texture_dither") {
            s.texture.dither = Pattern::parse(d);
        }
        let p = &mut self.prefs;
        for (field, k) in [
            (&mut p.grid, "grid"),
            (&mut p.tile_grid, "tile_grid"),
            (&mut p.tile_numbers, "tile_numbers"),
            (&mut p.hex_tile_numbers, "hex_tile_numbers"),
            (&mut p.seamless, "seamless"),
            (&mut p.onion_previous, "onion_previous"),
            (&mut p.onion_next, "onion_next"),
            (&mut p.onion_over, "onion_over"),
            (&mut p.dock.timeline, "timeline"),
            (&mut p.other_button_cancels, "other_button_cancels"),
            (&mut p.double_click_tile, "double_click_tile"),
        ] {
            if let Some(b) = flag(k) {
                *field = b;
            }
        }
        if let Some(n) = num("onion_opacity") {
            p.onion_opacity = n;
        }
        if let Some(n) = num("onion_frames") {
            p.onion_frames = n;
        }
        if let Some(n) = num("preview_zoom") {
            p.preview_zoom = n;
        }
        if let Some(n) = num("autosave_minutes") {
            p.autosave_minutes = n;
        }
        if let Some(n) = num("swatch") {
            p.swatch = n.clamp(*SWATCH_SIZES.start(), *SWATCH_SIZES.end());
        }
        if let Some(i) = index(&TILES_TABS, "tiles_tab") {
            p.dock.tiles_tab = i;
        }
        if let Some(i) = index(&LAYERS_TABS, "layers_tab") {
            p.dock.layers_tab = i;
        }
        if let Some(i) = index(&INFO_TABS, "info_tab") {
            p.dock.info_tab = i;
        }
        if let Some(theme) = word("theme").and_then(Theme::from_name)
            && theme != p.theme
        {
            p.theme = theme;
            ctx.set_theme(theme.preference());
        }
        // A new limit brings brushes above it down, as in the Settings
        // window.
        if let Some(n) = num("brush_limit") {
            self.prefs.brush_limit = n.max(MIN_BRUSH_LIMIT);
            for brush in [&mut self.settings.pen, &mut self.settings.eraser] {
                brush.size = brush.size.min(self.prefs.brush_limit);
            }
        }
    }

    /// Each frame: takes in settings an agent changed in the front
    /// session, then gives the session the window's current settings.
    pub(super) fn sync_settings(&mut self, state: &mut Shared, ctx: &egui::Context) {
        let front_changed = state.front_id != self.settings_front;
        let revision = state.session.settings_revision();
        if !front_changed && revision != self.settings_seen {
            let values = state.session.settings().clone();
            // The document's own palette: the window's copy is older when
            // the agent has just added the colour it chose.
            let colors = state.session.document().palette().len();
            self.apply_settings(&values, colors, ctx);
        }
        self.settings_front = state.front_id;
        self.settings_seen = revision;
        let mine = self.settings_map();
        if &mine != state.session.settings() {
            state.session.put_settings(mine);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ochre_core::settings::DITHERS;

    #[test]
    fn the_lists_match_the_window() {
        assert_eq!(TOOLS.len(), Tool::ALL.len());
        assert_eq!(&DITHERS[1..], Pattern::NAMES);
    }
}
