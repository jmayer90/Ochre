//! The window's drawing tools: what each is called, its key, its help text,
//! and the options it keeps between uses.

use eframe::egui;
use ochre_core::shapes::{MAX_BRUSH, TipShape};
use ochre_core::texture::{Dither, MAX_SCATTER, Pattern, Texture};
use ochre_core::{Command, Ink};
use serde_json::{Value, json};

use crate::keymap::{self, Action};

/// A drawing tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Eraser,
    Line,
    Rectangle,
    Ellipse,
    Fill,
    Picker,
    Select,
    Wand,
    Move,
    /// Places the chosen tileset tile in slots (tiled documents).
    Stamp,
    /// Shifts a slot's tile round, wrapping at its edges (tiled documents).
    TileOffset,
    /// Paints a terrain, choosing each slot's tile from a terrain set
    /// (tiled documents).
    Terrain,
}

impl Tool {
    pub const ALL: [Tool; 13] = [
        Tool::Pen,
        Tool::Eraser,
        Tool::Line,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Fill,
        Tool::Picker,
        Tool::Select,
        Tool::Wand,
        Tool::Move,
        Tool::Stamp,
        Tool::TileOffset,
        Tool::Terrain,
    ];
    /// The shape tools, in the order Shift+U cycles through them.
    pub const SHAPES: [Tool; 3] = [Tool::Line, Tool::Rectangle, Tool::Ellipse];

    pub fn name(self) -> &'static str {
        match self {
            Tool::Pen => "Pen",
            Tool::Eraser => "Eraser",
            Tool::Line => "Line",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Fill => "Fill",
            Tool::Picker => "Picker",
            Tool::Select => "Select",
            Tool::Wand => "Magic wand",
            Tool::Move => "Move",
            Tool::Stamp => "Tile stamp",
            Tool::TileOffset => "Tile offset",
            Tool::Terrain => "Terrain brush",
        }
    }

    /// Whether it is the first of a group in the tool bar.
    pub fn starts_group(self) -> bool {
        matches!(self, Tool::Line | Tool::Fill | Tool::Select | Tool::Stamp)
    }

    /// Whether it works only on tiled documents.
    pub fn needs_tiles(self) -> bool {
        matches!(self, Tool::Stamp | Tool::TileOffset | Tool::Terrain)
    }

    pub fn is_shape(self) -> bool {
        Self::SHAPES.contains(&self)
    }

    /// Whether holding Alt turns it into the picker for a moment.
    pub fn alt_picks(self) -> bool {
        matches!(self, Tool::Pen | Tool::Eraser | Tool::Fill)
    }

    /// The key, as tooltips show it.
    fn key(self) -> String {
        let action = match self {
            Tool::Pen => Action::Pen,
            Tool::Eraser => Action::Eraser,
            Tool::Line | Tool::Rectangle | Tool::Ellipse => Action::Shapes,
            Tool::Fill => Action::Fill,
            Tool::Picker => Action::Picker,
            Tool::Select => Action::Select,
            Tool::Wand => Action::Wand,
            Tool::Move => Action::Move,
            Tool::Stamp => Action::Stamp,
            Tool::TileOffset => Action::TileOffset,
            Tool::Terrain => Action::TerrainBrush,
        };
        let key = keymap::shortcut(action).unwrap_or_default();
        match self {
            Tool::Pen => format!(
                "{key}; {} cycles its modes",
                keymap::shortcut(Action::PenMode).unwrap_or_default()
            ),
            t if t.is_shape() => format!(
                "{key}; {} cycles line, rectangle and ellipse",
                keymap::shortcut(Action::NextShape).unwrap_or_default()
            ),
            Tool::Picker => format!("{key}, or hold Alt with the pen, eraser or fill"),
            _ => key,
        }
    }

    pub fn tooltip(self) -> String {
        let help = match self {
            Tool::Pen => {
                "Draws with the primary colour (left button) or the secondary colour (right button).\n\
                 Shift-click: a straight line from the last point. Alt: pick a colour.\n\
                 Replace mode changes only pixels of the other colour.\n\
                 Shade mode steps each pixel along its ramp: lighter with the left button, darker with the right."
            }
            Tool::Eraser => {
                "Erases to colour 0, transparent in the starter palette.\n\
                 Shift-click: a straight line from the last point. Alt: pick a colour."
            }
            Tool::Line => {
                "Drag to draw a line, with the pen's size.\n\
                 Shift: clean angles (level, upright, 45°, two by one). Alt: from the middle."
            }
            Tool::Rectangle | Tool::Ellipse => {
                "Drag to draw, outline or filled, with the pen's size.\n\
                 Shift: square or round. Alt: from the middle. Esc while dragging: cancel."
            }
            Tool::Fill => {
                "Fills the area of one colour under the click on the current layer, or that colour everywhere.\n\
                 Alt: pick a colour."
            }
            Tool::Picker => {
                "Left-click picks the primary colour, right-click the secondary.\n\
                 From the current layer, or from all visible layers."
            }
            Tool::Select => {
                "Drag to select a rectangle; click to select nothing.\n\
                 Shift: add to the selection. Alt: take away from it.\n\
                 Drawing, fill and clear then change only selected pixels."
            }
            Tool::Wand => {
                "Click to select the area of one colour on the current layer, or that colour everywhere.\n\
                 Shift: add to the selection. Alt: take away from it."
            }
            Tool::Move => {
                "Drag to move the selected pixels (the whole layer when nothing is selected).\n\
                 Arrow keys nudge by one pixel, Shift+arrow by ten.\n\
                 Enter puts them down; Esc puts them back."
            }
            Tool::Stamp => {
                "Click or drag to place the chosen tile in slots; right-click picks up the tile under the pointer, turned as it is there.
                 Shift+H mirrors it, Shift+V flips it upside down, Shift+R turns it; the outline shows where it goes.
                 Choose a tile in the Tiles panel."
            }
            Tool::TileOffset => {
                "Drag to shift the tile under the pointer, wrapping round at its edges, to find and fix seams.
                 Every slot showing the tile follows; one drag is one undo step."
            }
            Tool::Terrain => {
                "Click or drag to paint the chosen terrain: each slot round it takes the tile of the terrain set that fits its neighbours.
                 Right button: terrain 1, usually the background. Corner sets paint where slots meet; others whole slots.
                 Choose the set and terrain in the Terrain panel; one drag is one undo step."
            }
        };
        let mut tip = format!("{} ({})\n{help}", self.name(), self.key());
        for (keys, what) in keymap::HELD {
            tip.push_str(&format!("\n{keys}: {what}."));
        }
        tip
    }
}

/// A brush's settings in the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brush {
    pub size: u32,
    pub shape: TipShape,
    pub pixel_perfect: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 1,
            shape: TipShape::Round,
            pixel_perfect: true,
        }
    }
}

/// The drawing tools' texture, shared by the pen, the eraser,
/// the shapes and fill.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureSettings {
    /// In percent, 1 to 100.
    pub density: u32,
    /// In pixels, 0 to [`MAX_SCATTER`]; strokes and lines only.
    pub scatter: u32,
    pub dither: Option<Pattern>,
    /// The dither's other pixels take the other colour; otherwise they are
    /// left as they are.
    pub dither_other: bool,
}

impl Default for TextureSettings {
    fn default() -> Self {
        Self {
            density: 100,
            scatter: 0,
            dither: None,
            dither_other: false,
        }
    }
}

impl TextureSettings {
    /// The core's texture for drawing in `color`, the other pixels of a
    /// dither in `other`.
    pub fn texture(&self, other: u8, seed: u32, scatter: bool) -> Texture {
        Texture {
            density: self.density.clamp(1, 100),
            scatter: if scatter {
                self.scatter.min(MAX_SCATTER)
            } else {
                0
            },
            seed,
            dither: self.dither.map(|pattern| Dither {
                pattern,
                other: self.dither_other.then_some(other),
            }),
        }
    }

    /// What the options bar's button says.
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.density < 100 {
            parts.push(format!("{}%", self.density));
        }
        if self.scatter > 0 {
            parts.push(format!("scatter {}", self.scatter));
        }
        if let Some(p) = self.dither {
            parts.push(pattern_label(p).to_lowercase());
        }
        if parts.is_empty() {
            "Texture: off".into()
        } else {
            format!("Texture: {}", parts.join(", "))
        }
    }

    fn to_json(self) -> Value {
        json!({
            "density": self.density,
            "scatter": self.scatter,
            "dither": self.dither.map(Pattern::name),
            "dither_other": self.dither_other,
        })
    }

    fn from_json(v: &Value) -> Self {
        let d = Self::default();
        Self {
            density: v["density"]
                .as_u64()
                .map_or(d.density, |n| (n as u32).clamp(1, 100)),
            scatter: v["scatter"]
                .as_u64()
                .map_or(d.scatter, |n| (n as u32).min(MAX_SCATTER)),
            dither: v["dither"].as_str().and_then(Pattern::parse),
            dither_other: v["dither_other"].as_bool().unwrap_or(d.dither_other),
        }
    }
}

/// A dither pattern's name in the window.
pub fn pattern_label(p: Pattern) -> &'static str {
    match p {
        Pattern::Checker => "Checker",
        Pattern::Quarter => "Quarter",
        Pattern::ThreeQuarters => "Three quarters",
        Pattern::Eighth => "Eighth",
        Pattern::Rows => "Rows",
        Pattern::Columns => "Columns",
        Pattern::Diagonal => "Diagonal",
    }
}

/// What the pen does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PenMode {
    #[default]
    Draw,
    /// Changes only pixels of the other colour (colour replace).
    Replace,
    /// Steps pixels along their ramps: lighter with the left button,
    /// darker with the right.
    Shade,
}

impl PenMode {
    pub const ALL: [PenMode; 3] = [PenMode::Draw, PenMode::Replace, PenMode::Shade];

    fn name(self) -> &'static str {
        match self {
            PenMode::Draw => "Draw",
            PenMode::Replace => "Replace",
            PenMode::Shade => "Shade",
        }
    }

    pub fn next(self) -> Self {
        match self {
            PenMode::Draw => PenMode::Replace,
            PenMode::Replace => PenMode::Shade,
            PenMode::Shade => PenMode::Draw,
        }
    }
}

/// Every tool's options, kept while the window is open.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The pen's brush, which the shape tools share.
    pub pen: Brush,
    pub eraser: Brush,
    pub pen_mode: PenMode,
    /// Shapes are drawn filled.
    pub filled: bool,
    /// Fill only the connected area.
    pub contiguous: bool,
    /// The picker looks through all visible layers.
    pub all_layers: bool,
    /// The picker picks from the reference picture where it shows.
    pub pick_reference: bool,
    /// The magic wand selects only the connected area.
    pub wand_contiguous: bool,
    /// The shape tool U returns to.
    pub last_shape: Tool,
    /// On tiled documents, drawing and fill stay inside the tile where
    /// they start.
    pub keep_in_tile: bool,
    pub texture: TextureSettings,
    /// Picks the texture's pixels; a new one for each stroke, shape or
    /// fill. Not remembered.
    pub seed: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pen: Brush::default(),
            eraser: Brush::default(),
            pen_mode: PenMode::Draw,
            filled: false,
            contiguous: true,
            all_layers: false,
            pick_reference: false,
            wand_contiguous: true,
            last_shape: Tool::Line,
            keep_in_tile: false,
            texture: TextureSettings::default(),
            seed: 0,
        }
    }
}

impl Brush {
    fn to_json(self) -> Value {
        json!({
            "size": self.size,
            "shape": self.shape.name(),
            "pixel_perfect": self.pixel_perfect,
        })
    }

    /// Reads what [`Self::to_json`] wrote; anything missing or wrong keeps
    /// the default.
    fn from_json(v: &Value) -> Self {
        let d = Self::default();
        Self {
            size: v["size"]
                .as_u64()
                .map_or(d.size, |n| (n as u32).clamp(1, MAX_BRUSH)),
            shape: v["shape"]
                .as_str()
                .and_then(TipShape::parse)
                .unwrap_or(d.shape),
            pixel_perfect: v["pixel_perfect"].as_bool().unwrap_or(d.pixel_perfect),
        }
    }
}

impl Settings {
    /// The options as remembered between runs.
    pub fn to_json(&self) -> Value {
        json!({
            "pen": self.pen.to_json(),
            "eraser": self.eraser.to_json(),
            "pen_mode": self.pen_mode.name(),
            "filled": self.filled,
            "contiguous": self.contiguous,
            "all_layers": self.all_layers,
            "pick_reference": self.pick_reference,
            "wand_contiguous": self.wand_contiguous,
            "last_shape": self.last_shape.name(),
            "keep_in_tile": self.keep_in_tile,
            "texture": self.texture.to_json(),
        })
    }

    /// Reads what [`Self::to_json`] wrote; anything missing or wrong keeps
    /// the default.
    pub fn from_json(v: &Value) -> Self {
        let d = Self::default();
        let flag = |name: &str, default: bool| v[name].as_bool().unwrap_or(default);
        Self {
            pen: Brush::from_json(&v["pen"]),
            eraser: Brush::from_json(&v["eraser"]),
            pen_mode: PenMode::ALL
                .into_iter()
                .find(|m| v["pen_mode"].as_str() == Some(m.name()))
                .unwrap_or(d.pen_mode),
            filled: flag("filled", d.filled),
            contiguous: flag("contiguous", d.contiguous),
            all_layers: flag("all_layers", d.all_layers),
            pick_reference: flag("pick_reference", d.pick_reference),
            wand_contiguous: flag("wand_contiguous", d.wand_contiguous),
            last_shape: Tool::SHAPES
                .into_iter()
                .find(|t| v["last_shape"].as_str() == Some(t.name()))
                .unwrap_or(d.last_shape),
            keep_in_tile: flag("keep_in_tile", d.keep_in_tile),
            texture: TextureSettings::from_json(&v["texture"]),
            seed: d.seed,
        }
    }

    pub fn brush(&self, tool: Tool) -> Brush {
        match tool {
            Tool::Eraser => self.eraser,
            Tool::Pen | Tool::Line | Tool::Rectangle | Tool::Ellipse => self.pen,
            _ => Brush::default(),
        }
    }

    pub fn brush_mut(&mut self, tool: Tool) -> Option<&mut Brush> {
        match tool {
            Tool::Eraser => Some(&mut self.eraser),
            Tool::Pen | Tool::Line | Tool::Rectangle | Tool::Ellipse => Some(&mut self.pen),
            _ => None,
        }
    }

    /// The ink a tool draws with from the given colours (the button's own
    /// colour first, then the other).
    pub fn ink(&self, tool: Tool, color: u8, other: u8) -> Ink {
        let brush = self.brush(tool);
        let mut ink = Ink {
            size: brush.size,
            shape: brush.shape,
            in_tile: self.keep_in_tile,
            ..Ink::color(color)
        };
        match tool {
            Tool::Eraser => ink.color = 0,
            Tool::Pen if self.pen_mode == PenMode::Replace => ink.only = Some(other),
            _ => {}
        }
        let scatter = matches!(tool, Tool::Pen | Tool::Eraser | Tool::Line);
        ink.texture = self.texture.texture(other, self.seed, scatter);
        ink
    }

    /// Takes a new seed, so the next stroke's texture differs from the
    /// last one's.
    pub fn next_seed(&mut self) {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
    }

    /// The command a shape tool draws, dragged from `from` to `to`.
    pub fn shape(
        &self,
        tool: Tool,
        from: (i32, i32),
        to: (i32, i32),
        square: bool,
        centred: bool,
        ink: Ink,
    ) -> Option<Command> {
        use ochre_core::shapes::{drag_box, snap_line};
        match tool {
            Tool::Line => {
                let to = if square { snap_line(from, to) } else { to };
                // From the middle: the line runs as far the other way.
                let from = if centred {
                    (2 * from.0 - to.0, 2 * from.1 - to.1)
                } else {
                    from
                };
                Some(Command::Line { from, to, ink })
            }
            Tool::Rectangle | Tool::Ellipse => {
                let (x, y, width, height) = drag_box(from, to, square, centred);
                let filled = self.filled;
                Some(if tool == Tool::Rectangle {
                    Command::Rect {
                        x,
                        y,
                        width,
                        height,
                        filled,
                        ink,
                    }
                } else {
                    Command::Ellipse {
                        x,
                        y,
                        width,
                        height,
                        filled,
                        ink,
                    }
                })
            }
            _ => None,
        }
    }

    /// The options bar above the canvas, for `tool`; `tiled` when the
    /// document is cut into tiles.
    pub fn options_bar(&mut self, ui: &mut egui::Ui, tool: Tool, tiled: bool, limit: u32) {
        {
            ui.strong(tool.name());
            ui.separator();
            if tool == Tool::Pen {
                ui.label("Mode");
                for mode in PenMode::ALL {
                    let tip = match mode {
                        PenMode::Draw => "Draws over anything.",
                        PenMode::Replace => {
                            "Changes only pixels of the other colour: the left button turns the secondary colour into the primary, the right button the other way."
                        }
                        PenMode::Shade => {
                            "Steps each pixel one place along its colour's ramp, once per stroke: lighter with the left button, darker with the right. Mark ramps in the palette."
                        }
                    };
                    let key = keymap::shortcut(Action::PenMode).unwrap_or_default();
                    if ui
                        .selectable_label(self.pen_mode == mode, mode.name())
                        .on_hover_text(format!("{tip}\n{key} cycles the modes."))
                        .clicked()
                    {
                        self.pen_mode = mode;
                    }
                }
                ui.separator();
            }
            if let Some(brush) = self.brush_mut(tool) {
                ui.label("Size");
                ui.add(egui::DragValue::new(&mut brush.size).range(1..=limit.clamp(1, MAX_BRUSH)))
                    .on_hover_text(format!(
                        "Brush size in pixels, 1 to {limit} (Settings). [ and ] change it."
                    ));
                for (shape, name, tip) in [
                    (
                        TipShape::Round,
                        "Round",
                        "A round brush tip (from size 3 up).",
                    ),
                    (TipShape::Square, "Square", "A square brush tip."),
                ] {
                    if ui
                        .selectable_label(brush.shape == shape, name)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        brush.shape = shape;
                    }
                }
                if matches!(tool, Tool::Pen | Tool::Eraser) {
                    ui.separator();
                    let one = brush.size == 1;
                    ui.add_enabled(
                        one,
                        egui::Checkbox::new(&mut brush.pixel_perfect, "Pixel-perfect"),
                    )
                    .on_hover_text(
                        "Drops the corner pixel of L-shaped steps, for clean 1-pixel lines.",
                    )
                    .on_disabled_hover_text("Pixel-perfect works at size 1.");
                }
            }
            match tool {
                Tool::Rectangle | Tool::Ellipse => {
                    ui.separator();
                    ui.checkbox(&mut self.filled, "Filled").on_hover_text(
                        "Fill the shape instead of drawing its outline. Shift keeps it square or round; Alt draws it from the middle.",
                    );
                }
                Tool::Fill => {
                    ui.checkbox(&mut self.contiguous, "Contiguous").on_hover_text(
                        "Fill only the connected area. Off: change that colour everywhere on the layer.",
                    );
                }
                Tool::Picker => {
                    ui.checkbox(&mut self.all_layers, "All layers").on_hover_text(
                        "Pick from the topmost visible layer with a colour there. Off: the current layer only.",
                    );
                    ui.checkbox(&mut self.pick_reference, "Reference").on_hover_text(
                        "Pick from the reference picture where it shows: the nearest palette colour to it.",
                    );
                }
                Tool::Select => {
                    ui.weak("Shift adds to the selection, Alt takes away.");
                }
                Tool::Wand => {
                    ui.checkbox(&mut self.wand_contiguous, "Contiguous").on_hover_text(
                        "Select only the connected area. Off: that colour everywhere on the layer.",
                    );
                    ui.weak("Shift adds to the selection, Alt takes away.");
                }
                Tool::Move => {
                    ui.weak("Arrows nudge (Shift: ten pixels). Enter puts down, Esc puts back.");
                }
                _ => {}
            }
            let drawing = matches!(
                tool,
                Tool::Pen
                    | Tool::Eraser
                    | Tool::Line
                    | Tool::Rectangle
                    | Tool::Ellipse
                    | Tool::Fill
            );
            if drawing {
                ui.separator();
                let scatter = matches!(tool, Tool::Pen | Tool::Eraser | Tool::Line);
                texture_menu(ui, &mut self.texture, scatter);
            }
            if tiled && drawing {
                ui.separator();
                ui.checkbox(&mut self.keep_in_tile, "Keep in tile").on_hover_text(
                    "Change only pixels inside the tile where the stroke, shape or fill starts.",
                );
            }
        }
    }
}

/// The Texture button and its menu: density, scatter and dither.
fn texture_menu(ui: &mut egui::Ui, t: &mut TextureSettings, scatter: bool) {
    let label = t.label();
    let open = ui
        .menu_button(label.clone(), |ui| {
            ui.set_min_width(220.0);
            egui::Grid::new("ochre-texture").num_columns(2).show(ui, |ui| {
                ui.label("Density");
                ui.add(egui::Slider::new(&mut t.density, 1..=100).suffix("%"))
                    .on_hover_text("The share of pixels drawn. Each stroke picks other pixels.");
                ui.end_row();
                ui.label("Scatter");
                ui.add_enabled(
                    scatter,
                    egui::Slider::new(&mut t.scatter, 0..=MAX_SCATTER).suffix(" px"),
                )
                .on_hover_text("How far each dab may wander from the stroke.")
                .on_disabled_hover_text("Scatter moves the dabs of strokes and lines.");
                ui.end_row();
            });
            ui.separator();
            ui.label("Dither");
            if ui
                .selectable_label(t.dither.is_none(), "None")
                .on_hover_text("Draw every pixel in the colour.")
                .clicked()
            {
                t.dither = None;
            }
            for p in Pattern::all() {
                ui.horizontal(|ui| {
                    pattern_swatch(ui, p);
                    if ui
                        .selectable_label(t.dither == Some(p), pattern_label(p))
                        .on_hover_text(
                            "The colour goes on the pattern's pixels; the pattern lines up with the canvas, so strokes join.",
                        )
                        .clicked()
                    {
                        t.dither = Some(p);
                    }
                });
            }
            ui.add_enabled(
                t.dither.is_some(),
                egui::Checkbox::new(&mut t.dither_other, "Other pixels in the other colour"),
            )
            .on_hover_text(
                "The pixels off the pattern take the other colour (the secondary with the left button). Off: they are left as they are.",
            );
            ui.separator();
            if ui.button("Plain").on_hover_text("Turn the texture off.").clicked() {
                *t = TextureSettings {
                    dither_other: t.dither_other,
                    ..TextureSettings::default()
                };
            }
        })
        .response;
    open.on_hover_text("Density, scatter and dither for drawing.");
}

/// A pattern's 8 by 8 pixels, drawn small.
fn pattern_swatch(ui: &mut egui::Ui, p: Pattern) {
    const CELL: f32 = 2.0;
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(CELL * 8.0, CELL * 8.0), egui::Sense::hover());
    let painter = ui.painter();
    let (on, off) = (
        ui.visuals().strong_text_color(),
        ui.visuals().extreme_bg_color,
    );
    painter.rect_filled(rect, 0, off);
    for y in 0..8 {
        for x in 0..8 {
            if p.on(x, y) {
                let min = rect.min + egui::vec2(x as f32 * CELL, y as f32 * CELL);
                painter.rect_filled(
                    egui::Rect::from_min_size(min, egui::vec2(CELL, CELL)),
                    0,
                    on,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inks_follow_the_tool_and_mode() {
        let mut s = Settings::default();
        assert_eq!(s.ink(Tool::Pen, 5, 3).color, 5);
        assert_eq!(s.ink(Tool::Eraser, 5, 3).color, 0);
        s.pen_mode = PenMode::Replace;
        let ink = s.ink(Tool::Pen, 5, 3);
        assert_eq!((ink.color, ink.only), (5, Some(3)));
        assert_eq!(s.ink(Tool::Line, 5, 3).only, None, "only the pen replaces");
        s.pen.size = 4;
        assert_eq!(
            s.ink(Tool::Ellipse, 1, 0).size,
            4,
            "shapes use the pen's size"
        );
        assert_eq!(s.ink(Tool::Eraser, 1, 0).size, 1);
    }

    #[test]
    fn texture_reaches_the_ink_and_is_remembered() {
        let mut s = Settings::default();
        assert!(s.ink(Tool::Pen, 1, 2).texture.is_plain());
        s.texture = TextureSettings {
            density: 40,
            scatter: 3,
            dither: Some(Pattern::Quarter),
            dither_other: true,
        };
        s.next_seed();
        let ink = s.ink(Tool::Pen, 1, 2);
        assert_eq!(ink.texture.density, 40);
        assert_eq!(ink.texture.scatter, 3);
        assert_eq!(ink.texture.seed, s.seed);
        assert_eq!(
            ink.texture.dither,
            Some(Dither {
                pattern: Pattern::Quarter,
                other: Some(2)
            })
        );
        assert_eq!(s.ink(Tool::Rectangle, 1, 2).texture.scatter, 0);
        assert_eq!(s.texture.label(), "Texture: 40%, scatter 3, quarter");
        let back = Settings::from_json(&s.to_json());
        assert_eq!(back.texture, s.texture);
        let odd = Settings::from_json(
            &json!({"texture": {"density": 0, "scatter": 99, "dither": "plaid"}}),
        );
        assert_eq!(
            (odd.texture.density, odd.texture.scatter, odd.texture.dither),
            (1, 32, None)
        );
    }

    #[test]
    fn shapes_from_a_drag() {
        let s = Settings::default();
        let ink = Ink::color(1);
        assert_eq!(
            s.shape(Tool::Line, (2, 2), (5, 4), false, true, ink),
            Some(Command::Line {
                from: (-1, 0),
                to: (5, 4),
                ink
            })
        );
        assert!(matches!(
            s.shape(Tool::Ellipse, (5, 5), (7, 6), true, true, ink),
            Some(Command::Ellipse {
                x: 3,
                y: 3,
                width: 5,
                height: 5,
                ..
            })
        ));
        assert_eq!(s.shape(Tool::Fill, (0, 0), (1, 1), false, false, ink), None);
    }
}
