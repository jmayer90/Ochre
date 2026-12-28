//! The command registry: every command Ochre has, described once.
//!
//! The command-line runner, the MCP server and (later) the window, its
//! menus and shortcuts all reach the document through these commands. Each
//! command has a name, a one-line summary and typed parameters; MCP tool
//! definitions are generated from the same table.

use serde_json::{Map, Value, json};

use crate::animation::Direction;
use crate::color::PRESETS;
use crate::document::{ANCHORS, Blend, MAX_LAYERS, MAX_REFERENCE_SCALE};
use crate::render::MAX_ZOOM;
use crate::session::{AnimationChange, Colors, FrameEdit};
use crate::shapes::{MAX_BRUSH, Point, TipShape};
use crate::terrain::{Layout, MAX_TERRAINS, PLACES, TerrainKind};
use crate::{Bounds, Error, MAX_SIDE, Rgba};

/// The kinds of value a parameter takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    Integer {
        min: i64,
        max: i64,
    },
    Boolean,
    Text,
    /// A palette index, 0 to 255; checked against the palette when run.
    ColorIndex,
    /// A list of `[x, y]` pairs.
    Points,
    /// A colour written `#rrggbb` or `#rrggbbaa`.
    Hex,
    /// A list of such colours.
    HexList,
    /// One of a fixed set of words.
    Choice(&'static [&'static str]),
    /// A number from 0 to `max` in steps of a half, such as 3 or 3.5.
    Half {
        max: i64,
    },
    /// Any number from `min` to `max`, such as -1.5 or 33.3.
    Number {
        min: i64,
        max: i64,
    },
}

/// One parameter of a command.
#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: ParamKind,
    pub required: bool,
    pub summary: &'static str,
}

/// One command: its name, what it does, and its parameters.
#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub name: &'static str,
    pub summary: &'static str,
    pub params: &'static [ParamSpec],
    pub effect: Effect,
}

/// What running a command can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Only looks: the document, history and files are untouched.
    ReadOnly,
    /// Changes the document's pixels or palette (and so the picture).
    EditsDocument,
    /// Changes something else: undo grouping, or a file on disk.
    Other,
}

/// An option every command that edits the document takes, through
/// [`crate::Session::run`]: `"view": true` returns a view of the whole canvas
/// after the change, so drawing and looking is one step.
pub const VIEW_AFTER: &str = "view";

/// Coordinates may lie off the canvas (shapes are clipped), within reason.
const COORD_LIMIT: i64 = 65_536;
const MAX_POINTS: usize = 65_536;
/// The most values `read_pixels` returns at once.
pub const MAX_READ: u32 = 16_384;

const COORD: ParamKind = ParamKind::Integer {
    min: -COORD_LIMIT,
    max: COORD_LIMIT,
};
const SIDE: ParamKind = ParamKind::Integer {
    min: 1,
    max: MAX_SIDE as i64,
};
const ZOOM: ParamKind = ParamKind::Integer {
    min: 1,
    max: MAX_ZOOM as i64,
};
const LAYER_INDEX: ParamKind = ParamKind::Integer {
    min: 0,
    max: MAX_LAYERS as i64 - 1,
};
const OPACITY: ParamKind = ParamKind::Integer { min: 0, max: 255 };
const GROUP_INDEX: ParamKind = ParamKind::Integer {
    min: 0,
    max: MAX_LAYERS as i64 - 1,
};

const BRUSH_SIZE: ParamSpec = opt(
    "size",
    ParamKind::Integer {
        min: 1,
        max: MAX_BRUSH as i64,
    },
    "Brush size in pixels across, 1 to 64. Default 1. Odd sizes centre on each point; even sizes put the extra pixel right and below.",
);
const BRUSH_SHAPE: ParamSpec = opt(
    "shape",
    ParamKind::Choice(TipShape::NAMES),
    "Brush tip, \"round\" or \"square\". Default round. Matters from size 3 up.",
);

const ONLY: ParamSpec = opt(
    "only",
    ParamKind::ColorIndex,
    "Change only pixels that are this palette index now, leaving every other colour alone (colour replace).",
);

const DENSITY: ParamSpec = opt(
    "density",
    ParamKind::Integer { min: 1, max: 100 },
    "Texture: the share of pixels drawn, in percent. Default 100. Which pixels depends on their place and \"seed\", so the same command repeats exactly.",
);
const SCATTER: ParamSpec = opt(
    "scatter",
    ParamKind::Integer {
        min: 0,
        max: crate::texture::MAX_SCATTER as i64,
    },
    "Texture: how far, in pixels, each dab may wander from its place. Default 0.",
);
const SEED: ParamSpec = opt(
    "seed",
    ParamKind::Integer {
        min: 0,
        max: u32::MAX as i64,
    },
    "Texture: picks the pixels density keeps and where scatter moves each dab. Default 0; another seed gives another texture.",
);
const DITHER: ParamSpec = opt(
    "dither",
    ParamKind::Choice(crate::texture::Pattern::NAMES),
    "Texture: draw in a pattern lined up with the canvas, so separate strokes join: \"checker\" (half), \"quarter\", \"three_quarters\", \"eighth\", \"rows\", \"columns\" or \"diagonal\". The colour goes on the pattern's pixels.",
);
const DITHER_COLOR: ParamSpec = opt(
    "dither_color",
    ParamKind::ColorIndex,
    "Texture: the colour for the pixels off the dither pattern. Leave out to leave them as they are.",
);

const IN_TILE: ParamSpec = opt(
    "in_tile",
    ParamKind::Boolean,
    "On a tiled document, change only pixels in the tile where the command starts (its first point, or a shape's top-left corner). Default false.",
);

const HALF: ParamKind = ParamKind::Half {
    max: crate::MAX_SIDE as i64,
};
const SCALE: ParamKind = ParamKind::Number { min: -64, max: 64 };
const ANGLE: ParamKind = ParamKind::Number {
    min: -3600,
    max: 3600,
};
const SPOT: ParamKind = ParamKind::Number {
    min: -2 * crate::MAX_SIDE as i64,
    max: 2 * crate::MAX_SIDE as i64,
};
const TILE_SIDE: ParamKind = ParamKind::Integer {
    min: 1,
    max: crate::tiles::MAX_TILE_SIDE as i64,
};
const TILE_INDEX: ParamKind = ParamKind::Integer {
    min: 0,
    max: crate::tiles::MAX_TILES as i64 - 1,
};
const TURNS: ParamSpec = opt(
    "turns",
    ParamKind::Integer { min: 0, max: 3 },
    "Clockwise quarter turns, 0 to 3. Default 0. Tiles that are not square take only 0 or 2.",
);
const MIRRORED: ParamSpec = opt(
    "mirrored",
    ParamKind::Boolean,
    "Mirror left to right before turning. Default false.",
);
const ANIMATION: ParamSpec = req("name", ParamKind::Text, "The animation's name.");
const FRAMES: ParamKind = ParamKind::Integer {
    min: 1,
    max: crate::animation::MAX_FRAMES as i64,
};
const FRAME: ParamKind = ParamKind::Integer {
    min: 0,
    max: crate::animation::MAX_FRAMES as i64 - 1,
};
const FRAME_TIME: ParamKind = ParamKind::Integer {
    min: 1,
    max: crate::animation::MAX_FRAME_MS as i64,
};
const SPEED: ParamKind = ParamKind::Integer {
    min: 1,
    max: crate::animation::MAX_SPEED as i64,
};
const DIRECTION: ParamKind = ParamKind::Choice(crate::animation::Direction::NAMES);
const COLORS: ParamSpec = opt(
    "colors",
    ParamKind::Choice(crate::session::Colors::NAMES),
    "\"own\" (the default): the picture's colours become the palette (at most 256). \"current\": each colour becomes the nearest of the current palette, and the result says how many changed.",
);
const TERRAIN_SET: ParamSpec = req("set", ParamKind::Text, "The terrain set's name.");
const TERRAIN_NUMBER: ParamKind = ParamKind::Integer {
    min: 0,
    max: MAX_TERRAINS as i64,
};
/// One parameter per place of a terrain tile, in Tiled's order and then
/// the centre.
const TERRAIN_PLACES: [ParamSpec; 9] = {
    const fn place(name: &'static str) -> ParamSpec {
        opt(
            name,
            TERRAIN_NUMBER,
            "Terrain number here (0 for none). Default: as it was.",
        )
    }
    [
        place(PLACES[0]),
        place(PLACES[1]),
        place(PLACES[2]),
        place(PLACES[3]),
        place(PLACES[4]),
        place(PLACES[5]),
        place(PLACES[6]),
        place(PLACES[7]),
        place(PLACES[8]),
    ]
};
const SLOT_X: ParamSpec = opt("x", COORD, "A pixel in the slot (canvas pixels).");
const SLOT_Y: ParamSpec = opt("y", COORD, "A pixel in the slot (canvas pixels).");

const REMAP: ParamSpec = opt(
    "remap",
    ParamKind::Boolean,
    "Give each pixel the nearest colour of the new palette, so the picture changes as little as possible. Default false: pixels keep their numbers.",
);

/// How `sort_palette` orders colours.
pub const SORT_BY: &[&str] = &["hue", "lightness"];

/// Selection modes, and how the new pixels combine with the selection.
pub const SELECT_MODES: &[&str] = &["replace", "add", "subtract"];
const SELECT_MODE: ParamSpec = opt(
    "mode",
    ParamKind::Choice(SELECT_MODES),
    "\"replace\" (the default) selects just these pixels; \"add\" adds them to the selection; \"subtract\" takes them out of it.",
);

const STEPS: ParamSpec = opt(
    "steps",
    ParamKind::Integer {
        min: 1,
        max: 1_000_000,
    },
    "How many steps. Default 1. Stops early, without an error, when there are no more.",
);

const LAYER: ParamSpec = opt(
    "layer",
    LAYER_INDEX,
    "Layer index, 0 at the bottom. Default: the current layer.",
);

const fn req(name: &'static str, kind: ParamKind, summary: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        required: true,
        summary,
    }
}

pub(crate) const fn opt(name: &'static str, kind: ParamKind, summary: &'static str) -> ParamSpec {
    ParamSpec {
        name,
        kind,
        required: false,
        summary,
    }
}

const COLOR: ParamSpec = req(
    "color",
    ParamKind::ColorIndex,
    "Palette index to draw with. In the starter palette 0 is transparent, so 0 erases.",
);

const REGION: [ParamSpec; 4] = [
    opt(
        "x",
        COORD,
        "Region left edge. Give all four of x, y, width, height, or none for the whole canvas.",
    ),
    opt("y", COORD, "Region top edge."),
    opt("width", SIDE, "Region width."),
    opt("height", SIDE, "Region height."),
];

/// What `resize_tiles` does with the pixels.
pub const TILE_CONTENT: &[&str] = &["keep", "scale"];

/// Every command, in the order they are listed to users and agents.
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "new_document",
        effect: Effect::EditsDocument,
        summary: "Start a new blank document (every pixel colour 0). Clears undo history.",
        params: &[
            req("width", SIDE, "Canvas width in pixels."),
            req("height", SIDE, "Canvas height in pixels."),
            opt(
                "palette",
                ParamKind::HexList,
                "Palette colours; defaults to the starter palette (0 transparent, then 15 plain colours).",
            ),
            opt(
                "preset",
                ParamKind::Choice(PRESETS),
                "A ready-made palette instead of \"palette\": \"starter\" (the default), \"black_and_white\", \"greys_4\" or \"greys_16\", each with transparent colour 0 first.",
            ),
            opt(
                "tile_width",
                TILE_SIDE,
                "Make a tiled document with tiles this wide; the canvas must be a whole number of tiles. Give tile_height too.",
            ),
            opt("tile_height", TILE_SIDE, "The tiles' height."),
            opt(
                "frames",
                FRAMES,
                "Make an animated sprite: an animation named \"Animation 1\" over the first this many tiles, read along the rows. Needs the tile size, and a canvas with at least that many tiles (for a strip, width = tile_width x frames).",
            ),
        ],
    },
    CommandSpec {
        name: "resize_canvas",
        effect: Effect::EditsDocument,
        summary: "Change the canvas size. Every layer keeps its pixels where the anchor says; new pixels are colour 0 and pixels that fall outside are cut off. Undoable.",
        params: &[
            req("width", SIDE, "New width in pixels."),
            req("height", SIDE, "New height in pixels."),
            opt(
                "anchor",
                ParamKind::Choice(ANCHORS),
                "Where the old picture sits: \"top_left\", \"top\", \"top_right\", \"left\", \"centre\" (the default), \"right\", \"bottom_left\", \"bottom\" or \"bottom_right\".",
            ),
        ],
    },
    CommandSpec {
        name: "duplicate_document",
        effect: Effect::Other,
        summary: "Carry on in an untitled copy of the document, with its undo history; the file it came from is left as it was last saved. The next save asks for a path.",
        params: &[],
    },
    CommandSpec {
        name: "settings",
        effect: Effect::ReadOnly,
        summary: "Read the editor's settings: the tool and its options, the colours, what the view shows, the open panel tabs and the Settings window's choices. With the Ochre window open they are the window's; otherwise this session's own copy. set_settings changes them.",
        params: &[],
    },
    CommandSpec {
        name: "set_settings",
        effect: Effect::Other,
        summary: "Change any of the editor's settings (give only those to change). With the Ochre window open the window takes them at once, as if chosen there; headless the session keeps them, so a command file replays the same. Never an undo step, never an unsaved change.",
        params: crate::settings::SETTINGS,
    },
    CommandSpec {
        name: "keys",
        effect: Effect::ReadOnly,
        summary: "List the Ochre window's keyboard shortcuts in use: each keys and what they do, from the built-in table changed by the keymap file (keys.txt in the settings folder).",
        params: &[],
    },
    CommandSpec {
        name: "set_key",
        effect: Effect::Other,
        summary: "Change a keyboard shortcut by writing it to the keymap file (keys.txt), as if edited by hand; the Ochre window takes it at once. Keys given here replace whatever used them before; an action keeps any other keys it has (keys \"none\" takes them all away first).",
        params: &[
            req(
                "keys",
                ParamKind::Text,
                "Ctrl, Shift and a key joined with +, such as \"Ctrl+Shift+H\", \"F6\" or \"[\". \"none\" takes all of the action's keys away.",
            ),
            req(
                "to",
                ParamKind::Text,
                "An action's name (keys lists them), or \"run\" and a command with its arguments as JSON, such as \"run flip {\\\"direction\\\": \\\"horizontal\\\"}\".",
            ),
        ],
    },
    CommandSpec {
        name: "switch_document",
        effect: Effect::Other,
        summary: "With the Ochre window open and several documents in tabs, bring one to the front: later commands act on it. Give its tab's index (0 is the leftmost) or its name; info lists the open documents. Without the window there is only one document.",
        params: &[
            opt(
                "index",
                ParamKind::Integer { min: 0, max: 255 },
                "The tab, counted from 0 at the left.",
            ),
            opt(
                "name",
                ParamKind::Text,
                "The document's name, as info lists it.",
            ),
        ],
    },
    CommandSpec {
        name: "set_palette",
        effect: Effect::EditsDocument,
        summary: "Replace the whole palette, from colours or a preset (with its ramps; colours alone bring none). Pixels keep their indices, so their colours change, unless remap is true.",
        params: &[
            opt(
                "colors",
                ParamKind::HexList,
                "1 to 256 colours, #rrggbb or #rrggbbaa. Give this or preset.",
            ),
            opt(
                "preset",
                ParamKind::Choice(PRESETS),
                "A palette Ochre makes, with its ramps: \"starter\", \"black_and_white\", \"greys_4\", \"greys_16\" or \"ramps_48\" (8 hue ramps and a grey one).",
            ),
            REMAP,
        ],
    },
    CommandSpec {
        name: "import_palette",
        effect: Effect::EditsDocument,
        summary: "Replace the palette with one read from a file: a picture (.png, its colours in the order they appear, at most 256), a .hex list or a GIMP .gpl palette. Pixels keep their indices unless remap is true.",
        params: &[req("path", ParamKind::Text, "File to read."), REMAP],
    },
    CommandSpec {
        name: "export_palette",
        effect: Effect::Other,
        summary: "Write the palette to a file: .png (a strip, one pixel per colour), .hex (one rrggbb per line) or .gpl (GIMP).",
        params: &[req("path", ParamKind::Text, "File to write.")],
    },
    CommandSpec {
        name: "add_color",
        effect: Effect::EditsDocument,
        summary: "Add a colour to the palette. The picture does not change: pixels after the new colour are renumbered.",
        params: &[
            req("hex", ParamKind::Hex, "The colour, #rrggbb or #rrggbbaa."),
            opt(
                "at",
                ParamKind::Integer { min: 0, max: 255 },
                "Where it goes, pushing later colours along. Default: the end.",
            ),
        ],
    },
    CommandSpec {
        name: "delete_color",
        effect: Effect::EditsDocument,
        summary: "Take a colour out of the palette. Pixels are renumbered so the picture does not change; pixels using the colour itself need replace_with.",
        params: &[
            req("index", ParamKind::ColorIndex, "The colour to delete."),
            opt(
                "replace_with",
                ParamKind::ColorIndex,
                "The colour its pixels become (counted before the delete). Needed only when pixels use it.",
            ),
        ],
    },
    CommandSpec {
        name: "move_color",
        effect: Effect::EditsDocument,
        summary: "Move a palette colour to another place; pixels are renumbered so the picture does not change.",
        params: &[
            req("from", ParamKind::ColorIndex, "The colour to move."),
            req("to", ParamKind::ColorIndex, "Where it ends up."),
        ],
    },
    CommandSpec {
        name: "replace_color",
        effect: Effect::EditsDocument,
        summary: "Change every pixel of one colour to another, on every layer. The palette stays as it is.",
        params: &[
            req("from", ParamKind::ColorIndex, "The colour to replace."),
            req("to", ParamKind::ColorIndex, "The colour it becomes."),
        ],
    },
    CommandSpec {
        name: "sort_palette",
        effect: Effect::EditsDocument,
        summary: "Sort palette colours by hue or by lightness; pixels are renumbered so the picture does not change. Fully transparent colours stay first. Ramps whose order changes are unmarked.",
        params: &[
            req(
                "by",
                ParamKind::Choice(SORT_BY),
                "\"hue\" (greys first, darkest to lightest, then by hue) or \"lightness\".",
            ),
            opt(
                "from",
                ParamKind::ColorIndex,
                "First colour to sort. Default 0.",
            ),
            opt(
                "to",
                ParamKind::ColorIndex,
                "Last colour to sort. Default the last.",
            ),
        ],
    },
    CommandSpec {
        name: "merge_duplicate_colors",
        effect: Effect::EditsDocument,
        summary: "Remove colours that repeat an earlier one exactly, moving their pixels to the earlier one.",
        params: &[],
    },
    CommandSpec {
        name: "add_gradient",
        effect: Effect::EditsDocument,
        summary: "Add colours stepping evenly from one palette colour to another (mixed in OKLab), beside the first, and mark the run as a ramp, dark to light: after `from` when it is the darker, before it when it is the lighter. The picture does not change: later pixels are renumbered. One undo step.",
        params: &[
            req(
                "from",
                ParamKind::ColorIndex,
                "The colour the gradient starts from (the primary).",
            ),
            req(
                "to",
                ParamKind::ColorIndex,
                "The colour it goes toward (the secondary).",
            ),
            opt(
                "steps",
                ParamKind::Integer {
                    min: 1,
                    max: crate::color::MAX_GRADIENT_STEPS as i64,
                },
                "How many colours to add between them. Default 4.",
            ),
            opt(
                "hue_shift",
                ParamKind::Integer { min: 0, max: 100 },
                "0 to 100: bend the ramp as pixel artists do, shadows toward blue-violet and lights toward yellow. Default 0, a straight mix.",
            ),
        ],
    },
    CommandSpec {
        name: "set_ramp",
        effect: Effect::EditsDocument,
        summary: "Mark neighbouring colours from..to as a ramp, dark to light, for the shading pen; or with ramp false, unmark any ramp they touch.",
        params: &[
            req("from", ParamKind::ColorIndex, "The ramp's darkest colour."),
            req("to", ParamKind::ColorIndex, "The ramp's lightest colour."),
            opt(
                "ramp",
                ParamKind::Boolean,
                "true (the default) marks the ramp; false unmarks.",
            ),
        ],
    },
    CommandSpec {
        name: "set_color",
        effect: Effect::EditsDocument,
        summary: "Change one palette colour. Every pixel using it changes with it.",
        params: &[
            req(
                "index",
                ParamKind::ColorIndex,
                "The palette index to change.",
            ),
            req(
                "hex",
                ParamKind::Hex,
                "The new colour, #rrggbb or #rrggbbaa.",
            ),
        ],
    },
    CommandSpec {
        name: "pixels",
        effect: Effect::EditsDocument,
        summary: "Set individual pixels to one colour, or stamp a brush at each.",
        params: &[
            req("points", ParamKind::Points, "Pixels as [[x, y], ...]."),
            COLOR,
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SCATTER,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "shade",
        effect: Effect::EditsDocument,
        summary: "Shade along a freehand path: each pixel it touches steps one place along its colour's ramp (see set_ramp), once per command. Colours outside ramps stay.",
        params: &[
            req("points", ParamKind::Points, "The path as [[x, y], ...]."),
            opt(
                "lighter",
                ParamKind::Boolean,
                "true (the default) steps towards the light end; false towards the dark.",
            ),
            opt(
                "pixel_perfect",
                ParamKind::Boolean,
                "Drop the corner pixel of L-shaped steps. Default true. Applies at size 1 only.",
            ),
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SCATTER,
            SEED,
            DITHER,
        ],
    },
    CommandSpec {
        name: "stroke",
        effect: Effect::EditsDocument,
        summary: "Draw a freehand stroke through points, joined by straight lines, like a pen.",
        params: &[
            req(
                "points",
                ParamKind::Points,
                "The path as [[x, y], ...]; one point draws a dot.",
            ),
            COLOR,
            opt(
                "pixel_perfect",
                ParamKind::Boolean,
                "Drop the corner pixel of L-shaped steps for a clean 1-pixel line. Default true. Applies at size 1 only.",
            ),
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SCATTER,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "line",
        effect: Effect::EditsDocument,
        summary: "Draw a straight line between two pixels, both ends included.",
        params: &[
            req("x0", COORD, "Start x."),
            req("y0", COORD, "Start y."),
            req("x1", COORD, "End x."),
            req("y1", COORD, "End y."),
            COLOR,
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SCATTER,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "rect",
        effect: Effect::EditsDocument,
        summary: "Draw a rectangle, outline or filled.",
        params: &[
            req("x", COORD, "Left edge."),
            req("y", COORD, "Top edge."),
            req("width", SIDE, "Width in pixels."),
            req("height", SIDE, "Height in pixels."),
            COLOR,
            opt(
                "filled",
                ParamKind::Boolean,
                "Fill it. Default false (outline).",
            ),
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "ellipse",
        effect: Effect::EditsDocument,
        summary: "Draw the ellipse that fits a box, outline or filled. A square box gives a circle.",
        params: &[
            req("x", COORD, "Box left edge."),
            req("y", COORD, "Box top edge."),
            req("width", SIDE, "Box width in pixels."),
            req("height", SIDE, "Box height in pixels."),
            COLOR,
            opt(
                "filled",
                ParamKind::Boolean,
                "Fill it. Default false (outline).",
            ),
            BRUSH_SIZE,
            BRUSH_SHAPE,
            ONLY,
            IN_TILE,
            DENSITY,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "fill",
        effect: Effect::EditsDocument,
        summary: "Flood-fill from a pixel: its connected area of the same colour (side neighbours), or every pixel of that colour.",
        params: &[
            req("x", COORD, "Start x."),
            req("y", COORD, "Start y."),
            COLOR,
            opt(
                "contiguous",
                ParamKind::Boolean,
                "Only the connected area. Default true; false replaces the colour everywhere.",
            ),
            IN_TILE,
            DENSITY,
            SEED,
            DITHER,
            DITHER_COLOR,
        ],
    },
    CommandSpec {
        name: "set_tile_grid",
        effect: Effect::EditsDocument,
        summary: "Cut the canvas into tiles of this size (the canvas must be a whole number of them), or remove the grid when neither size is given. Changing the size removes the tileset and every link to it; the pixels stay. Undoable.",
        params: &[
            opt("tile_width", TILE_SIDE, "Tile width in pixels."),
            opt("tile_height", TILE_SIDE, "Tile height in pixels."),
        ],
    },
    CommandSpec {
        name: "resize_tiles",
        effect: Effect::EditsDocument,
        summary: "Change the tile size and keep every tile, slot link, animation and terrain set. \"keep\" (the default) leaves the pixels their size, placed in each tile by \"anchor\" and padded with colour 0 or cut off; \"scale\" stretches each tile to the new size, nearest pixel. The canvas stays the same number of tiles across and down. One undo step.",
        params: &[
            req("tile_width", TILE_SIDE, "New tile width in pixels."),
            req("tile_height", TILE_SIDE, "New tile height in pixels."),
            opt(
                "content",
                ParamKind::Choice(TILE_CONTENT),
                "\"keep\" (the default) or \"scale\".",
            ),
            opt(
                "anchor",
                ParamKind::Choice(ANCHORS),
                "With \"keep\", where the old pixels sit in each tile: \"top_left\", \"top\", \"top_right\", \"left\", \"centre\" (the default), \"right\", \"bottom_left\", \"bottom\" or \"bottom_right\".",
            ),
        ],
    },
    CommandSpec {
        name: "set_tile_mode",
        effect: Effect::Other,
        summary: "What drawing on a slot linked to a tile does: \"all\" changes the tile and every slot showing it (the default); \"auto\" gives the slot a new tile of its own when the tile is used elsewhere, and changes it in place when not; \"new\" always gives the slot a new tile. Not saved; not undoable.",
        params: &[req(
            "mode",
            ParamKind::Choice(crate::tiles::TileMode::NAMES),
            "\"all\", \"auto\" or \"new\".",
        )],
    },
    CommandSpec {
        name: "set_symmetry",
        effect: Effect::Other,
        summary: "Mirror whatever is drawn across up to four axes crossing at one point: left_right (a vertical axis), top_bottom (a horizontal one), diagonal (running down to the right) and antidiagonal. One axis gives two copies, two give four, a straight and a diagonal axis give eight. Every drawing command and tool draws its copies in the same undo step; fill fills from each mirrored point. Axes left out keep their setting. x and y place the crossing in pixels from the top-left: a whole number is a pixel edge, a half runs through a pixel's middle (diagonals need both whole or both halves). per_tile repeats the axes inside every tile. Saved with the document; not undoable.",
        params: &[
            opt("left_right", ParamKind::Boolean, "Mirror left and right."),
            opt("top_bottom", ParamKind::Boolean, "Mirror top and bottom."),
            opt(
                "diagonal",
                ParamKind::Boolean,
                "Mirror across the diagonal running down to the right.",
            ),
            opt(
                "antidiagonal",
                ParamKind::Boolean,
                "Mirror across the diagonal running up to the right.",
            ),
            opt(
                "x",
                HALF,
                "Where the vertical axis lies, from the left of the canvas (or tile): 16 is the edge between pixels 15 and 16, 15.5 the middle of pixel 15. Give y too.",
            ),
            opt(
                "y",
                HALF,
                "Where the horizontal axis lies, from the top. Give x too.",
            ),
            opt(
                "middle",
                ParamKind::Boolean,
                "Put the axes back in the middle. Default false.",
            ),
            opt(
                "per_tile",
                ParamKind::Boolean,
                "Repeat the axes in every tile of a tiled document, measured from each tile's corner.",
            ),
        ],
    },
    CommandSpec {
        name: "add_tile",
        effect: Effect::EditsDocument,
        summary: "Add the slot holding pixel (x, y) to the tileset and link the slot to it. If the tileset already has a tile showing the same pixels in some orientation, the slot is linked to that instead (unless reuse is false). Undoable.",
        params: &[
            req("x", COORD, "A pixel in the slot."),
            req("y", COORD, "A pixel in the slot."),
            LAYER,
            opt(
                "reuse",
                ParamKind::Boolean,
                "Link to a matching tile, turned or mirrored if need be, rather than add a copy. Default true.",
            ),
        ],
    },
    CommandSpec {
        name: "add_tiles",
        effect: Effect::EditsDocument,
        summary: "Link every unlinked slot in a region (or the whole layer) to the tileset: repeats, including turned and mirrored copies, link to one tile; new pictures become new tiles. Slots with nothing drawn are left alone unless empty is true. Undoable.",
        params: &[
            REGION[0],
            REGION[1],
            REGION[2],
            REGION[3],
            LAYER,
            opt(
                "empty",
                ParamKind::Boolean,
                "Include slots that are all colour 0. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "place_tile",
        effect: Effect::EditsDocument,
        summary: "Put a tileset tile in the slot holding pixel (x, y), turned and mirrored as asked, linking the slot to it; with no tile, clear the slot instead (unlinked, every pixel colour 0). Undoable.",
        params: &[
            opt(
                "tile",
                TILE_INDEX,
                "The tile, counted from 0. Leave out to clear the slot.",
            ),
            req("x", COORD, "A pixel in the slot."),
            req("y", COORD, "A pixel in the slot."),
            TURNS,
            MIRRORED,
            LAYER,
        ],
    },
    CommandSpec {
        name: "paint_tiles",
        effect: Effect::EditsDocument,
        summary: "Paint the slots under the points with tiles picked at random by weight, one undo step: each slot gets one of the tiles, turned or mirrored at random if asked. Without tiles, the mix kept with set_tile_mix. The same seed gives the same result; without one the result says the seed it used.",
        params: &[
            opt(
                "tiles",
                ParamKind::Text,
                "Tiles and weights, such as \"0:3, 1, 5:2\": tile 0 three times as often as tile 1 (a weight is 1 if not given, at most 1000). Default: the document's mix (set_tile_mix).",
            ),
            req(
                "points",
                ParamKind::Points,
                "Canvas points; each slot under one is painted once.",
            ),
            opt(
                "seed",
                ParamKind::Integer {
                    min: 0,
                    max: (1 << 32) - 1,
                },
                "A seed, to repeat a result. Default: a new one, given in the result.",
            ),
            opt(
                "turn",
                ParamKind::Boolean,
                "Turn each tile by a random number of quarter turns (half turns for tiles that are not square). Default: the kept mix's choice, else false.",
            ),
            opt(
                "mirror",
                ParamKind::Boolean,
                "Mirror each tile at random. Default: the kept mix's choice, else false.",
            ),
            LAYER,
        ],
    },
    CommandSpec {
        name: "set_tile_mix",
        effect: Effect::EditsDocument,
        summary: "Keep the random stamp's mix with the document, one undo step: the tiles and weights paint_tiles (and the window's stamp) picks from, and whether they are turned and mirrored at random. It is saved with the document and follows its tiles when they are moved, merged or removed. info shows it under tiles.",
        params: &[
            opt(
                "tiles",
                ParamKind::Text,
                "Tiles and weights, such as \"0:3, 1, 5:2\". Default: the mix's tiles as they are.",
            ),
            opt(
                "clear",
                ParamKind::Boolean,
                "true forgets the mix instead. Default false.",
            ),
            opt(
                "turn",
                ParamKind::Boolean,
                "Turn each tile at random. Default: as it is (false for a new mix).",
            ),
            opt(
                "mirror",
                ParamKind::Boolean,
                "Mirror each tile at random. Default: as it is (false for a new mix).",
            ),
        ],
    },
    CommandSpec {
        name: "unlink_tiles",
        effect: Effect::EditsDocument,
        summary: "Make slots free pixels again, keeping what they show: the slot holding (x, y), the slots touching a region (x, y, width, height), or every slot of the layer when none of these are given. Undoable.",
        params: &[SLOT_X, SLOT_Y, REGION[2], REGION[3], LAYER],
    },
    CommandSpec {
        name: "delete_tile",
        effect: Effect::EditsDocument,
        summary: "Remove a tile from the tileset. Slots that showed it keep their pixels, unlinked; later tiles move down one. Undoable.",
        params: &[req("tile", TILE_INDEX, "The tile, counted from 0.")],
    },
    CommandSpec {
        name: "new_tile",
        effect: Effect::EditsDocument,
        summary: "Add a blank tile (every pixel colour 0) to the end of the tileset, to draw on with tile_pixels or to stamp. The result gives its number. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "duplicate_tile",
        effect: Effect::EditsDocument,
        summary: "Copy a tile to just after it in the tileset; later tiles move up one, and slots, terrain sets and the copy's neighbours follow. Undoable.",
        params: &[req("tile", TILE_INDEX, "The tile to copy, counted from 0.")],
    },
    CommandSpec {
        name: "move_tile",
        effect: Effect::EditsDocument,
        summary: "Move a tile to another place in the tileset; the tiles between shift over, and every slot and terrain set keeps showing the same pictures. Undoable.",
        params: &[
            req("from", TILE_INDEX, "The tile to move, counted from 0."),
            req("to", TILE_INDEX, "Where it goes, counted from 0."),
        ],
    },
    CommandSpec {
        name: "tile_pixels",
        effect: Effect::EditsDocument,
        summary: "Set pixels of a tile itself to one colour, at points in the tile (0, 0 at its top left), whether or not any slot shows it; every slot showing it follows, turned as it is shown. Undoable as one step.",
        params: &[
            req("tile", TILE_INDEX, "The tile, counted from 0."),
            req(
                "points",
                ParamKind::Points,
                "Points in the tile; points outside it are skipped.",
            ),
            COLOR,
        ],
    },
    CommandSpec {
        name: "offset_tile",
        effect: Effect::EditsDocument,
        summary: "Shift a tile's pixels by (dx, dy), wrapping round at its edges, to check and fix seams. Give tile, or a pixel (x, y) in a slot: a linked slot shifts its tile as it shows there; a free slot shifts its own pixels. Every slot showing the tile follows. Undoable.",
        params: &[
            req("dx", COORD, "Pixels to the right (negative: left)."),
            req("dy", COORD, "Pixels down (negative: up)."),
            opt("tile", TILE_INDEX, "The tile, counted from 0."),
            SLOT_X,
            SLOT_Y,
            LAYER,
        ],
    },
    CommandSpec {
        name: "merge_duplicate_tiles",
        effect: Effect::EditsDocument,
        summary: "Find tiles that are the same picture, including turned and mirrored copies, link their slots to the first in the right orientation, and remove the copies. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "remove_unused_tiles",
        effect: Effect::EditsDocument,
        summary: "Remove tiles no slot shows; the rest move down to fill the gaps. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "relink_tiles",
        effect: Effect::EditsDocument,
        summary: "Check slots against the tileset: a slot showing a tile (in any orientation) is linked to it, and a linked slot that no longer shows its tile is unlinked. Adds no tiles. Undoable.",
        params: &[
            opt(
                "layer",
                LAYER_INDEX,
                "Layer index, 0 at the bottom. Default: every layer.",
            ),
            opt(
                "empty",
                ParamKind::Boolean,
                "Also link slots that are all colour 0. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "view_tiles",
        effect: Effect::ReadOnly,
        summary: "See one tile, repeated to check that it tiles without seams, or the whole tileset in rows. Returns an image.",
        params: &[
            opt(
                "tile",
                TILE_INDEX,
                "The tile; leave out for the whole tileset.",
            ),
            opt(
                "repeat",
                ParamKind::Integer { min: 1, max: 5 },
                "Show the tile this many times each way: 3 shows it 3x3. Default 1.",
            ),
            opt(
                "columns",
                ParamKind::Integer { min: 1, max: 64 },
                "Tiles per row for the whole tileset. Default 8.",
            ),
            opt(
                "zoom",
                ZOOM,
                "Screen pixels per pixel. Default: about 512 pixels across.",
            ),
        ],
    },
    CommandSpec {
        name: "add_animation",
        effect: Effect::EditsDocument,
        summary: "Name a run of slots on a tiled document as an animation: frames slots from the one holding pixel (x, y), read left to right and on along the next row. Frames are slots, so a frame linked to a tile changes with it. Each frame shows for frame_time milliseconds; speed (in percent) and direction say how it plays. Saved with the document; undoable.",
        params: &[
            req(
                "name",
                ParamKind::Text,
                "The animation's name, unique in the document.",
            ),
            req("x", COORD, "A pixel in the first frame's slot."),
            req("y", COORD, "A pixel in the first frame's slot."),
            req("frames", FRAMES, "How many frames (slots)."),
            opt(
                "frame_time",
                FRAME_TIME,
                "Each frame's time in milliseconds. Default 100.",
            ),
            opt(
                "speed",
                SPEED,
                "Playing speed in percent: 200 plays twice as fast. Default 100.",
            ),
            opt(
                "direction",
                DIRECTION,
                "\"forward\" (the default), \"reverse\" or \"ping_pong\" (forward, then back).",
            ),
        ],
    },
    CommandSpec {
        name: "set_animation",
        effect: Effect::EditsDocument,
        summary: "Change an animation: rename it, move its first frame to the slot holding (x, y), give it more or fewer frames (new ones take the last frame's time), set every frame's time or one frame's, its speed or its direction. Only the slots it names change, not their pixels. Undoable.",
        params: &[
            ANIMATION,
            opt("rename", ParamKind::Text, "A new name."),
            opt("x", COORD, "A pixel in the new first slot. Give y too."),
            opt("y", COORD, "A pixel in the new first slot. Give x too."),
            opt("frames", FRAMES, "How many frames."),
            opt(
                "frame_time",
                FRAME_TIME,
                "Milliseconds: every frame's time, or only frame's when frame is given.",
            ),
            opt(
                "frame",
                FRAME,
                "The frame whose time frame_time sets, counted from 0.",
            ),
            opt("speed", SPEED, "Playing speed in percent."),
            opt(
                "direction",
                DIRECTION,
                "\"forward\", \"reverse\" or \"ping_pong\".",
            ),
        ],
    },
    CommandSpec {
        name: "delete_animation",
        effect: Effect::EditsDocument,
        summary: "Forget an animation; its frames' pixels stay on the canvas. Undoable.",
        params: &[ANIMATION],
    },
    CommandSpec {
        name: "insert_frame",
        effect: Effect::EditsDocument,
        summary: "Add an empty frame to an animation before frame (or after the last): later frames move along one slot with their pixels and tile links, on every layer. The slot after the last frame must be empty (colour 0, no tile link). Undoable.",
        params: &[
            ANIMATION,
            opt(
                "frame",
                FRAME,
                "Where the new frame goes, counted from 0. Default: after the last.",
            ),
        ],
    },
    CommandSpec {
        name: "duplicate_frame",
        effect: Effect::EditsDocument,
        summary: "Copy a frame (pixels, tile links and time) to just after it; later frames move along one slot. The slot after the last frame must be empty. Undoable.",
        params: &[
            ANIMATION,
            req("frame", FRAME, "The frame to copy, counted from 0."),
        ],
    },
    CommandSpec {
        name: "copy_frame",
        effect: Effect::Other,
        summary: "Copy a frame, every layer's pixels and tile links, to paste over another frame with paste_frame (in this or another animation). The copy lasts while this session does; it is not saved.",
        params: &[
            ANIMATION,
            req("frame", FRAME, "The frame to copy, counted from 0."),
        ],
    },
    CommandSpec {
        name: "paste_frame",
        effect: Effect::EditsDocument,
        summary: "Paste the frame copied with copy_frame over a frame: each layer's pixels in that slot are replaced, layer by layer, and tile links kept where the tile still matches. With nothing copied, nothing changes and it says so. Undoable.",
        params: &[
            ANIMATION,
            req("frame", FRAME, "The frame to paste over, counted from 0."),
        ],
    },
    CommandSpec {
        name: "delete_frame",
        effect: Effect::EditsDocument,
        summary: "Remove a frame from an animation: later frames move back one slot, and the slot that was the last frame is cleared. Undoable.",
        params: &[
            ANIMATION,
            req("frame", FRAME, "The frame to remove, counted from 0."),
        ],
    },
    CommandSpec {
        name: "move_frame",
        effect: Effect::EditsDocument,
        summary: "Move a frame (pixels, tile links and time) to another place in its animation; the frames between shift over. Undoable.",
        params: &[
            ANIMATION,
            req("from", FRAME, "The frame to move, counted from 0."),
            req("to", FRAME, "Where it ends up."),
        ],
    },
    CommandSpec {
        name: "view_animation",
        effect: Effect::ReadOnly,
        summary: "See an animation's frames side by side, left to right. With gif true, the animation itself also comes back as an animated GIF. Returns an image.",
        params: &[
            ANIMATION,
            opt(
                "zoom",
                ZOOM,
                "Screen pixels per pixel. Default: about 512 pixels across.",
            ),
            opt(
                "gif",
                ParamKind::Boolean,
                "Also return the animation as an animated GIF. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "export_gif",
        effect: Effect::Other,
        summary: "Write an animation as an animated GIF that loops forever, frames in play order (direction and speed included), transparent where colours are mostly transparent.",
        params: &[
            req("path", ParamKind::Text, "File to write, such as walk.gif."),
            ANIMATION,
            opt("scale", ZOOM, "Whole-number scale. Default 1."),
        ],
    },
    CommandSpec {
        name: "export_frames",
        effect: Effect::Other,
        summary: "Write each frame of an animation as its own PNG, <name>-00.png, <name>-01.png and so on, in a folder (made if missing).",
        params: &[
            req("folder", ParamKind::Text, "Folder to write into."),
            ANIMATION,
            opt("scale", ZOOM, "Whole-number scale. Default 1."),
        ],
    },
    CommandSpec {
        name: "export_sheet",
        effect: Effect::Other,
        summary: "Write a sprite sheet PNG, one row per animation and its frames left to right, and a JSON file beside it (same name, .json) giving each frame's place, size and time and each animation's direction, speed and play order.",
        params: &[
            req(
                "path",
                ParamKind::Text,
                "PNG file to write, such as hero.png.",
            ),
            opt(
                "name",
                ParamKind::Text,
                "Only this animation. Default: every animation.",
            ),
            opt("scale", ZOOM, "Whole-number scale. Default 1."),
            opt(
                "columns",
                ParamKind::Integer {
                    min: 1,
                    max: crate::animation::MAX_FRAMES as i64,
                },
                "Wrap each animation's frames after this many, going on along the next row. Default: each animation on one row.",
            ),
        ],
    },
    CommandSpec {
        name: "add_terrain_set",
        effect: Effect::EditsDocument,
        summary: "Make a terrain set (Tiled's Wang set) on a tiled document: named terrains, and later the tiles that show them. \"corner\" sets give tiles a terrain at each corner and are painted where slots meet (the dual grid); \"edge\" sets at each edge; \"mixed\" sets at corners, edges and centre (the 47-tile blob), both painted a slot at a time. Then give tiles their terrain with set_terrain_tile, or make a whole set with generate_terrain instead.",
        params: &[
            req(
                "name",
                ParamKind::Text,
                "The set's name, unique in the document.",
            ),
            req(
                "kind",
                ParamKind::Choice(&TerrainKind::NAMES),
                "Which places of a tile have a terrain.",
            ),
            req(
                "terrains",
                ParamKind::Text,
                "The terrains' names, separated by commas, such as \"dirt, grass\"; the first is terrain 1.",
            ),
        ],
    },
    CommandSpec {
        name: "delete_terrain_set",
        effect: Effect::EditsDocument,
        summary: "Remove a terrain set. Its tiles stay in the tileset and on the canvas.",
        params: &[TERRAIN_SET],
    },
    CommandSpec {
        name: "set_terrain_tile",
        effect: Effect::EditsDocument,
        summary: "Give a tile its terrain at some of its places, by terrain number (see info). Places not given stay as they were; a tile left with no terrain leaves the set. Corner sets use the four corners; edge sets the four edges and the centre; mixed sets all nine. The centre is the slot's own terrain, which tells a lone island from the background around it.",
        params: &[
            TERRAIN_SET,
            req("tile", TILE_INDEX, "The tile, counted from 0."),
            TERRAIN_PLACES[0],
            TERRAIN_PLACES[1],
            TERRAIN_PLACES[2],
            TERRAIN_PLACES[3],
            TERRAIN_PLACES[4],
            TERRAIN_PLACES[5],
            TERRAIN_PLACES[6],
            TERRAIN_PLACES[7],
            TERRAIN_PLACES[8],
        ],
    },
    CommandSpec {
        name: "generate_terrain",
        effect: Effect::EditsDocument,
        summary: "Make a whole terrain set of two terrains (the background, 1, and the terrain, 2), or with extend add two more terrains' tiles to a set, from six hand-drawn pieces in the slots from (x, y) on, left to right, on the current layer. \"dual_grid\" (square tiles): the pieces are no terrain, the terrain in the bottom right corner, in the bottom half, in the top left and bottom right corners, everywhere but the top left corner, and everywhere; turned, they make the 16 corner tiles. \"blob\": the pieces are the background, an island of terrain alone, a strip running left to right, a strip running up and down, a cross (all four sides joined, corners open), and the inside; their quarters make the 47 blob tiles plus the background. Tiles identical to ones in the tileset are shared. Touch up the results by drawing on them.",
        params: &[
            req("name", ParamKind::Text, "The new set's name."),
            req(
                "layout",
                ParamKind::Choice(&Layout::NAMES),
                "\"dual_grid\" (16 corner tiles) or \"blob\" (47 tiles and a background).",
            ),
            req("x", COORD, "A pixel in the slot of the first piece."),
            req("y", COORD, "A pixel in the slot of the first piece."),
            opt(
                "terrain",
                ParamKind::Text,
                "The terrain's name. Default: the set's name (needed with extend).",
            ),
            opt(
                "background",
                ParamKind::Text,
                "The background's name. Default \"background\", or with extend the set's terrain 1.",
            ),
            opt(
                "extend",
                ParamKind::Boolean,
                "Add these tiles to the existing set called name (made with the same layout) instead of making one: the background and terrain join its terrains if new, so a set can hold more terrains, generated a pair at a time (dirt and grass, then dirt and water, then grass and water). For the blob the background must be the earlier terrain in the set, as the lower number takes the border. Where three terrains meet in one tile, painting fits only roughly. Default false.",
            ),
            opt(
                "place_x",
                COORD,
                "Also lay the tiles out on the canvas from the slot holding this pixel: 4x4 slots for the dual grid, 8x6 for the blob, all empty. Give with place_y.",
            ),
            opt("place_y", COORD, "See place_x."),
        ],
    },
    CommandSpec {
        name: "paint_terrain",
        effect: Effect::EditsDocument,
        summary: "Paint a terrain at canvas points, one undo step: on a corner set, the nearest point where slots meet; otherwise the slot under each point. The slots around change to the set's tiles that fit their neighbours, turned or mirrored when that fits better (unturned preferred); where a terrain meets a lower-numbered one in a slot-at-a-time set, the lower one takes the border.",
        params: &[
            TERRAIN_SET,
            req(
                "terrain",
                ParamKind::Integer {
                    min: 1,
                    max: MAX_TERRAINS as i64,
                },
                "The terrain's number in the set (see info).",
            ),
            req("points", ParamKind::Points, "Canvas points to paint at."),
            LAYER,
        ],
    },
    CommandSpec {
        name: "import_tiles",
        effect: Effect::EditsDocument,
        summary: "Open a picture (PNG), such as a mock-up or screenshot of a level, as a new tiled document, replacing the current one: padded with colour 0 to whole tiles, then every slot with anything in it linked to a tileset in which each different picture is one tile. Repeats link to it, and so do turned and mirrored copies, in the right orientation (turns only where tiles are square). Exact matches only. Clears undo history.",
        params: &[
            req("path", ParamKind::Text, "The picture to read."),
            req("tile_width", TILE_SIDE, "Tile width in pixels."),
            req("tile_height", TILE_SIDE, "Tile height in pixels."),
            COLORS,
            opt(
                "empty",
                ParamKind::Boolean,
                "Also link slots that are all transparent. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "import_gif",
        effect: Effect::EditsDocument,
        summary: "Open an animated GIF as a new document, replacing the current one: each frame as it shows, side by side in slots the GIF's size (on more rows if need be), named as one animation with the GIF's frame times. Clears undo history.",
        params: &[
            req("path", ParamKind::Text, "The GIF to read."),
            opt(
                "name",
                ParamKind::Text,
                "The animation's name. Default: the file's name.",
            ),
            COLORS,
        ],
    },
    CommandSpec {
        name: "import_tileset",
        effect: Effect::EditsDocument,
        summary: "Add the tiles of a picture (PNG, a whole number of the document's tiles) or of another Ochre document's tileset (.ochre, the same tile size) to the tileset, left to right and down; colours become the nearest of the palette. Tiles of only colour 0 are skipped, and so (with reuse) are tiles the tileset already has in any orientation. Undoable.",
        params: &[
            req(
                "path",
                ParamKind::Text,
                "The picture or .ochre document to read.",
            ),
            opt(
                "reuse",
                ParamKind::Boolean,
                "Skip tiles the tileset already has, turned or mirrored or not. Default true.",
            ),
        ],
    },
    CommandSpec {
        name: "export_tiled",
        effect: Effect::Other,
        summary: "Write the document for the Tiled map editor: the tileset as a .tsx with its picture (<name>-tileset.png) beside it, and each layer's slots as a layer of a .tmx map using it, turned and mirrored slots as Tiled's flip flags. Animations whose frames are all unturned tiles on one layer become Tiled tile animations, in play order. Slots with pixels but no tile are empty in the map, and the result says how many. Give a .tsx path to write only the tileset.",
        params: &[req(
            "path",
            ParamKind::Text,
            "The .tmx map to write (the .tsx and picture go beside it), or a .tsx for the tileset alone.",
        )],
    },
    CommandSpec {
        name: "export_tileset",
        effect: Effect::Other,
        summary: "Write the tileset as a PNG picture, tiles left to right and down.",
        params: &[
            req("path", ParamKind::Text, "File to write."),
            opt(
                "columns",
                ParamKind::Integer { min: 1, max: 256 },
                "Tiles per row. Default 16.",
            ),
            opt("scale", ZOOM, "Whole-number scale. Default 1."),
        ],
    },
    CommandSpec {
        name: "add_layer",
        effect: Effect::EditsDocument,
        summary: "Add an empty layer above the current one and make it current.",
        params: &[opt(
            "name",
            ParamKind::Text,
            "The layer's name. Default \"Layer N\".",
        )],
    },
    CommandSpec {
        name: "delete_layer",
        effect: Effect::EditsDocument,
        summary: "Delete a layer. A document always keeps at least one.",
        params: &[LAYER],
    },
    CommandSpec {
        name: "duplicate_layer",
        effect: Effect::EditsDocument,
        summary: "Copy a layer, placing the copy above it and making it current.",
        params: &[LAYER],
    },
    CommandSpec {
        name: "merge_down",
        effect: Effect::EditsDocument,
        summary: "Merge a layer into the one below: its pixels that are not fully transparent replace the lower layer's. Opacity is not blended in. On a tiled document, slots of the lower layer that change lose their tile links, unless keep_links draws the change into their tiles (so every copy of each tile changes too).",
        params: &[
            LAYER,
            opt(
                "keep_links",
                ParamKind::Boolean,
                "Keep the lower layer's tile links, drawing the merged pixels into its tiles. Default false: changed slots are unlinked.",
            ),
        ],
    },
    CommandSpec {
        name: "add_group",
        effect: Effect::EditsDocument,
        summary: "Make a group of layers and put a layer in it (the current one by default). A group's visibility, opacity, solo and mute apply to its layers; its layers sit together in the stack. Put more layers in with set_layer's \"group\". Returns the group's number. Undoable.",
        params: &[
            opt(
                "name",
                ParamKind::Text,
                "The group's name; \"Group 1\" and so on by default.",
            ),
            LAYER,
        ],
    },
    CommandSpec {
        name: "set_group",
        effect: Effect::EditsDocument,
        summary: "Change a group's name, visibility or opacity (one undo step), solo or mute it, or fold it open or closed in the layers panel (not undone).",
        params: &[
            req("group", GROUP_INDEX, "The group, counted from 0."),
            opt("name", ParamKind::Text, "New name."),
            opt(
                "visible",
                ParamKind::Boolean,
                "Show or hide every layer in it.",
            ),
            opt(
                "opacity",
                OPACITY,
                "0 to 255, multiplied into each layer's own opacity.",
            ),
            opt(
                "solo",
                ParamKind::Boolean,
                "While anything is soloed, only soloed layers and groups show.",
            ),
            opt("mute", ParamKind::Boolean, "Hide its layers for now."),
            opt("open", ParamKind::Boolean, "Unfolded in the layers panel."),
        ],
    },
    CommandSpec {
        name: "delete_group",
        effect: Effect::EditsDocument,
        summary: "Remove a group. Its layers stay where they are, in no group. Undoable.",
        params: &[req("group", GROUP_INDEX, "The group, counted from 0.")],
    },
    CommandSpec {
        name: "move_layer",
        effect: Effect::EditsDocument,
        summary: "Move a layer to another position in the stack.",
        params: &[
            LAYER,
            req(
                "to",
                LAYER_INDEX,
                "The position to move it to, 0 at the bottom.",
            ),
        ],
    },
    CommandSpec {
        name: "select_layer",
        effect: Effect::Other,
        summary: "Make a layer current: drawing, fill and read_pixels act on it. Not an undo step.",
        params: &[req("layer", LAYER_INDEX, "Layer index, 0 at the bottom.")],
    },
    CommandSpec {
        name: "set_layer",
        effect: Effect::EditsDocument,
        summary: "Change a layer's name, visibility, opacity, blend mode or group (one undo step), or solo or mute it (view settings: not undone, not saved).",
        params: &[
            LAYER,
            opt("name", ParamKind::Text, "New name."),
            opt("visible", ParamKind::Boolean, "Show or hide it."),
            opt("opacity", OPACITY, "0 (invisible) to 255 (opaque)."),
            opt(
                "blend",
                ParamKind::Choice(&Blend::NAMES),
                "How its colours mix with the layers below: \"normal\" covers them; \"multiply\", \"darken\" and \"difference\" darken; \"screen\", \"add\" and \"lighten\" lighten.",
            ),
            opt(
                "solo",
                ParamKind::Boolean,
                "While any layer is soloed, only soloed layers show (on the canvas, in views and exports).",
            ),
            opt(
                "mute",
                ParamKind::Boolean,
                "Hide it for now, apart from its visibility.",
            ),
            opt(
                "group",
                ParamKind::Integer {
                    min: -1,
                    max: MAX_LAYERS as i64 - 1,
                },
                "Put it in this group (counted from 0), moving it beside the group's other layers; -1 takes it out of its group.",
            ),
        ],
    },
    CommandSpec {
        name: "undo",
        effect: Effect::EditsDocument,
        summary: "Undo the last edit or transaction, or several.",
        params: &[STEPS],
    },
    CommandSpec {
        name: "redo",
        effect: Effect::EditsDocument,
        summary: "Redo the last undone edit or transaction, or several.",
        params: &[STEPS],
    },
    CommandSpec {
        name: "history",
        effect: Effect::ReadOnly,
        summary: "List the undo steps, oldest first, and the redo steps, next first.",
        params: &[],
    },
    CommandSpec {
        name: "begin_transaction",
        effect: Effect::Other,
        summary: "Group the following edits into one undo step until end_transaction.",
        params: &[req(
            "name",
            ParamKind::Text,
            "The undo step's name, such as \"Lantern outline\".",
        )],
    },
    CommandSpec {
        name: "end_transaction",
        effect: Effect::Other,
        summary: "Close the open transaction, making its edits one undo step.",
        params: &[],
    },
    CommandSpec {
        name: "info",
        effect: Effect::ReadOnly,
        summary: "Describe the document: size, palette, undo and redo, open transaction.",
        params: &[],
    },
    CommandSpec {
        name: "pick",
        effect: Effect::ReadOnly,
        summary: "Pick the colour at a pixel, as a colour picker does: from the current layer, or from the topmost visible layer that is not see-through there.",
        params: &[
            req("x", COORD, "Pixel x."),
            req("y", COORD, "Pixel y."),
            opt(
                "all_layers",
                ParamKind::Boolean,
                "Look through every visible layer from the top. Default false (the current layer only). A pixel no layer covers picks colour 0.",
            ),
            opt(
                "reference",
                ParamKind::Boolean,
                "Pick from the reference picture where it shows at this pixel: its colour and the nearest palette colour. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "read_pixels",
        effect: Effect::ReadOnly,
        summary: "Return a region's palette indices as rows of numbers (at most 16384 values).",
        params: &REGION,
    },
    CommandSpec {
        name: "view_scene",
        effect: Effect::ReadOnly,
        summary: "See the map as the game shows it: at the game's zoom, one screen of it (or a region), under a lighting condition such as day or night. Zoom, screen size and lighting come from the project's ochre-scene.json in the document's folder or a folder above it (placeholders until the project has one; the summary says which and lists the conditions).",
        params: &[
            opt(
                "condition",
                ParamKind::Text,
                "The lighting condition, as the project file names it (such as \"day\" or \"night\"). Default: the file's default.",
            ),
            opt(
                "project",
                ParamKind::Text,
                "Where the project's ochre-scene.json is (the file, or a folder to look in and above), for a document not saved beside it. Default: the document's folder.",
            ),
            REGION[0],
            REGION[1],
            REGION[2],
            REGION[3],
        ],
    },
    CommandSpec {
        name: "view",
        effect: Effect::ReadOnly,
        summary: "Render the canvas, or a region, as an image to look at, on a checkerboard.",
        params: &[
            opt(
                "zoom",
                ZOOM,
                "Screen pixels per canvas pixel. Default: as large as fits 512 pixels, up to 16.",
            ),
            REGION[0],
            REGION[1],
            REGION[2],
            REGION[3],
            opt(
                "grid",
                ParamKind::Boolean,
                "Draw faint lines between pixels (zoom 4 and up). Default false.",
            ),
            opt(
                "palette",
                ParamKind::HexList,
                "Show the picture under these colours instead, as many as the palette has (a palette swap preview). The document is not changed.",
            ),
            opt(
                "reference",
                ParamKind::Boolean,
                "Show the reference picture, if it is visible, one sample per canvas pixel. Default true.",
            ),
        ],
    },
    CommandSpec {
        name: "set_reference",
        effect: Effect::EditsDocument,
        summary: "Show a picture to trace or compare against, under or over the drawing, in full colour. It is never drawn on, exported or flattened, and is saved with the document. Give path to load a PNG (it starts at the top-left corner, full size, half see-through, under the drawing); the other settings change the reference there is. Undoable.",
        params: &[
            opt(
                "path",
                ParamKind::Text,
                "A PNG file to use as the reference.",
            ),
            opt("x", COORD, "Where its left edge sits, in canvas pixels."),
            opt("y", COORD, "Where its top edge sits, in canvas pixels."),
            opt(
                "scale",
                ParamKind::Integer {
                    min: 1,
                    max: MAX_REFERENCE_SCALE as i64,
                },
                "Its size in percent: 100 is one of its pixels per canvas pixel.",
            ),
            opt("opacity", OPACITY, "0 (invisible) to 255 (opaque)."),
            opt(
                "above",
                ParamKind::Boolean,
                "Show it over the drawing (true) or under it (false).",
            ),
            opt("visible", ParamKind::Boolean, "Show or hide it."),
            opt(
                "fit",
                ParamKind::Boolean,
                "Scale and centre it to fit the canvas (before x, y and scale apply).",
            ),
        ],
    },
    CommandSpec {
        name: "clear_reference",
        effect: Effect::EditsDocument,
        summary: "Remove the reference picture. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "select_rect",
        effect: Effect::EditsDocument,
        summary: "Select a rectangle of pixels. While anything is selected, drawing, fill and clear change only selected pixels. Undoable.",
        params: &[
            req("x", COORD, "Left edge."),
            req("y", COORD, "Top edge."),
            req("width", SIDE, "Width in pixels."),
            req("height", SIDE, "Height in pixels."),
            SELECT_MODE,
        ],
    },
    CommandSpec {
        name: "select_color",
        effect: Effect::EditsDocument,
        summary: "Select pixels of the colour at a point on the current layer (the magic wand). Undoable.",
        params: &[
            req("x", COORD, "Column of the pixel whose colour to select."),
            req("y", COORD, "Row of that pixel."),
            opt(
                "contiguous",
                ParamKind::Boolean,
                "Only pixels joined to it side by side (default true); false selects that colour everywhere on the layer.",
            ),
            SELECT_MODE,
        ],
    },
    CommandSpec {
        name: "select_all",
        effect: Effect::EditsDocument,
        summary: "Select the whole canvas. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "select_none",
        effect: Effect::EditsDocument,
        summary: "Select nothing, so drawing reaches the whole canvas again. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "invert_selection",
        effect: Effect::EditsDocument,
        summary: "Select every pixel that is not selected, and none that are. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "move_selection",
        effect: Effect::EditsDocument,
        summary: "Move the selected pixels of the current layer (the whole layer when nothing is selected) by dx, dy; the selection moves with them. They leave colour 0 behind, and their fully transparent pixels let what is underneath show. One undo step.",
        params: &[
            req("dx", COORD, "Pixels to the right (negative: left)."),
            req("dy", COORD, "Pixels down (negative: up)."),
        ],
    },
    CommandSpec {
        name: "flip",
        effect: Effect::EditsDocument,
        summary: "Flip the selected pixels of the current layer (or the whole layer) within their bounding box; the selection flips too. Undoable.",
        params: &[req(
            "direction",
            ParamKind::Choice(&["horizontal", "vertical"]),
            "\"horizontal\" mirrors left to right; \"vertical\" top to bottom.",
        )],
    },
    CommandSpec {
        name: "rotate",
        effect: Effect::EditsDocument,
        summary: "Turn the selected pixels of the current layer (or the whole layer) a quarter turn clockwise about their middle; the selection turns too. Pixels turned off the canvas are lost. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "transform",
        effect: Effect::EditsDocument,
        summary: "Scale and turn the selected pixels of the current layer (the whole layer when nothing is selected) by any amount, about a pivot, then move them; the selection follows. No new colours appear: scaling repeats or drops pixels, and turning by an angle that is not a right angle smooths diagonal edges first so lines stay clean. Pixels that end up off the canvas are lost. One undo step.",
        params: &[
            opt(
                "scale_x",
                SCALE,
                "How many times wider, such as 2 or 0.5; negative mirrors. Default 1.",
            ),
            opt(
                "scale_y",
                SCALE,
                "How many times taller; negative flips. Default 1.",
            ),
            opt("angle", ANGLE, "Degrees to turn clockwise. Default 0."),
            opt(
                "cx",
                SPOT,
                "The pivot's x, on pixel edges (the middle of pixels 0 to 3 is 2). Default: the middle of the selection.",
            ),
            opt(
                "cy",
                SPOT,
                "The pivot's y. Default: the middle of the selection.",
            ),
            opt(
                "dx",
                SPOT,
                "Then move this many pixels right (negative: left). Default 0.",
            ),
            opt("dy", SPOT, "Then move this many pixels down. Default 0."),
        ],
    },
    CommandSpec {
        name: "copy",
        effect: Effect::Other,
        summary: "Copy the selected pixels (or the whole layer) to Ochre's clipboard.",
        params: &[opt(
            "merged",
            ParamKind::Boolean,
            "Copy what all visible layers show together, not just the current layer. Default false.",
        )],
    },
    CommandSpec {
        name: "cut",
        effect: Effect::EditsDocument,
        summary: "Copy the selected pixels of the current layer, then set them to colour 0. Needs a selection. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "paste",
        effect: Effect::EditsDocument,
        summary: "Paste the clipboard onto the current layer and select what was pasted. Its fully transparent pixels let what is underneath show. Colours missing from the palette become the nearest palette colour. Undoable.",
        params: &[
            opt("x", COORD, "Left edge. Default: where it was copied from."),
            opt("y", COORD, "Top edge. Default: where it was copied from."),
        ],
    },
    CommandSpec {
        name: "clear",
        effect: Effect::EditsDocument,
        summary: "Set the selected pixels of the current layer to colour 0. Needs a selection. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "crop_to_selection",
        effect: Effect::EditsDocument,
        summary: "Cut the canvas down to the rectangle around the selection, on every layer, and select nothing. Undoable.",
        params: &[],
    },
    CommandSpec {
        name: "export_png",
        effect: Effect::Other,
        summary: "Write the canvas to a PNG file, transparent where colours are transparent.",
        params: &[
            req("path", ParamKind::Text, "File to write."),
            opt("scale", ZOOM, "Whole-number scale. Default 1."),
            opt(
                "hidden_layers",
                ParamKind::Boolean,
                "Include hidden layers too. Default false: the picture as shown.",
            ),
            opt(
                "selection",
                ParamKind::Boolean,
                "Export only the rectangle around the selection, transparent where nothing is selected. Default false.",
            ),
        ],
    },
    CommandSpec {
        name: "save",
        effect: Effect::Other,
        summary: "Save the document as an .ochre file: palette, layers and all.",
        params: &[opt(
            "path",
            ParamKind::Text,
            "File to write, such as art/lantern.ochre. Default: where it was last opened or saved.",
        )],
    },
    CommandSpec {
        name: "open",
        effect: Effect::EditsDocument,
        summary: "Open an .ochre file, a PNG as a new untitled document (its colours become the palette, at most 256), or an animated GIF as an animation (as import_gif does), replacing the current document. Clears undo history.",
        params: &[req(
            "path",
            ParamKind::Text,
            "File to open: .ochre, or .png or .gif to import.",
        )],
    },
];

/// Looks up a command by name.
pub fn spec(name: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|c| c.name == name)
}

impl CommandSpec {
    /// The command's parameters as a JSON Schema object, as MCP expects.
    pub fn input_schema(&self) -> Value {
        let mut properties = Map::new();
        for p in self.params {
            let mut schema = match p.kind {
                ParamKind::Integer { min, max } => {
                    json!({ "type": "integer", "minimum": min, "maximum": max })
                }
                ParamKind::Boolean => json!({ "type": "boolean" }),
                ParamKind::Text => json!({ "type": "string" }),
                ParamKind::ColorIndex => json!({ "type": "integer", "minimum": 0, "maximum": 255 }),
                ParamKind::Points => json!({
                    "type": "array",
                    "items": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "minItems": 2,
                        "maxItems": 2
                    },
                    "minItems": 1
                }),
                ParamKind::Hex => json!({ "type": "string", "pattern": HEX_PATTERN }),
                ParamKind::HexList => json!({
                    "type": "array",
                    "items": { "type": "string", "pattern": HEX_PATTERN },
                    "minItems": 1,
                    "maxItems": 256
                }),
                ParamKind::Choice(words) => json!({ "type": "string", "enum": words }),
                ParamKind::Half { max } => {
                    json!({ "type": "number", "minimum": 0, "maximum": max, "multipleOf": 0.5 })
                }
                ParamKind::Number { min, max } => {
                    json!({ "type": "number", "minimum": min, "maximum": max })
                }
            };
            schema["description"] = json!(p.summary);
            properties.insert(p.name.to_owned(), schema);
        }
        if self.effect == Effect::EditsDocument {
            properties.insert(
                VIEW_AFTER.to_owned(),
                json!({
                    "type": "boolean",
                    "description": "Also return an image of the whole canvas after this change. Default false."
                }),
            );
        }
        let required: Vec<&str> = self
            .params
            .iter()
            .filter(|p| p.required)
            .map(|p| p.name)
            .collect();
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        })
    }
}

const HEX_PATTERN: &str = "^#?([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$";

/// How a drawing command lays down pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ink {
    /// The palette index to draw with.
    pub color: u8,
    /// Brush size, 1 to [`MAX_BRUSH`] pixels across.
    pub size: u32,
    pub shape: TipShape,
    /// Change only pixels that are this index before the command.
    pub only: Option<u8>,
    /// Shading instead of drawing: each pixel steps one place along its
    /// colour's ramp, lighter (`Some(true)`) or darker, and `color` is not
    /// used. Colours outside ramps stay as they are.
    pub shade: Option<bool>,
    /// On a tiled document, change only pixels in the tile where the
    /// command starts.
    pub in_tile: bool,
    /// Density, scatter and dither.
    pub texture: crate::texture::Texture,
}

impl Ink {
    /// Plain drawing in `color` with a 1-pixel brush.
    pub fn color(color: u8) -> Self {
        Self {
            color,
            size: 1,
            shape: TipShape::Round,
            only: None,
            shade: None,
            in_tile: false,
            texture: crate::texture::Texture::default(),
        }
    }
}

/// A parsed, ready-to-run command.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    NewDocument {
        width: u32,
        height: u32,
        palette: Option<Vec<Rgba>>,
        preset: Option<&'static str>,
        tiles: Option<(u32, u32)>,
        /// An animated sprite: an animation over the first this many slots.
        frames: Option<usize>,
    },
    ResizeCanvas {
        width: u32,
        height: u32,
        anchor: usize,
    },
    DuplicateDocument,
    /// Read the settings.
    Settings,
    /// Change these settings, already checked.
    SetSettings(Map<String, Value>),
    /// List the keyboard shortcuts (the `ochre` program answers).
    Keys,
    /// Bind keys in the keymap file (the `ochre` program answers).
    SetKey {
        keys: String,
        to: String,
    },
    SwitchDocument {
        index: Option<usize>,
        name: Option<String>,
    },
    SetPalette {
        colors: Option<Vec<Rgba>>,
        preset: Option<&'static str>,
        remap: bool,
    },
    ImportPalette {
        path: String,
        remap: bool,
    },
    ExportPalette {
        path: String,
    },
    AddColor {
        color: Rgba,
        at: Option<u8>,
    },
    DeleteColor {
        index: u8,
        replace_with: Option<u8>,
    },
    MoveColor {
        from: u8,
        to: u8,
    },
    ReplaceColor {
        from: u8,
        to: u8,
    },
    SortPalette {
        by_hue: bool,
        from: Option<u8>,
        to: Option<u8>,
    },
    MergeDuplicateColors,
    AddGradient {
        from: u8,
        to: u8,
        steps: u32,
        hue_shift: u32,
    },
    SetRamp {
        from: u8,
        to: u8,
        on: bool,
    },
    Shade {
        points: Vec<Point>,
        pixel_perfect: bool,
        ink: Ink,
    },
    SetColor {
        index: u8,
        color: Rgba,
    },
    Pixels {
        points: Vec<Point>,
        ink: Ink,
    },
    Stroke {
        points: Vec<Point>,
        pixel_perfect: bool,
        ink: Ink,
    },
    Line {
        from: Point,
        to: Point,
        ink: Ink,
    },
    Rect {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        filled: bool,
        ink: Ink,
    },
    Ellipse {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        filled: bool,
        ink: Ink,
    },
    Fill {
        x: i32,
        y: i32,
        color: u8,
        contiguous: bool,
        in_tile: bool,
        texture: crate::texture::Texture,
    },
    SetTileGrid {
        size: Option<(u32, u32)>,
    },
    /// `anchor` indexes [`ANCHORS`]; it is ignored when `scale`.
    ResizeTiles {
        width: u32,
        height: u32,
        scale: bool,
        anchor: usize,
    },
    SetTileMode {
        mode: crate::tiles::TileMode,
    },
    /// Changes the axes given; `centre` is in half pixels, `middle` puts
    /// it back in the middle.
    SetSymmetry {
        left_right: Option<bool>,
        top_bottom: Option<bool>,
        diagonal: Option<bool>,
        antidiagonal: Option<bool>,
        centre: Option<(i32, i32)>,
        middle: bool,
        per_tile: Option<bool>,
    },
    AddTile {
        x: i32,
        y: i32,
        layer: Option<usize>,
        reuse: bool,
    },
    AddTiles {
        region: Option<Bounds>,
        layer: Option<usize>,
        empty: bool,
    },
    PlaceTile {
        tile: Option<usize>,
        x: i32,
        y: i32,
        orient: crate::tiles::Orient,
        layer: Option<usize>,
    },
    PaintTiles {
        tiles: Option<String>,
        points: Vec<Point>,
        seed: Option<u64>,
        turn: Option<bool>,
        mirror: Option<bool>,
        layer: Option<usize>,
    },
    SetTileMix {
        tiles: Option<String>,
        clear: bool,
        turn: Option<bool>,
        mirror: Option<bool>,
    },
    UnlinkTiles {
        region: crate::session::SlotRegion,
        layer: Option<usize>,
    },
    DeleteTile {
        tile: usize,
    },
    NewTile,
    DuplicateTile {
        tile: usize,
    },
    MoveTile {
        from: usize,
        to: usize,
    },
    TilePixels {
        tile: usize,
        points: Vec<Point>,
        color: u8,
    },
    OffsetTile {
        target: crate::session::OffsetTarget,
        dx: i32,
        dy: i32,
    },
    MergeDuplicateTiles,
    RemoveUnusedTiles,
    RelinkTiles {
        layer: Option<usize>,
        empty: bool,
    },
    ViewTiles {
        tile: Option<usize>,
        repeat: u32,
        columns: Option<u32>,
        zoom: Option<u32>,
    },
    AddAnimation {
        name: String,
        x: i32,
        y: i32,
        frames: usize,
        frame_time: Option<u32>,
        speed: Option<u32>,
        direction: Option<Direction>,
    },
    SetAnimation {
        name: String,
        change: AnimationChange,
    },
    DeleteAnimation {
        name: String,
    },
    EditFrames {
        name: String,
        edit: FrameEdit,
    },
    ViewAnimation {
        name: String,
        zoom: Option<u32>,
        gif: bool,
    },
    ExportGif {
        path: String,
        name: String,
        scale: u32,
    },
    ExportFrames {
        folder: String,
        name: String,
        scale: u32,
    },
    ExportSheet {
        path: String,
        name: Option<String>,
        scale: u32,
        columns: Option<u32>,
    },
    CopyFrame {
        name: String,
        frame: usize,
    },
    PasteFrame {
        name: String,
        frame: usize,
    },
    ImportTiles {
        path: String,
        tile_width: u32,
        tile_height: u32,
        colors: Colors,
        empty: bool,
    },
    ImportGif {
        path: String,
        name: Option<String>,
        colors: Colors,
    },
    ImportTileset {
        path: String,
        reuse: bool,
    },
    AddTerrainSet {
        name: String,
        kind: TerrainKind,
        terrains: String,
    },
    DeleteTerrainSet {
        set: String,
    },
    SetTerrainTile {
        set: String,
        tile: usize,
        places: [Option<u8>; 9],
    },
    GenerateTerrain {
        name: String,
        layout: Layout,
        x: i32,
        y: i32,
        terrain: Option<String>,
        background: Option<String>,
        place: Option<(i32, i32)>,
        extend: bool,
    },
    PaintTerrain {
        set: String,
        terrain: u8,
        points: Vec<Point>,
        layer: Option<usize>,
    },
    ExportTiled {
        path: String,
    },
    ExportTileset {
        path: String,
        columns: Option<u32>,
        scale: u32,
    },
    Undo {
        steps: usize,
    },
    Redo {
        steps: usize,
    },
    History,
    BeginTransaction {
        name: String,
    },
    EndTransaction,
    Info,
    Pick {
        x: i32,
        y: i32,
        all_layers: bool,
        reference: bool,
    },
    ReadPixels {
        region: Option<Bounds>,
    },
    /// See the map at game zoom under the project's lighting.
    ViewScene {
        condition: Option<String>,
        project: Option<String>,
        region: Option<Bounds>,
    },
    View {
        zoom: Option<u32>,
        region: Option<Bounds>,
        grid: bool,
        palette: Option<Vec<Rgba>>,
        reference: bool,
    },
    SetReference {
        path: Option<String>,
        x: Option<i32>,
        y: Option<i32>,
        scale: Option<u32>,
        opacity: Option<u8>,
        above: Option<bool>,
        visible: Option<bool>,
        fit: bool,
    },
    ClearReference,
    ExportPng {
        path: String,
        scale: u32,
        hidden_layers: bool,
        selection: bool,
    },
    SelectRect {
        rect: Bounds,
        mode: &'static str,
    },
    SelectColor {
        x: i32,
        y: i32,
        contiguous: bool,
        mode: &'static str,
    },
    SelectAll,
    SelectNone,
    InvertSelection,
    MoveSelection {
        dx: i32,
        dy: i32,
    },
    Flip {
        vertical: bool,
    },
    Rotate,
    Transform {
        scale_x: f64,
        scale_y: f64,
        angle: f64,
        pivot: (Option<f64>, Option<f64>),
        shift: (f64, f64),
    },
    Copy {
        merged: bool,
    },
    Cut,
    Paste {
        x: Option<i32>,
        y: Option<i32>,
    },
    Clear,
    CropToSelection,
    AddLayer {
        name: Option<String>,
    },
    DeleteLayer {
        layer: Option<usize>,
    },
    DuplicateLayer {
        layer: Option<usize>,
    },
    MergeDown {
        layer: Option<usize>,
        keep_links: bool,
    },
    AddGroup {
        name: Option<String>,
        layer: Option<usize>,
    },
    SetGroup {
        group: usize,
        name: Option<String>,
        visible: Option<bool>,
        opacity: Option<u8>,
        solo: Option<bool>,
        mute: Option<bool>,
        open: Option<bool>,
    },
    DeleteGroup {
        group: usize,
    },
    MoveLayer {
        layer: Option<usize>,
        to: usize,
    },
    SelectLayer {
        layer: usize,
    },
    SetLayer {
        layer: Option<usize>,
        name: Option<String>,
        visible: Option<bool>,
        opacity: Option<u8>,
        blend: Option<Blend>,
        solo: Option<bool>,
        mute: Option<bool>,
        /// `Some(None)` takes it out of its group.
        group: Option<Option<u16>>,
    },
    Save {
        path: Option<String>,
    },
    Open {
        path: String,
    },
}

impl Command {
    /// Parses a command from its name and JSON arguments, checking every
    /// argument against the registry.
    pub fn parse(name: &str, args: &Map<String, Value>) -> Result<Self, Error> {
        let spec = spec(name).ok_or_else(|| Error::UnknownCommand(name.to_owned()))?;
        let a = Args::new(spec, args)?;
        Ok(match spec.name {
            "new_document" => Self::NewDocument {
                width: a.int("width")? as u32,
                height: a.int("height")? as u32,
                palette: a.hex_list("palette")?,
                preset: a.choice("preset")?,
                tiles: a.pair("tile_width", "tile_height")?,
                frames: a.opt_int("frames")?.map(|f| f as usize),
            },
            "resize_canvas" => Self::ResizeCanvas {
                width: a.int("width")? as u32,
                height: a.int("height")? as u32,
                anchor: a
                    .choice("anchor")?
                    .and_then(|w| ANCHORS.iter().position(|a| *a == w))
                    .unwrap_or(4),
            },
            "duplicate_document" => Self::DuplicateDocument,
            "settings" => Self::Settings,
            "set_settings" => {
                let mut values = Map::new();
                for p in spec.params {
                    let v = match p.kind {
                        ParamKind::Boolean => a.opt_flag(p.name)?.map(Value::from),
                        ParamKind::Integer { .. } => a.opt_int(p.name)?.map(Value::from),
                        ParamKind::ColorIndex => a.opt_index(p.name)?.map(Value::from),
                        ParamKind::Choice(_) => a.choice(p.name)?.map(Value::from),
                        _ => unreachable!("settings use only these kinds"),
                    };
                    if let Some(v) = v {
                        values.insert(p.name.to_owned(), v);
                    }
                }
                if values.is_empty() {
                    return Err(Error::invalid(
                        "set_settings: give at least one setting; settings lists them".to_owned(),
                    ));
                }
                Self::SetSettings(values)
            }
            "keys" => Self::Keys,
            "set_key" => Self::SetKey {
                keys: a.text("keys")?.unwrap_or_default(),
                to: a.text("to")?.unwrap_or_default(),
            },
            "switch_document" => {
                let (index, name) = (a.opt_int("index")?.map(|i| i as usize), a.text("name")?);
                if index.is_some() == name.is_some() {
                    return Err(Error::invalid(
                        "switch_document: give index or name, not both".to_owned(),
                    ));
                }
                Self::SwitchDocument { index, name }
            }
            "set_palette" => {
                let (colors, preset) = (a.hex_list("colors")?, a.choice("preset")?);
                if colors.is_some() == preset.is_some() {
                    return Err(Error::invalid(
                        "set_palette needs \"colors\" or \"preset\", not both".to_owned(),
                    ));
                }
                Self::SetPalette {
                    colors,
                    preset,
                    remap: a.flag("remap", false)?,
                }
            }
            "import_palette" => Self::ImportPalette {
                path: a.text("path")?.unwrap_or_default(),
                remap: a.flag("remap", false)?,
            },
            "export_palette" => Self::ExportPalette {
                path: a.text("path")?.unwrap_or_default(),
            },
            "add_color" => Self::AddColor {
                color: a.hex("hex")?,
                at: a.opt_int("at")?.map(|i| i as u8),
            },
            "delete_color" => Self::DeleteColor {
                index: a.index("index")?,
                replace_with: a.opt_index("replace_with")?,
            },
            "move_color" => Self::MoveColor {
                from: a.index("from")?,
                to: a.index("to")?,
            },
            "replace_color" => Self::ReplaceColor {
                from: a.index("from")?,
                to: a.index("to")?,
            },
            "sort_palette" => Self::SortPalette {
                by_hue: a.choice("by")? == Some("hue"),
                from: a.opt_index("from")?,
                to: a.opt_index("to")?,
            },
            "merge_duplicate_colors" => Self::MergeDuplicateColors,
            "add_gradient" => Self::AddGradient {
                from: a.index("from")?,
                to: a.index("to")?,
                steps: a.opt_int("steps")?.unwrap_or(4) as u32,
                hue_shift: a.opt_int("hue_shift")?.unwrap_or(0) as u32,
            },
            "set_ramp" => Self::SetRamp {
                from: a.index("from")?,
                to: a.index("to")?,
                on: a.flag("ramp", true)?,
            },
            "shade" => Self::Shade {
                points: a.points("points")?,
                pixel_perfect: a.flag("pixel_perfect", true)?,
                ink: Ink {
                    color: 0,
                    size: a.opt_int("size")?.unwrap_or(1) as u32,
                    shape: a.shape()?,
                    only: a.opt_index("only")?,
                    shade: Some(a.flag("lighter", true)?),
                    in_tile: a.flag("in_tile", false)?,
                    texture: a.texture()?,
                },
            },
            "set_color" => Self::SetColor {
                index: a.index("index")?,
                color: a.hex("hex")?,
            },
            "pixels" => Self::Pixels {
                points: a.points("points")?,
                ink: a.ink()?,
            },
            "stroke" => Self::Stroke {
                points: a.points("points")?,
                pixel_perfect: a.flag("pixel_perfect", true)?,
                ink: a.ink()?,
            },
            "line" => Self::Line {
                from: (a.int("x0")? as i32, a.int("y0")? as i32),
                to: (a.int("x1")? as i32, a.int("y1")? as i32),
                ink: a.ink()?,
            },
            "rect" | "ellipse" => {
                let (x, y) = (a.int("x")? as i32, a.int("y")? as i32);
                let (width, height) = (a.int("width")? as u32, a.int("height")? as u32);
                let (filled, ink) = (a.flag("filled", false)?, a.ink()?);
                if spec.name == "rect" {
                    Self::Rect {
                        x,
                        y,
                        width,
                        height,
                        filled,
                        ink,
                    }
                } else {
                    Self::Ellipse {
                        x,
                        y,
                        width,
                        height,
                        filled,
                        ink,
                    }
                }
            }
            "fill" => Self::Fill {
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                color: a.index("color")?,
                contiguous: a.flag("contiguous", true)?,
                in_tile: a.flag("in_tile", false)?,
                texture: a.texture()?,
            },
            "set_tile_grid" => Self::SetTileGrid {
                size: a.pair("tile_width", "tile_height")?,
            },
            "resize_tiles" => Self::ResizeTiles {
                width: a.int("tile_width")? as u32,
                height: a.int("tile_height")? as u32,
                scale: a.choice("content")? == Some("scale"),
                anchor: a
                    .choice("anchor")?
                    .and_then(|w| ANCHORS.iter().position(|a| *a == w))
                    .unwrap_or(4),
            },
            "set_tile_mode" => Self::SetTileMode {
                mode: a
                    .choice("mode")?
                    .and_then(crate::tiles::TileMode::from_name)
                    .unwrap_or_default(),
            },
            "set_symmetry" => Self::SetSymmetry {
                left_right: a.opt_flag("left_right")?,
                top_bottom: a.opt_flag("top_bottom")?,
                diagonal: a.opt_flag("diagonal")?,
                antidiagonal: a.opt_flag("antidiagonal")?,
                centre: match (a.opt_half("x")?, a.opt_half("y")?) {
                    (Some(x), Some(y)) => Some((x, y)),
                    (None, None) => None,
                    _ => {
                        return Err(Error::invalid(
                            "set_symmetry needs both x and y, or neither".to_owned(),
                        ));
                    }
                },
                middle: a.flag("middle", false)?,
                per_tile: a.opt_flag("per_tile")?,
            },
            "add_tile" => Self::AddTile {
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                layer: a.layer()?,
                reuse: a.flag("reuse", true)?,
            },
            "add_tiles" => Self::AddTiles {
                region: a.region()?,
                layer: a.layer()?,
                empty: a.flag("empty", false)?,
            },
            "place_tile" => Self::PlaceTile {
                tile: a.opt_int("tile")?.map(|t| t as usize),
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                orient: crate::tiles::Orient::new(
                    a.opt_int("turns")?.unwrap_or(0) as u8,
                    a.flag("mirrored", false)?,
                ),
                layer: a.layer()?,
            },
            "paint_tiles" => Self::PaintTiles {
                tiles: a.text("tiles")?,
                points: a.points("points")?,
                seed: a.opt_int("seed")?.map(|s| s as u64),
                turn: a.opt_flag("turn")?,
                mirror: a.opt_flag("mirror")?,
                layer: a.layer()?,
            },
            "set_tile_mix" => Self::SetTileMix {
                tiles: a.text("tiles")?,
                clear: a.flag("clear", false)?,
                turn: a.opt_flag("turn")?,
                mirror: a.opt_flag("mirror")?,
            },
            "unlink_tiles" => Self::UnlinkTiles {
                region: a.slot_region()?,
                layer: a.layer()?,
            },
            "delete_tile" => Self::DeleteTile {
                tile: a.int("tile")? as usize,
            },
            "new_tile" => Self::NewTile,
            "duplicate_tile" => Self::DuplicateTile {
                tile: a.int("tile")? as usize,
            },
            "move_tile" => Self::MoveTile {
                from: a.int("from")? as usize,
                to: a.int("to")? as usize,
            },
            "tile_pixels" => Self::TilePixels {
                tile: a.int("tile")? as usize,
                points: a.points("points")?,
                color: a.index("color")?,
            },
            "offset_tile" => {
                let target = match (a.opt_int("tile")?, a.opt_int("x")?, a.opt_int("y")?) {
                    (Some(t), None, None) => crate::session::OffsetTarget::Tile(t as usize),
                    (None, Some(x), Some(y)) => crate::session::OffsetTarget::Slot {
                        x: x as i32,
                        y: y as i32,
                        layer: a.layer()?,
                    },
                    _ => {
                        return Err(Error::invalid(
                            "offset_tile needs \"tile\", or \"x\" and \"y\", not both".to_owned(),
                        ));
                    }
                };
                Self::OffsetTile {
                    target,
                    dx: a.int("dx")? as i32,
                    dy: a.int("dy")? as i32,
                }
            }
            "merge_duplicate_tiles" => Self::MergeDuplicateTiles,
            "remove_unused_tiles" => Self::RemoveUnusedTiles,
            "relink_tiles" => Self::RelinkTiles {
                layer: a.layer()?,
                empty: a.flag("empty", false)?,
            },
            "view_tiles" => Self::ViewTiles {
                tile: a.opt_int("tile")?.map(|t| t as usize),
                repeat: a.opt_int("repeat")?.unwrap_or(1) as u32,
                columns: a.opt_int("columns")?.map(|c| c as u32),
                zoom: a.opt_int("zoom")?.map(|z| z as u32),
            },
            "add_animation" => Self::AddAnimation {
                name: a.text("name")?.unwrap_or_default(),
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                frames: a.int("frames")? as usize,
                frame_time: a.opt_int("frame_time")?.map(|v| v as u32),
                speed: a.opt_int("speed")?.map(|v| v as u32),
                direction: a.choice("direction")?.and_then(Direction::from_name),
            },
            "set_animation" => {
                let start = match (a.opt_int("x")?, a.opt_int("y")?) {
                    (Some(x), Some(y)) => Some((x as i32, y as i32)),
                    (None, None) => None,
                    _ => {
                        return Err(Error::invalid(
                            "set_animation: give both x and y to move the first frame",
                        ));
                    }
                };
                Self::SetAnimation {
                    name: a.text("name")?.unwrap_or_default(),
                    change: AnimationChange {
                        rename: a.text("rename")?,
                        start,
                        frames: a.opt_int("frames")?.map(|v| v as usize),
                        frame_time: a.opt_int("frame_time")?.map(|v| v as u32),
                        frame: a.opt_int("frame")?.map(|v| v as usize),
                        speed: a.opt_int("speed")?.map(|v| v as u32),
                        direction: a.choice("direction")?.and_then(Direction::from_name),
                    },
                }
            }
            "delete_animation" => Self::DeleteAnimation {
                name: a.text("name")?.unwrap_or_default(),
            },
            "insert_frame" | "duplicate_frame" | "delete_frame" | "move_frame" => {
                let frame = || -> Result<usize, Error> { Ok(a.int("frame")? as usize) };
                Self::EditFrames {
                    name: a.text("name")?.unwrap_or_default(),
                    edit: match name {
                        "insert_frame" => FrameEdit::Insert(
                            a.opt_int("frame")?.map_or(usize::MAX, |f| f as usize),
                        ),
                        "duplicate_frame" => FrameEdit::Duplicate(frame()?),
                        "delete_frame" => FrameEdit::Delete(frame()?),
                        _ => FrameEdit::Move {
                            from: a.int("from")? as usize,
                            to: a.int("to")? as usize,
                        },
                    },
                }
            }
            "view_animation" => Self::ViewAnimation {
                name: a.text("name")?.unwrap_or_default(),
                zoom: a.opt_int("zoom")?.map(|z| z as u32),
                gif: a.flag("gif", false)?,
            },
            "export_gif" => Self::ExportGif {
                path: a.text("path")?.unwrap_or_default(),
                name: a.text("name")?.unwrap_or_default(),
                scale: a.opt_int("scale")?.unwrap_or(1) as u32,
            },
            "export_frames" => Self::ExportFrames {
                folder: a.text("folder")?.unwrap_or_default(),
                name: a.text("name")?.unwrap_or_default(),
                scale: a.opt_int("scale")?.unwrap_or(1) as u32,
            },
            "export_sheet" => Self::ExportSheet {
                path: a.text("path")?.unwrap_or_default(),
                name: a.text("name")?,
                scale: a.opt_int("scale")?.unwrap_or(1) as u32,
                columns: a.opt_int("columns")?.map(|c| c as u32),
            },
            "copy_frame" => Self::CopyFrame {
                name: a.text("name")?.unwrap_or_default(),
                frame: a.int("frame")? as usize,
            },
            "paste_frame" => Self::PasteFrame {
                name: a.text("name")?.unwrap_or_default(),
                frame: a.int("frame")? as usize,
            },
            "import_tiles" => Self::ImportTiles {
                path: a.text("path")?.unwrap_or_default(),
                tile_width: a.int("tile_width")? as u32,
                tile_height: a.int("tile_height")? as u32,
                colors: a.colors()?,
                empty: a.flag("empty", false)?,
            },
            "import_gif" => Self::ImportGif {
                path: a.text("path")?.unwrap_or_default(),
                name: a.text("name")?,
                colors: a.colors()?,
            },
            "add_terrain_set" => Self::AddTerrainSet {
                name: a.text("name")?.unwrap_or_default(),
                kind: a
                    .choice("kind")?
                    .and_then(TerrainKind::from_name)
                    .expect("required choice"),
                terrains: a.text("terrains")?.unwrap_or_default(),
            },
            "delete_terrain_set" => Self::DeleteTerrainSet {
                set: a.text("set")?.unwrap_or_default(),
            },
            "set_terrain_tile" => {
                let mut places = [None; 9];
                for (p, name) in PLACES.iter().enumerate() {
                    places[p] = a.opt_int(name)?.map(|v| v as u8);
                }
                Self::SetTerrainTile {
                    set: a.text("set")?.unwrap_or_default(),
                    tile: a.int("tile")? as usize,
                    places,
                }
            }
            "generate_terrain" => Self::GenerateTerrain {
                name: a.text("name")?.unwrap_or_default(),
                layout: a
                    .choice("layout")?
                    .and_then(Layout::from_name)
                    .expect("required choice"),
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                terrain: a.text("terrain")?,
                background: a.text("background")?,
                place: match (a.opt_int("place_x")?, a.opt_int("place_y")?) {
                    (Some(x), Some(y)) => Some((x as i32, y as i32)),
                    (None, None) => None,
                    _ => {
                        return Err(Error::invalid(
                            "generate_terrain: give both place_x and place_y to lay the tiles out",
                        ));
                    }
                },
                extend: a.flag("extend", false)?,
            },
            "paint_terrain" => Self::PaintTerrain {
                set: a.text("set")?.unwrap_or_default(),
                terrain: a.int("terrain")? as u8,
                points: a.points("points")?,
                layer: a.layer()?,
            },
            "import_tileset" => Self::ImportTileset {
                path: a.text("path")?.unwrap_or_default(),
                reuse: a.flag("reuse", true)?,
            },
            "export_tiled" => Self::ExportTiled {
                path: a.text("path")?.unwrap_or_default(),
            },
            "export_tileset" => Self::ExportTileset {
                path: a.text("path")?.unwrap_or_default(),
                columns: a.opt_int("columns")?.map(|c| c as u32),
                scale: a.opt_int("scale")?.unwrap_or(1) as u32,
            },
            "undo" => Self::Undo {
                steps: a.opt_int("steps")?.unwrap_or(1) as usize,
            },
            "redo" => Self::Redo {
                steps: a.opt_int("steps")?.unwrap_or(1) as usize,
            },
            "history" => Self::History,
            "begin_transaction" => Self::BeginTransaction {
                name: a.text("name")?.unwrap_or_default(),
            },
            "end_transaction" => Self::EndTransaction,
            "info" => Self::Info,
            "pick" => Self::Pick {
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                all_layers: a.flag("all_layers", false)?,
                reference: a.flag("reference", false)?,
            },
            "read_pixels" => Self::ReadPixels {
                region: a.region()?,
            },
            "view_scene" => Self::ViewScene {
                condition: a.text("condition")?,
                project: a.text("project")?,
                region: a.region()?,
            },
            "view" => Self::View {
                zoom: a.opt_int("zoom")?.map(|z| z as u32),
                region: a.region()?,
                grid: a.flag("grid", false)?,
                palette: a.hex_list("palette")?,
                reference: a.flag("reference", true)?,
            },
            "set_reference" => Self::SetReference {
                path: a.text("path")?,
                x: a.opt_int("x")?.map(|v| v as i32),
                y: a.opt_int("y")?.map(|v| v as i32),
                scale: a.opt_int("scale")?.map(|v| v as u32),
                opacity: a.opt_int("opacity")?.map(|v| v as u8),
                above: a.opt_flag("above")?,
                visible: a.opt_flag("visible")?,
                fit: a.flag("fit", false)?,
            },
            "clear_reference" => Self::ClearReference,
            "export_png" => Self::ExportPng {
                path: a.text("path")?.unwrap_or_default(),
                scale: a.opt_int("scale")?.unwrap_or(1) as u32,
                hidden_layers: a.flag("hidden_layers", false)?,
                selection: a.flag("selection", false)?,
            },
            "select_rect" => Self::SelectRect {
                rect: Bounds {
                    x: a.int("x")? as i32,
                    y: a.int("y")? as i32,
                    width: a.int("width")? as u32,
                    height: a.int("height")? as u32,
                },
                mode: a.choice("mode")?.unwrap_or("replace"),
            },
            "select_color" => Self::SelectColor {
                x: a.int("x")? as i32,
                y: a.int("y")? as i32,
                contiguous: a.flag("contiguous", true)?,
                mode: a.choice("mode")?.unwrap_or("replace"),
            },
            "select_all" => Self::SelectAll,
            "select_none" => Self::SelectNone,
            "invert_selection" => Self::InvertSelection,
            "move_selection" => Self::MoveSelection {
                dx: a.int("dx")? as i32,
                dy: a.int("dy")? as i32,
            },
            "flip" => Self::Flip {
                vertical: a.choice("direction")? == Some("vertical"),
            },
            "rotate" => Self::Rotate,
            "transform" => {
                let scale = |name| -> Result<f64, Error> {
                    let s = a.opt_number(name)?.unwrap_or(1.0);
                    if s.abs() < 0.01 {
                        return Err(Error::invalid(format!(
                            "transform: \"{name}\" must be at least 0.01 either way, not {s}"
                        )));
                    }
                    Ok(s)
                };
                Self::Transform {
                    scale_x: scale("scale_x")?,
                    scale_y: scale("scale_y")?,
                    angle: a.opt_number("angle")?.unwrap_or(0.0),
                    pivot: (a.opt_number("cx")?, a.opt_number("cy")?),
                    shift: (
                        a.opt_number("dx")?.unwrap_or(0.0),
                        a.opt_number("dy")?.unwrap_or(0.0),
                    ),
                }
            }
            "copy" => Self::Copy {
                merged: a.flag("merged", false)?,
            },
            "cut" => Self::Cut,
            "paste" => Self::Paste {
                x: a.opt_int("x")?.map(|v| v as i32),
                y: a.opt_int("y")?.map(|v| v as i32),
            },
            "clear" => Self::Clear,
            "crop_to_selection" => Self::CropToSelection,
            "add_layer" => Self::AddLayer {
                name: a.text("name")?,
            },
            "delete_layer" => Self::DeleteLayer { layer: a.layer()? },
            "duplicate_layer" => Self::DuplicateLayer { layer: a.layer()? },
            "merge_down" => Self::MergeDown {
                layer: a.layer()?,
                keep_links: a.flag("keep_links", false)?,
            },
            "add_group" => Self::AddGroup {
                name: a.text("name")?,
                layer: a.layer()?,
            },
            "set_group" => Self::SetGroup {
                group: a.int("group")? as usize,
                name: a.text("name")?,
                visible: a.opt_flag("visible")?,
                opacity: a.opt_int("opacity")?.map(|o| o as u8),
                solo: a.opt_flag("solo")?,
                mute: a.opt_flag("mute")?,
                open: a.opt_flag("open")?,
            },
            "delete_group" => Self::DeleteGroup {
                group: a.int("group")? as usize,
            },
            "move_layer" => Self::MoveLayer {
                layer: a.layer()?,
                to: a.int("to")? as usize,
            },
            "select_layer" => Self::SelectLayer {
                layer: a.int("layer")? as usize,
            },
            "set_layer" => Self::SetLayer {
                layer: a.layer()?,
                name: a.text("name")?,
                visible: a.opt_flag("visible")?,
                opacity: a.opt_int("opacity")?.map(|o| o as u8),
                blend: a.choice("blend")?.and_then(Blend::from_name),
                solo: a.opt_flag("solo")?,
                mute: a.opt_flag("mute")?,
                group: a.opt_int("group")?.map(|g| u16::try_from(g).ok()),
            },
            "save" => Self::Save {
                path: a.text("path")?,
            },
            "open" => Self::Open {
                path: a.text("path")?.unwrap_or_default(),
            },
            other => unreachable!("registry command {other} has no parser"),
        })
    }

    /// For drawing commands: the pixels they cover (each once, possibly off
    /// the canvas), the ink, and the name of their undo step.
    pub fn coverage(&self) -> Option<(Vec<Point>, Ink, &'static str)> {
        use crate::shapes;
        let boxed = |filled: bool,
                     ink: &Ink,
                     draw: fn(i32, i32, i32, i32, bool) -> Vec<Point>,
                     x,
                     y,
                     w: u32,
                     h: u32| {
            let outline = draw(x, y, w as i32, h as i32, false);
            let inside = filled.then(|| draw(x, y, w as i32, h as i32, true));
            shapes::brushed(outline, inside, ink.size, ink.shape)
        };
        Some(match self {
            Self::Pixels { points, ink } => (
                shapes::brush(ink.texture.scatter_all(points.clone()), ink.size, ink.shape),
                *ink,
                "Pixels",
            ),
            Self::Stroke {
                points,
                pixel_perfect,
                ink,
            } => {
                let path = shapes::stroke(points, *pixel_perfect && ink.size == 1);
                let path = ink.texture.scatter_all(path);
                (shapes::brush(path, ink.size, ink.shape), *ink, "Stroke")
            }
            Self::Shade {
                points,
                pixel_perfect,
                ink,
            } => {
                let path = shapes::stroke(points, *pixel_perfect && ink.size == 1);
                let path = ink.texture.scatter_all(path);
                (shapes::brush(path, ink.size, ink.shape), *ink, "Shade")
            }
            Self::Line { from, to, ink } => (
                shapes::brush(
                    ink.texture.scatter_all(shapes::line(*from, *to)),
                    ink.size,
                    ink.shape,
                ),
                *ink,
                "Line",
            ),
            Self::Rect {
                x,
                y,
                width,
                height,
                filled,
                ink,
            } => (
                boxed(*filled, ink, shapes::rect, *x, *y, *width, *height),
                *ink,
                "Rectangle",
            ),
            Self::Ellipse {
                x,
                y,
                width,
                height,
                filled,
                ink,
            } => (
                boxed(*filled, ink, shapes::ellipse, *x, *y, *width, *height),
                *ink,
                "Ellipse",
            ),
            _ => return None,
        })
    }

    /// Where a drawing command starts: its first point, or a shape's
    /// top-left corner. `in_tile` keeps it in that point's tile.
    pub fn start(&self) -> Option<Point> {
        match self {
            Self::Pixels { points, .. }
            | Self::Stroke { points, .. }
            | Self::Shade { points, .. } => points.first().copied(),
            Self::Line { from, .. } => Some(*from),
            Self::Rect { x, y, .. } | Self::Ellipse { x, y, .. } => Some((*x, *y)),
            Self::Fill { x, y, .. } => Some((*x, *y)),
            _ => None,
        }
    }

    /// The registry name of this command.
    pub fn name(&self) -> &'static str {
        match self {
            Self::NewDocument { .. } => "new_document",
            Self::ResizeCanvas { .. } => "resize_canvas",
            Self::DuplicateDocument => "duplicate_document",
            Self::ViewScene { .. } => "view_scene",
            Self::Settings => "settings",
            Self::SetSettings(_) => "set_settings",
            Self::Keys => "keys",
            Self::SetKey { .. } => "set_key",
            Self::SwitchDocument { .. } => "switch_document",
            Self::SetPalette { .. } => "set_palette",
            Self::ImportPalette { .. } => "import_palette",
            Self::ExportPalette { .. } => "export_palette",
            Self::AddColor { .. } => "add_color",
            Self::DeleteColor { .. } => "delete_color",
            Self::MoveColor { .. } => "move_color",
            Self::ReplaceColor { .. } => "replace_color",
            Self::SortPalette { .. } => "sort_palette",
            Self::MergeDuplicateColors => "merge_duplicate_colors",
            Self::AddGradient { .. } => "add_gradient",
            Self::SetRamp { .. } => "set_ramp",
            Self::Shade { .. } => "shade",
            Self::SetColor { .. } => "set_color",
            Self::Pixels { .. } => "pixels",
            Self::Stroke { .. } => "stroke",
            Self::Line { .. } => "line",
            Self::Rect { .. } => "rect",
            Self::Ellipse { .. } => "ellipse",
            Self::Fill { .. } => "fill",
            Self::SetTileGrid { .. } => "set_tile_grid",
            Self::ResizeTiles { .. } => "resize_tiles",
            Self::SetTileMode { .. } => "set_tile_mode",
            Self::SetSymmetry { .. } => "set_symmetry",
            Self::AddTile { .. } => "add_tile",
            Self::AddTiles { .. } => "add_tiles",
            Self::PlaceTile { .. } => "place_tile",
            Self::PaintTiles { .. } => "paint_tiles",
            Self::SetTileMix { .. } => "set_tile_mix",
            Self::UnlinkTiles { .. } => "unlink_tiles",
            Self::DeleteTile { .. } => "delete_tile",
            Self::NewTile => "new_tile",
            Self::DuplicateTile { .. } => "duplicate_tile",
            Self::MoveTile { .. } => "move_tile",
            Self::TilePixels { .. } => "tile_pixels",
            Self::OffsetTile { .. } => "offset_tile",
            Self::MergeDuplicateTiles => "merge_duplicate_tiles",
            Self::RemoveUnusedTiles => "remove_unused_tiles",
            Self::RelinkTiles { .. } => "relink_tiles",
            Self::ViewTiles { .. } => "view_tiles",
            Self::AddAnimation { .. } => "add_animation",
            Self::SetAnimation { .. } => "set_animation",
            Self::DeleteAnimation { .. } => "delete_animation",
            Self::EditFrames { edit, .. } => match edit {
                FrameEdit::Insert(_) => "insert_frame",
                FrameEdit::Duplicate(_) => "duplicate_frame",
                FrameEdit::Delete(_) => "delete_frame",
                FrameEdit::Move { .. } => "move_frame",
            },
            Self::ViewAnimation { .. } => "view_animation",
            Self::ExportGif { .. } => "export_gif",
            Self::ExportFrames { .. } => "export_frames",
            Self::ExportSheet { .. } => "export_sheet",
            Self::CopyFrame { .. } => "copy_frame",
            Self::PasteFrame { .. } => "paste_frame",
            Self::ImportTiles { .. } => "import_tiles",
            Self::ImportGif { .. } => "import_gif",
            Self::ImportTileset { .. } => "import_tileset",
            Self::AddTerrainSet { .. } => "add_terrain_set",
            Self::DeleteTerrainSet { .. } => "delete_terrain_set",
            Self::SetTerrainTile { .. } => "set_terrain_tile",
            Self::GenerateTerrain { .. } => "generate_terrain",
            Self::PaintTerrain { .. } => "paint_terrain",
            Self::ExportTiled { .. } => "export_tiled",
            Self::ExportTileset { .. } => "export_tileset",
            Self::Pick { .. } => "pick",
            Self::SetReference { .. } => "set_reference",
            Self::ClearReference => "clear_reference",
            Self::Undo { .. } => "undo",
            Self::Redo { .. } => "redo",
            Self::History => "history",
            Self::BeginTransaction { .. } => "begin_transaction",
            Self::EndTransaction => "end_transaction",
            Self::Info => "info",
            Self::ReadPixels { .. } => "read_pixels",
            Self::View { .. } => "view",
            Self::ExportPng { .. } => "export_png",
            Self::SelectRect { .. } => "select_rect",
            Self::SelectColor { .. } => "select_color",
            Self::SelectAll => "select_all",
            Self::SelectNone => "select_none",
            Self::InvertSelection => "invert_selection",
            Self::MoveSelection { .. } => "move_selection",
            Self::Flip { .. } => "flip",
            Self::Rotate => "rotate",
            Self::Transform { .. } => "transform",
            Self::Copy { .. } => "copy",
            Self::Cut => "cut",
            Self::Paste { .. } => "paste",
            Self::Clear => "clear",
            Self::CropToSelection => "crop_to_selection",
            Self::AddLayer { .. } => "add_layer",
            Self::DeleteLayer { .. } => "delete_layer",
            Self::DuplicateLayer { .. } => "duplicate_layer",
            Self::MergeDown { .. } => "merge_down",
            Self::AddGroup { .. } => "add_group",
            Self::SetGroup { .. } => "set_group",
            Self::DeleteGroup { .. } => "delete_group",
            Self::MoveLayer { .. } => "move_layer",
            Self::SelectLayer { .. } => "select_layer",
            Self::SetLayer { .. } => "set_layer",
            Self::Save { .. } => "save",
            Self::Open { .. } => "open",
        }
    }
}

/// A command's JSON arguments, checked against its spec.
struct Args<'a> {
    spec: &'static CommandSpec,
    map: &'a Map<String, Value>,
}

impl<'a> Args<'a> {
    fn new(spec: &'static CommandSpec, map: &'a Map<String, Value>) -> Result<Self, Error> {
        let names = || {
            let list: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
            if list.is_empty() {
                "it takes none".to_owned()
            } else {
                format!("it takes {}", list.join(", "))
            }
        };
        for key in map.keys() {
            if !spec.params.iter().any(|p| p.name == key) {
                return Err(Error::invalid(format!(
                    "{} has no parameter \"{key}\"; {}",
                    spec.name,
                    names()
                )));
            }
        }
        for p in spec.params.iter().filter(|p| p.required) {
            if map.get(p.name).is_none_or(Value::is_null) {
                return Err(Error::invalid(format!(
                    "{} needs \"{}\": {}",
                    spec.name, p.name, p.summary
                )));
            }
        }
        Ok(Self { spec, map })
    }

    fn get(&self, name: &str) -> Option<&'a Value> {
        self.map.get(name).filter(|v| !v.is_null())
    }

    fn kind(&self, name: &str) -> ParamKind {
        self.spec
            .params
            .iter()
            .find(|p| p.name == name)
            .map(|p| p.kind)
            .expect("parameter is in the spec")
    }

    fn wrong(&self, name: &str, expected: &str, got: &Value) -> Error {
        Error::invalid(format!(
            "{}: \"{name}\" must be {expected}, not {got}",
            self.spec.name
        ))
    }

    fn opt_int(&self, name: &str) -> Result<Option<i64>, Error> {
        let Some(v) = self.get(name) else {
            return Ok(None);
        };
        let ParamKind::Integer { min, max } = self.kind(name) else {
            unreachable!("{name} is not an integer parameter")
        };
        let n = as_integer(v).ok_or_else(|| self.wrong(name, "a whole number", v))?;
        if n < min || n > max {
            return Err(self.wrong(name, &format!("{min} to {max}"), v));
        }
        Ok(Some(n))
    }

    /// A number in steps of a half, doubled: 3.5 is 7.
    fn opt_half(&self, name: &str) -> Result<Option<i32>, Error> {
        let Some(v) = self.get(name) else {
            return Ok(None);
        };
        let ParamKind::Half { max } = self.kind(name) else {
            unreachable!("{name} is not a half-step parameter")
        };
        let doubled = v
            .as_f64()
            .map(|n| n * 2.0)
            .filter(|n| n.fract() == 0.0)
            .ok_or_else(|| self.wrong(name, "a number in steps of 0.5", v))?;
        if doubled < 0.0 || doubled > 2.0 * max as f64 {
            return Err(self.wrong(name, &format!("0 to {max}"), v));
        }
        Ok(Some(doubled as i32))
    }

    /// Any number in the parameter's range.
    fn opt_number(&self, name: &str) -> Result<Option<f64>, Error> {
        let Some(v) = self.get(name) else {
            return Ok(None);
        };
        let ParamKind::Number { min, max } = self.kind(name) else {
            unreachable!("{name} is not a number parameter")
        };
        let n = v
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| self.wrong(name, "a number", v))?;
        if n < min as f64 || n > max as f64 {
            return Err(self.wrong(name, &format!("{min} to {max}"), v));
        }
        Ok(Some(n))
    }

    fn int(&self, name: &str) -> Result<i64, Error> {
        Ok(self.opt_int(name)?.expect("required parameter is present"))
    }

    fn flag(&self, name: &str, default: bool) -> Result<bool, Error> {
        match self.get(name) {
            None => Ok(default),
            Some(Value::Bool(b)) => Ok(*b),
            Some(v) => Err(self.wrong(name, "true or false", v)),
        }
    }

    fn opt_flag(&self, name: &str) -> Result<Option<bool>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(v) => Err(self.wrong(name, "true or false", v)),
        }
    }

    /// `color`, with the optional `size`, `shape` and `only`.
    fn ink(&self) -> Result<Ink, Error> {
        let only = match self.get("only") {
            Some(_) => Some(self.index("only")?),
            None => None,
        };
        Ok(Ink {
            color: self.index("color")?,
            size: self.opt_int("size")?.unwrap_or(1) as u32,
            shape: self.shape()?,
            only,
            shade: None,
            in_tile: self.flag("in_tile", false)?,
            texture: self.texture()?,
        })
    }

    /// The optional texture: `density`, `scatter`, `seed`, `dither` and
    /// `dither_color`, as far as the command takes them.
    fn texture(&self) -> Result<crate::texture::Texture, Error> {
        let has = |name: &str| self.spec.params.iter().any(|p| p.name == name);
        let pattern = if has("dither") {
            self.choice("dither")?
                .and_then(crate::texture::Pattern::parse)
        } else {
            None
        };
        let other = if has("dither_color") {
            self.opt_index("dither_color")?
        } else {
            None
        };
        if other.is_some() && pattern.is_none() {
            return Err(Error::invalid(format!(
                "{}: dither_color needs a dither pattern",
                self.spec.name
            )));
        }
        let int = |name: &str| -> Result<Option<i64>, Error> {
            if has(name) {
                self.opt_int(name)
            } else {
                Ok(None)
            }
        };
        Ok(crate::texture::Texture {
            density: int("density")?.unwrap_or(100) as u32,
            scatter: int("scatter")?.unwrap_or(0) as u32,
            seed: int("seed")?.unwrap_or(0) as u32,
            dither: pattern.map(|pattern| crate::texture::Dither { pattern, other }),
        })
    }

    /// The optional brush `shape`.
    fn shape(&self) -> Result<TipShape, Error> {
        Ok(self
            .choice("shape")?
            .and_then(TipShape::parse)
            .unwrap_or_default())
    }

    fn choice(&self, name: &str) -> Result<Option<&'static str>, Error> {
        let Some(v) = self.get(name) else {
            return Ok(None);
        };
        let ParamKind::Choice(words) = self.kind(name) else {
            unreachable!("{name} is not a choice parameter")
        };
        let quoted = || {
            words
                .iter()
                .map(|w| format!("\"{w}\""))
                .collect::<Vec<_>>()
                .join(" or ")
        };
        v.as_str()
            .and_then(|s| words.iter().find(|w| **w == s).copied())
            .map(Some)
            .ok_or_else(|| self.wrong(name, &quoted(), v))
    }

    /// The optional `layer` index.
    fn layer(&self) -> Result<Option<usize>, Error> {
        Ok(self.opt_int("layer")?.map(|i| i as usize))
    }

    fn colors(&self) -> Result<Colors, Error> {
        Ok(self
            .choice("colors")?
            .and_then(Colors::from_name)
            .unwrap_or_default())
    }

    fn text(&self, name: &str) -> Result<Option<String>, Error> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
            Some(v) => Err(self.wrong(name, "non-empty text", v)),
        }
    }

    fn opt_index(&self, name: &str) -> Result<Option<u8>, Error> {
        match self.get(name) {
            Some(_) => Ok(Some(self.index(name)?)),
            None => Ok(None),
        }
    }

    fn index(&self, name: &str) -> Result<u8, Error> {
        let v = self.get(name).expect("required parameter is present");
        as_integer(v)
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| self.wrong(name, "a palette index, 0 to 255", v))
    }

    fn hex(&self, name: &str) -> Result<Rgba, Error> {
        match self.get(name) {
            Some(Value::String(s)) => Rgba::parse_hex(s),
            Some(v) => Err(self.wrong(name, "a colour such as \"#c8382c\"", v)),
            None => unreachable!("required parameter is present"),
        }
    }

    fn hex_list(&self, name: &str) -> Result<Option<Vec<Rgba>>, Error> {
        let Some(v) = self.get(name) else {
            return Ok(None);
        };
        let items = v
            .as_array()
            .ok_or_else(|| self.wrong(name, "a list of colours", v))?;
        items
            .iter()
            .map(|item| match item {
                Value::String(s) => Rgba::parse_hex(s),
                other => Err(self.wrong(name, "a list of colours such as \"#c8382c\"", other)),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    fn points(&self, name: &str) -> Result<Vec<Point>, Error> {
        let v = self.get(name).expect("required parameter is present");
        let bad = || self.wrong(name, "a list of [x, y] pairs", v);
        let items = v.as_array().ok_or_else(bad)?;
        if items.is_empty() || items.len() > MAX_POINTS {
            return Err(self.wrong(name, &format!("1 to {MAX_POINTS} points"), v));
        }
        items
            .iter()
            .map(|item| {
                let pair = item.as_array().filter(|p| p.len() == 2).ok_or_else(bad)?;
                let coord = |c: &Value| {
                    as_integer(c)
                        .filter(|n| n.abs() <= COORD_LIMIT)
                        .map(|n| n as i32)
                        .ok_or_else(bad)
                };
                Ok((coord(&pair[0])?, coord(&pair[1])?))
            })
            .collect()
    }

    /// `x`, `y`, `width` and `height` together, or none of them.
    /// Two optional numbers given together, or neither.
    fn pair(&self, a: &str, b: &str) -> Result<Option<(u32, u32)>, Error> {
        match (self.opt_int(a)?, self.opt_int(b)?) {
            (None, None) => Ok(None),
            (Some(x), Some(y)) => Ok(Some((x as u32, y as u32))),
            _ => Err(Error::invalid(format!(
                "{}: give both {a} and {b}, or neither",
                self.spec.name
            ))),
        }
    }

    /// One slot (x, y), the slots of a region (x, y, width, height), or
    /// every slot when none are given.
    fn slot_region(&self) -> Result<crate::session::SlotRegion, Error> {
        use crate::session::SlotRegion;
        let parts = [
            self.opt_int("x")?,
            self.opt_int("y")?,
            self.opt_int("width")?,
            self.opt_int("height")?,
        ];
        match parts {
            [None, None, None, None] => Ok(SlotRegion::All),
            [Some(x), Some(y), None, None] => Ok(SlotRegion::At(x as i32, y as i32)),
            [Some(x), Some(y), Some(w), Some(h)] => Ok(SlotRegion::Rect(Bounds {
                x: x as i32,
                y: y as i32,
                width: w as u32,
                height: h as u32,
            })),
            _ => Err(Error::invalid(format!(
                "{}: give x and y, all four of x, y, width and height, or none",
                self.spec.name
            ))),
        }
    }

    fn region(&self) -> Result<Option<Bounds>, Error> {
        let parts = [
            self.opt_int("x")?,
            self.opt_int("y")?,
            self.opt_int("width")?,
            self.opt_int("height")?,
        ];
        match parts {
            [None, None, None, None] => Ok(None),
            [Some(x), Some(y), Some(w), Some(h)] => Ok(Some(Bounds {
                x: x as i32,
                y: y as i32,
                width: w as u32,
                height: h as u32,
            })),
            _ => Err(Error::invalid(format!(
                "{}: give all four of x, y, width and height, or none",
                self.spec.name
            ))),
        }
    }
}

/// A JSON number with no fractional part.
fn as_integer(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| {
        v.as_f64()
            .filter(|f| f.fract() == 0.0 && f.abs() < 1e15)
            .map(|f| f as i64)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(name: &str, args: Value) -> Result<Command, Error> {
        Command::parse(name, args.as_object().unwrap())
    }

    #[test]
    fn every_command_parses_and_names_itself() {
        // Two halves: one json! this long passes the macro recursion limit.
        let mut samples = json!({
            "new_document": {"width": 16, "height": 16, "preset": "greys_4"},
            "resize_canvas": {"width": 8, "height": 20, "anchor": "top_left"},
            "duplicate_document": {},
            "switch_document": {"index": 1},
            "settings": {},
            "view_scene": {"condition": "night", "project": "game", "x": 0, "y": 0, "width": 8, "height": 8},
            "set_settings": {"pen_size": 4, "tool": "fill", "grid": false, "primary_color": 3},
            "keys": {},
            "set_key": {"keys": "F6", "to": "timings"},
            "set_palette": {"colors": ["#000000"]},
            "import_palette": {"path": "a.gpl", "remap": true},
            "export_palette": {"path": "a.hex"},
            "add_color": {"hex": "#123456", "at": 1},
            "delete_color": {"index": 2, "replace_with": 1},
            "move_color": {"from": 1, "to": 3},
            "replace_color": {"from": 1, "to": 2},
            "sort_palette": {"by": "hue", "from": 1},
            "merge_duplicate_colors": {},
            "set_ramp": {"from": 1, "to": 4},
            "add_gradient": {"from": 1, "to": 3, "steps": 2, "hue_shift": 40},
            "shade": {"points": [[0, 0]], "lighter": false},
            "set_color": {"index": 1, "hex": "#ffffff"},
            "pixels": {"points": [[0, 0]], "color": 1},
            "stroke": {"points": [[0, 0], [3, 3]], "color": 1, "density": 50, "scatter": 2, "seed": 3, "dither": "rows", "dither_color": 2},
            "line": {"x0": 0, "y0": 0, "x1": 3, "y1": 1, "color": 1},
            "rect": {"x": 0, "y": 0, "width": 3, "height": 3, "color": 1},
            "ellipse": {"x": 0, "y": 0, "width": 3, "height": 3, "color": 1, "filled": true},
            "fill": {"x": 0, "y": 0, "color": 1, "in_tile": true, "dither": "checker"},
            "set_tile_grid": {"tile_width": 8, "tile_height": 8},
            "resize_tiles": {"tile_width": 4, "tile_height": 8, "content": "scale", "anchor": "top"},
            "set_tile_mode": {"mode": "auto"},
            "set_symmetry": {"left_right": true, "diagonal": true, "x": 4, "y": 4},
            "add_tile": {"x": 0, "y": 0, "reuse": false},
            "add_tiles": {"layer": 0, "empty": true},
            "place_tile": {"tile": 0, "x": 8, "y": 0, "turns": 1, "mirrored": true},
            "unlink_tiles": {"x": 0, "y": 0},
            "paint_tiles": {"tiles": "0:3, 1", "points": [[0, 0]], "seed": 7, "turn": true, "mirror": true, "layer": 0},
            "set_tile_mix": {"tiles": "0:3, 1", "clear": false, "turn": true, "mirror": false},
            "delete_tile": {"tile": 0},
            "new_tile": {},
            "duplicate_tile": {"tile": 0},
            "move_tile": {"from": 0, "to": 1},
            "tile_pixels": {"tile": 0, "points": [[0, 0]], "color": 1},
            "offset_tile": {"tile": 0, "dx": 4, "dy": -4},
            "merge_duplicate_tiles": {},
            "remove_unused_tiles": {},
            "relink_tiles": {"empty": true},
            "view_tiles": {"tile": 0, "repeat": 3},
            "add_animation": {"name": "walk", "x": 0, "y": 0, "frames": 4, "frame_time": 80, "speed": 150, "direction": "ping_pong"},
            "set_animation": {"name": "walk", "rename": "run", "x": 8, "y": 0, "frames": 3, "frame_time": 50, "frame": 1, "speed": 100, "direction": "reverse"},
            "delete_animation": {"name": "walk"},
            "insert_frame": {"name": "walk", "frame": 1},
            "duplicate_frame": {"name": "walk", "frame": 1},
            "delete_frame": {"name": "walk", "frame": 1},
            "move_frame": {"name": "walk", "from": 0, "to": 2},
            "view_animation": {"name": "walk", "zoom": 4, "gif": true},
        });
        let rest = json!({
            "export_gif": {"path": "a.gif", "name": "walk", "scale": 2},
            "export_frames": {"folder": "frames", "name": "walk", "scale": 2},
            "export_sheet": {"path": "a.png", "name": "walk", "scale": 2, "columns": 4},
            "copy_frame": {"name": "walk", "frame": 1},
            "paste_frame": {"name": "run", "frame": 0},
            "import_tiles": {"path": "a.png", "tile_width": 16, "tile_height": 16, "colors": "current", "empty": true},
            "import_gif": {"path": "a.gif", "name": "walk", "colors": "own"},
            "import_tileset": {"path": "a.png", "reuse": false},
            "export_tiled": {"path": "a.tmx"},
            "add_terrain_set": {"name": "grass", "kind": "corner", "terrains": "dirt, grass"},
            "delete_terrain_set": {"set": "grass"},
            "set_terrain_tile": {"set": "grass", "tile": 0, "top_left": 1, "centre": 0},
            "generate_terrain": {"extend": false, "name": "water", "layout": "blob", "x": 0, "y": 0, "terrain": "water", "background": "sand", "place_x": 0, "place_y": 16},
            "paint_terrain": {"set": "grass", "terrain": 2, "points": [[4, 4]], "layer": 0},
            "export_tileset": {"path": "a.png", "columns": 8, "scale": 2},
            "undo": {},
            "redo": {"steps": 3},
            "history": {},
            "begin_transaction": {"name": "T"},
            "end_transaction": {},
            "info": {},
            "pick": {"x": 0, "y": 0, "all_layers": true},
            "read_pixels": {},
            "view": {"zoom": 4, "grid": true, "reference": false},
            "set_reference": {"path": "a.png", "x": -3, "scale": 250, "opacity": 90, "above": true, "visible": false, "fit": true},
            "clear_reference": {},
            "export_png": {"path": "a.png", "hidden_layers": true, "selection": true},
            "select_rect": {"x": 0, "y": 0, "width": 2, "height": 2, "mode": "add"},
            "select_color": {"x": 0, "y": 0, "contiguous": false, "mode": "subtract"},
            "select_all": {},
            "select_none": {},
            "invert_selection": {},
            "move_selection": {"dx": 1, "dy": -1},
            "flip": {"direction": "vertical"},
            "rotate": {},
            "transform": {"scale_x": 2, "scale_y": -0.5, "angle": 30.5, "cx": 4, "cy": 4.5, "dx": 1, "dy": -2},
            "copy": {"merged": true},
            "cut": {},
            "paste": {"x": 3},
            "clear": {},
            "crop_to_selection": {},
            "add_layer": {"name": "Sky"},
            "delete_layer": {},
            "duplicate_layer": {"layer": 0},
            "merge_down": {"keep_links": true},
            "add_group": {"name": "Trees", "layer": 0},
            "set_group": {"group": 0, "opacity": 128, "open": false},
            "delete_group": {"group": 0},
            "move_layer": {"to": 0},
            "select_layer": {"layer": 0},
            "set_layer": {"opacity": 128, "visible": false, "group": -1},
            "save": {},
            "open": {"path": "a.ochre"},
        });
        for (name, args) in rest.as_object().unwrap() {
            let fresh = samples
                .as_object_mut()
                .unwrap()
                .insert(name.clone(), args.clone());
            assert!(fresh.is_none(), "{name}");
        }
        let samples = samples.as_object().unwrap();
        assert_eq!(samples.len(), COMMANDS.len());
        for spec in COMMANDS {
            let cmd = parse(spec.name, samples[spec.name].clone()).unwrap();
            assert_eq!(cmd.name(), spec.name);
        }
    }

    #[test]
    fn unknown_command_and_parameter_are_refused() {
        assert_eq!(
            parse("smudge", json!({})),
            Err(Error::UnknownCommand("smudge".into()))
        );
        let err = parse("undo", json!({"times": 2})).unwrap_err();
        assert!(err.to_string().contains("no parameter \"times\""), "{err}");
    }

    #[test]
    fn missing_and_wrong_values_are_explained() {
        let err = parse("line", json!({"x0": 0, "y0": 0, "x1": 1, "color": 1})).unwrap_err();
        assert!(err.to_string().contains("needs \"y1\""), "{err}");
        let err = parse(
            "rect",
            json!({"x": 0, "y": 0, "width": 0, "height": 1, "color": 1}),
        )
        .unwrap_err();
        assert!(err.to_string().contains("1 to 4096"), "{err}");
        assert!(parse("pixels", json!({"points": [[0]], "color": 1})).is_err());
        assert!(parse("pixels", json!({"points": [[0, 0]], "color": 256})).is_err());
        assert!(parse("pixels", json!({"points": [[0, 0]], "color": 1.5})).is_err());
        assert!(parse("pixels", json!({"points": [[0, 0]], "color": 2.0})).is_ok());
    }

    #[test]
    fn region_is_all_or_nothing() {
        assert!(parse("view", json!({"x": 0, "y": 0})).is_err());
        assert_eq!(
            parse("view", json!({"x": 1, "y": 2, "width": 3, "height": 4})).unwrap(),
            Command::View {
                zoom: None,
                region: Some(Bounds {
                    x: 1,
                    y: 2,
                    width: 3,
                    height: 4
                }),
                grid: false,
                palette: None,
                reference: true,
            }
        );
    }

    #[test]
    fn schemas_list_required_parameters() {
        let s = spec("line").unwrap().input_schema();
        assert_eq!(s["required"], json!(["x0", "y0", "x1", "y1", "color"]));
        assert_eq!(s["additionalProperties"], json!(false));
        let names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(names.len(), unique.len());
    }
}
