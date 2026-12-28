//! The window's settings as commands: tool options, what the
//! view shows, the dock's open tabs and the Settings window's choices.
//!
//! The list here is the `set_settings` command's parameters, so the
//! registry checks every value and an agent sees each setting's range and
//! meaning in the command's schema. A session keeps its own copy, so a
//! command file that sets them replays the same headless; with the Ochre
//! window open, its own settings are the copy, read and changed through
//! the same two commands. Settings are never undo steps and never make a
//! document unsaved.

use serde_json::{Map, Value};

use crate::Error;
use crate::command::{ParamKind, ParamSpec, opt};
use crate::shapes::MAX_BRUSH;
use crate::texture::MAX_SCATTER;

/// The tools, as settings name them.
pub const TOOLS: &[&str] = &[
    "pen",
    "eraser",
    "line",
    "rectangle",
    "ellipse",
    "fill",
    "picker",
    "select",
    "wand",
    "move",
    "stamp",
    "tile_offset",
    "terrain",
];

/// "none", then the dither patterns (`Pattern::NAMES`).
pub const DITHERS: &[&str] = &[
    "none",
    "checker",
    "quarter",
    "three_quarters",
    "eighth",
    "rows",
    "columns",
    "diagonal",
];

const SHAPES: &[&str] = &["round", "square"];

const fn int(min: i64, max: i64) -> ParamKind {
    ParamKind::Integer { min, max }
}

/// Every setting, as `set_settings` takes them.
pub const SETTINGS: &[ParamSpec] = &[
    // Tools.
    opt("tool", ParamKind::Choice(TOOLS), "The tool in use."),
    opt(
        "primary_color",
        ParamKind::ColorIndex,
        "The left button's colour.",
    ),
    opt(
        "secondary_color",
        ParamKind::ColorIndex,
        "The right button's colour.",
    ),
    opt(
        "pen_size",
        int(1, MAX_BRUSH as i64),
        "The pen's brush, which the line, rectangle and ellipse share, in pixels across; at most brush_limit.",
    ),
    opt("pen_shape", ParamKind::Choice(SHAPES), "The pen's tip."),
    opt(
        "pen_pixel_perfect",
        ParamKind::Boolean,
        "The pen drops the corner pixels of L-shaped steps.",
    ),
    opt(
        "pen_mode",
        ParamKind::Choice(&["draw", "replace", "shade"]),
        "Draw over anything, replace only the other colour, or shade along ramps.",
    ),
    opt(
        "eraser_size",
        int(1, MAX_BRUSH as i64),
        "The eraser's size; at most brush_limit.",
    ),
    opt(
        "eraser_shape",
        ParamKind::Choice(SHAPES),
        "The eraser's tip.",
    ),
    opt(
        "eraser_pixel_perfect",
        ParamKind::Boolean,
        "The eraser drops L-shaped corners.",
    ),
    opt(
        "filled",
        ParamKind::Boolean,
        "Rectangles and ellipses are filled.",
    ),
    opt(
        "fill_contiguous",
        ParamKind::Boolean,
        "Fill only the connected area (otherwise every pixel of that colour).",
    ),
    opt(
        "wand_contiguous",
        ParamKind::Boolean,
        "The magic wand selects only the connected area.",
    ),
    opt(
        "pick_all_layers",
        ParamKind::Boolean,
        "The picker looks through all visible layers.",
    ),
    opt(
        "pick_reference",
        ParamKind::Boolean,
        "The picker reads the reference picture where it shows.",
    ),
    opt(
        "keep_in_tile",
        ParamKind::Boolean,
        "On tiled documents, drawing and fill stay inside the tile they start in.",
    ),
    opt(
        "texture_density",
        int(1, 100),
        "The share of pixels a brush draws, in percent.",
    ),
    opt(
        "texture_scatter",
        int(0, MAX_SCATTER as i64),
        "How far each dab of a stroke wanders, in pixels.",
    ),
    opt(
        "texture_dither",
        ParamKind::Choice(DITHERS),
        "A dither pattern for drawing, or none.",
    ),
    opt(
        "texture_dither_other",
        ParamKind::Boolean,
        "The dither's other pixels take the other button's colour (otherwise they are left alone).",
    ),
    // What the view shows.
    opt(
        "grid",
        ParamKind::Boolean,
        "The pixel grid, from 4x zoom up.",
    ),
    opt("tile_grid", ParamKind::Boolean, "Lines between tiles."),
    opt(
        "tile_numbers",
        ParamKind::Boolean,
        "Each linked slot's tile number.",
    ),
    opt(
        "hex_tile_numbers",
        ParamKind::Boolean,
        "Tile numbers in hexadecimal.",
    ),
    opt(
        "seamless",
        ParamKind::Boolean,
        "The preview shows the tile under the pointer 3x3.",
    ),
    opt(
        "onion_previous",
        ParamKind::Boolean,
        "Onion skin: the frame before, ghosted.",
    ),
    opt(
        "onion_next",
        ParamKind::Boolean,
        "Onion skin: the frame after, ghosted.",
    ),
    opt(
        "onion_over",
        ParamKind::Boolean,
        "Onion skins go over the frame, showing what differs from it even on an opaque background (otherwise under it).",
    ),
    opt(
        "onion_opacity",
        int(5, 100),
        "How strongly onion skins show, in percent.",
    ),
    opt(
        "onion_frames",
        int(1, 4),
        "How many frames before and after onion skins show; farther ones fade.",
    ),
    opt(
        "preview_zoom",
        int(0, 8),
        "The preview's zoom; 0 fits the picture.",
    ),
    // The workspace.
    opt(
        "timeline",
        ParamKind::Boolean,
        "The Animation timeline along the bottom is open.",
    ),
    opt(
        "tiles_tab",
        ParamKind::Choice(&["tiles", "terrain"]),
        "The tab open in the Tiles group.",
    ),
    opt(
        "layers_tab",
        ParamKind::Choice(&["layers", "history"]),
        "The tab open in the Layers group.",
    ),
    opt(
        "info_tab",
        ParamKind::Choice(&["info", "agent", "reference"]),
        "The tab open in the Info group.",
    ),
    opt(
        "theme",
        ParamKind::Choice(&["dark", "light", "system"]),
        "The window's colours.",
    ),
    // The Settings window.
    opt(
        "autosave_minutes",
        int(0, 60),
        "Minutes between recovery copies of unsaved work; 0 turns autosave off.",
    ),
    opt(
        "brush_limit",
        int(8, MAX_BRUSH as i64),
        "The largest brush the size bar and [ ] give. Lowering it brings larger brushes down.",
    ),
    opt(
        "other_button_cancels",
        ParamKind::Boolean,
        "Pressing the other mouse button while drawing cancels the stroke.",
    ),
    opt("swatch", int(12, 32), "Palette swatches, in points across."),
    opt(
        "double_click_tile",
        ParamKind::Boolean,
        "A double click with the selection tool selects that tile.",
    ),
];

/// A setting's value before anyone changes it.
enum Default {
    Bool(bool),
    Int(i64),
    Word(&'static str),
}

/// What each setting starts as, in the order of [`SETTINGS`]; the window's
/// own defaults match (a test there checks).
const DEFAULTS: &[(&str, Default)] = &[
    ("tool", Default::Word("pen")),
    ("primary_color", Default::Int(1)),
    ("secondary_color", Default::Int(0)),
    ("pen_size", Default::Int(1)),
    ("pen_shape", Default::Word("round")),
    ("pen_pixel_perfect", Default::Bool(true)),
    ("pen_mode", Default::Word("draw")),
    ("eraser_size", Default::Int(1)),
    ("eraser_shape", Default::Word("round")),
    ("eraser_pixel_perfect", Default::Bool(true)),
    ("filled", Default::Bool(false)),
    ("fill_contiguous", Default::Bool(true)),
    ("wand_contiguous", Default::Bool(true)),
    ("pick_all_layers", Default::Bool(false)),
    ("pick_reference", Default::Bool(false)),
    ("keep_in_tile", Default::Bool(false)),
    ("texture_density", Default::Int(100)),
    ("texture_scatter", Default::Int(0)),
    ("texture_dither", Default::Word("none")),
    ("texture_dither_other", Default::Bool(false)),
    ("grid", Default::Bool(true)),
    ("tile_grid", Default::Bool(true)),
    ("tile_numbers", Default::Bool(false)),
    ("hex_tile_numbers", Default::Bool(false)),
    ("seamless", Default::Bool(false)),
    ("onion_previous", Default::Bool(false)),
    ("onion_next", Default::Bool(false)),
    ("onion_over", Default::Bool(true)),
    ("onion_opacity", Default::Int(35)),
    ("onion_frames", Default::Int(1)),
    ("preview_zoom", Default::Int(0)),
    ("timeline", Default::Bool(true)),
    ("tiles_tab", Default::Word("tiles")),
    ("layers_tab", Default::Word("layers")),
    ("info_tab", Default::Word("info")),
    ("theme", Default::Word("dark")),
    ("autosave_minutes", Default::Int(2)),
    ("brush_limit", Default::Int(32)),
    ("other_button_cancels", Default::Bool(true)),
    ("swatch", Default::Int(18)),
    ("double_click_tile", Default::Bool(true)),
];

/// Keeps brush sizes within `brush_limit` when `changes` are made to
/// `now`: a size asked for over the limit is an error, and a limit lowered
/// under a size adds that size, brought down, to the changes.
pub(crate) fn fit_brushes(
    now: &Map<String, Value>,
    changes: &mut Map<String, Value>,
) -> Result<(), Error> {
    let number = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_u64);
    let new_limit = number(changes, "brush_limit");
    let Some(limit) = new_limit.or_else(|| number(now, "brush_limit")) else {
        return Ok(());
    };
    for name in ["pen_size", "eraser_size"] {
        if let Some(size) = number(changes, name) {
            if size > limit {
                return Err(Error::invalid(format!(
                    "set_settings: {name} {size} is over brush_limit {limit}; set brush_limit too, up to {MAX_BRUSH}"
                )));
            }
        } else if new_limit.is_some() && number(now, name).is_some_and(|size| size > limit) {
            changes.insert(name.to_owned(), Value::from(limit));
        }
    }
    Ok(())
}

/// Every setting at its starting value.
pub fn defaults() -> Map<String, Value> {
    DEFAULTS
        .iter()
        .map(|(name, d)| {
            let v = match d {
                Default::Bool(b) => Value::Bool(*b),
                Default::Int(i) => Value::from(*i),
                Default::Word(w) => Value::from(*w),
            };
            ((*name).to_owned(), v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_has_a_default_of_its_kind_within_range() {
        assert_eq!(SETTINGS.len(), DEFAULTS.len());
        let d = defaults();
        for (spec, (name, _)) in SETTINGS.iter().zip(DEFAULTS) {
            assert_eq!(spec.name, *name);
            let v = &d[spec.name];
            match spec.kind {
                ParamKind::Boolean => assert!(v.is_boolean(), "{name}"),
                ParamKind::Integer { min, max } => {
                    let i = v.as_i64().unwrap();
                    assert!((min..=max).contains(&i), "{name}");
                }
                ParamKind::ColorIndex => assert!(v.as_u64().is_some_and(|i| i < 256)),
                ParamKind::Choice(words) => assert!(words.contains(&v.as_str().unwrap())),
                other => panic!("{name}: settings do not use {other:?}"),
            }
        }
        assert_eq!(&DITHERS[1..], crate::texture::Pattern::NAMES);
    }
}
