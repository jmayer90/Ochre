//! The document: a palette and a stack of layers of palette indices.

use std::sync::Arc;

use crate::animation::Animation;
use crate::render::Image;
use crate::selection::Mask;
use crate::symmetry::{Mirror, Symmetry};
use crate::terrain::TerrainSet;
use crate::tiles::{Grid, RandomMix, Tile, TileRef, oriented};
use crate::{Error, Palette, Rgba};

/// The largest canvas side, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// The most layers a document can have.
pub const MAX_LAYERS: usize = 256;

/// A rectangle of pixels, used for regions and for what an edit changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Where the old picture goes when the canvas is resized, row by row from
/// the top left.
pub const ANCHORS: &[&str] = &[
    "top_left",
    "top",
    "top_right",
    "left",
    "centre",
    "right",
    "bottom_left",
    "bottom",
    "bottom_right",
];

/// The canvas size, every layer's pixels and slot links, the tile grid and
/// the tileset: everything a resize, crop or recolour can change, for
/// undoing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Canvas {
    pub width: u32,
    pub height: u32,
    pub layers: Vec<Vec<u8>>,
    pub slots: Vec<Vec<Option<TileRef>>>,
    pub grid: Option<Grid>,
    pub tiles: Vec<Tile>,
    /// Animations name runs of slots, so they move with them.
    pub animations: Vec<Animation>,
    /// Terrain sets name tiles, so they follow the tileset.
    pub terrains: Vec<TerrainSet>,
    /// So does the random stamp's mix.
    pub mix: Option<RandomMix>,
}

/// The largest reference picture, per side.
pub const MAX_REFERENCE_SIDE: u32 = 8192;
/// The reference's scale, in percent, goes from 1 to this.
pub const MAX_REFERENCE_SCALE: u32 = 6400;

/// A full-colour picture shown above or below the drawing, to trace or
/// compare against. It is never drawn on, picked from (unless asked),
/// exported or flattened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub image: Arc<Image>,
    /// Where its top-left corner sits, in canvas pixels.
    pub x: i32,
    pub y: i32,
    /// Its size, in percent: 100 is one of its pixels per canvas pixel.
    pub scale: u32,
    pub opacity: u8,
    /// Shown over the drawing rather than under it.
    pub above: bool,
    pub visible: bool,
}

impl Reference {
    /// A reference at the top-left corner, at full size, half see-through,
    /// under the drawing.
    pub fn new(image: Image) -> Self {
        Self {
            image: Arc::new(image),
            x: 0,
            y: 0,
            scale: 100,
            opacity: 128,
            above: false,
            visible: true,
        }
    }

    /// Its colour over the middle of canvas pixel (x, y), with its opacity
    /// applied; `None` where it does not reach.
    pub fn sample(&self, x: i32, y: i32) -> Option<Rgba> {
        let c = self.color_at(x, y)?;
        let a = (c.a as u32 * self.opacity as u32 + 127) / 255;
        Some(Rgba { a: a as u8, ..c })
    }

    /// Its own colour over the middle of canvas pixel (x, y), ignoring its
    /// opacity; `None` where it does not reach.
    pub fn color_at(&self, x: i32, y: i32) -> Option<Rgba> {
        let scale = self.scale.max(1) as i64;
        // Canvas pixel centres, in hundredths of a pixel, over the scale.
        let ix = ((x - self.x) as i64 * 200 + 100).div_euclid(2 * scale);
        let iy = ((y - self.y) as i64 * 200 + 100).div_euclid(2 * scale);
        let (w, h) = (self.image.width as i64, self.image.height as i64);
        if ix < 0 || iy < 0 || ix >= w || iy >= h {
            return None;
        }
        let at = ((iy * w + ix) * 4) as usize;
        let p = &self.image.rgba[at..at + 4];
        Some(Rgba::new(p[0], p[1], p[2], p[3]))
    }

    /// The scale and place that fit it inside a `width` by `height` canvas,
    /// as large as fits, centred.
    pub fn fitted(&self, width: u32, height: u32) -> (u32, i32, i32) {
        let (w, h) = (self.image.width as u64, self.image.height as u64);
        let scale = (width as u64 * 100 / w)
            .min(height as u64 * 100 / h)
            .clamp(1, MAX_REFERENCE_SCALE as u64);
        let (sw, sh) = (w * scale / 100, h * scale / 100);
        let x = (width as i64 - sw as i64) / 2;
        let y = (height as i64 - sh as i64) / 2;
        (scale as u32, x as i32, y as i32)
    }

    /// Its size on the canvas, in canvas pixels (rounded down).
    pub fn size_on_canvas(&self) -> (u32, u32) {
        let s = self.scale as u64;
        (
            (self.image.width as u64 * s / 100) as u32,
            (self.image.height as u64 * s / 100) as u32,
        )
    }
}

/// How a layer's colours mix with what lies below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    /// The layer covers what is below, by its opacity.
    #[default]
    Normal,
    /// Darkens: the colours multiplied.
    Multiply,
    /// Lightens: the opposite of multiply.
    Screen,
    /// Lightens: the colours added.
    Add,
    /// The darker of the two, channel by channel.
    Darken,
    /// The lighter of the two, channel by channel.
    Lighten,
    /// How far apart the two are, channel by channel.
    Difference,
}

impl Blend {
    pub const ALL: [Blend; 7] = [
        Blend::Normal,
        Blend::Multiply,
        Blend::Screen,
        Blend::Add,
        Blend::Darken,
        Blend::Lighten,
        Blend::Difference,
    ];
    /// The names commands and files use, in the order of [`Self::ALL`].
    pub const NAMES: [&'static str; 7] = [
        "normal",
        "multiply",
        "screen",
        "add",
        "darken",
        "lighten",
        "difference",
    ];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .position(|&n| n == name)
            .map(|i| Self::ALL[i])
    }

    /// One channel of the layer (`top`) mixed with what is below
    /// (`bottom`), before opacity.
    pub fn channel(self, bottom: u8, top: u8) -> u8 {
        let (b, t) = (bottom as u32, top as u32);
        (match self {
            Blend::Normal => t,
            Blend::Multiply => (b * t + 127) / 255,
            Blend::Screen => 255 - ((255 - b) * (255 - t) + 127) / 255,
            Blend::Add => (b + t).min(255),
            Blend::Darken => b.min(t),
            Blend::Lighten => b.max(t),
            Blend::Difference => b.abs_diff(t),
        }) as u8
    }
}

/// A layer's settings, apart from its pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerProps {
    pub name: String,
    pub visible: bool,
    /// 0 (invisible) to 255 (opaque).
    pub opacity: u8,
    pub blend: Blend,
    /// The group the layer is in, an index into the document's groups.
    /// A group's layers sit together in the stack.
    pub group: Option<u16>,
}

impl LayerProps {
    /// A visible, opaque, normal layer.
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            visible: true,
            opacity: 255,
            blend: Blend::Normal,
            group: None,
        }
    }
}

/// A group of layers (one level, no groups in groups): its visibility,
/// opacity, solo and mute apply to every layer in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub visible: bool,
    /// 0 to 255, multiplied into each layer's own opacity.
    pub opacity: u8,
    /// Shown unfolded in the layers panel. Saved, but not an undo step.
    pub open: bool,
    /// Solo and mute, as for a layer: not saved, not undone.
    pub view: LayerView,
}

impl Group {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            visible: true,
            opacity: 255,
            open: true,
            view: LayerView::default(),
        }
    }
}

/// How the window shows a layer for now, apart from its settings: not
/// saved, not undone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerView {
    /// Shown while any layer is soloed; the others are not.
    pub solo: bool,
    /// Hidden for now, apart from its visibility.
    pub mute: bool,
}

/// One layer: its settings and one palette index per pixel, row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub props: LayerProps,
    pub view: LayerView,
    pixels: Vec<u8>,
    /// On a tiled document, each slot's link to a tile, along rows; empty
    /// when no slot is linked.
    slots: Vec<Option<TileRef>>,
}

impl Layer {
    pub(crate) fn blank(name: String, width: u32, height: u32) -> Self {
        Self {
            props: LayerProps::named(name),
            view: LayerView::default(),
            pixels: vec![0; width as usize * height as usize],
            slots: Vec::new(),
        }
    }

    /// A layer from stored pixels; the caller checks the size.
    pub(crate) fn from_parts(props: LayerProps, pixels: Vec<u8>) -> Self {
        Self {
            props,
            view: LayerView::default(),
            pixels,
            slots: Vec::new(),
        }
    }

    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    pub(crate) fn pixels_mut(&mut self) -> &mut [u8] {
        &mut self.pixels
    }

    /// Each slot's link to a tile; empty when none is linked.
    pub fn slots(&self) -> &[Option<TileRef>] {
        &self.slots
    }

    /// The tile linked at `slot`, if any.
    pub fn slot(&self, slot: usize) -> Option<TileRef> {
        self.slots.get(slot).copied().flatten()
    }

    /// Whether any slot is linked.
    pub fn has_links(&self) -> bool {
        self.slots.iter().any(Option::is_some)
    }
}

/// An indexed-colour picture in layers. Every pixel of every layer is an
/// index into the one palette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    /// A picture to trace or compare against, in full colour. Never drawn
    /// on, exported or flattened.
    reference: Option<Reference>,
    width: u32,
    height: u32,
    palette: Palette,
    /// Bottom to top. Never empty.
    layers: Vec<Layer>,
    /// The layer drawing commands act on.
    current: usize,
    /// The selected pixels; drawing changes only these. `None` when nothing
    /// is selected. Not saved in the file.
    selection: Option<Arc<Mask>>,
    /// The tile size, on a tiled document.
    grid: Option<Grid>,
    /// The tileset, shared by every layer. Empty without a grid.
    tiles: Vec<Tile>,
    /// The mirror axes drawing follows.
    symmetry: Symmetry,
    /// Named runs of slots played as frames, on a tiled document.
    animations: Vec<Animation>,
    /// Terrain sets over the tileset, on a tiled document.
    terrains: Vec<TerrainSet>,
    /// The random stamp's mix, kept with the document.
    mix: Option<RandomMix>,
    /// Groups of layers; each layer names its own.
    groups: Vec<Group>,
}

impl Document {
    /// A canvas with one layer filled with colour 0.
    pub fn new(width: u32, height: u32, palette: Palette) -> Result<Self, Error> {
        check_side("width", width)?;
        check_side("height", height)?;
        Ok(Self {
            width,
            height,
            palette,
            layers: vec![Layer::blank("Layer 1".into(), width, height)],
            current: 0,
            selection: None,
            reference: None,
            symmetry: Symmetry::default(),
            animations: Vec::new(),
            terrains: Vec::new(),
            mix: None,
            grid: None,
            tiles: Vec::new(),
            groups: Vec::new(),
        })
    }

    /// A document from stored parts, checked: sizes, palette indices, and
    /// the current layer.
    pub(crate) fn from_parts(
        width: u32,
        height: u32,
        palette: Palette,
        layers: Vec<Layer>,
        current: usize,
    ) -> Result<Self, Error> {
        check_side("width", width)?;
        check_side("height", height)?;
        if layers.is_empty() || layers.len() > MAX_LAYERS {
            return Err(Error::invalid(format!(
                "a document has 1 to {MAX_LAYERS} layers, not {}",
                layers.len()
            )));
        }
        let size = width as usize * height as usize;
        for (i, layer) in layers.iter().enumerate() {
            if layer.pixels.len() != size {
                return Err(Error::invalid(format!(
                    "layer {i} has {} pixels, but a {width}x{height} canvas needs {size}",
                    layer.pixels.len()
                )));
            }
            if let Some(&bad) = layer.pixels.iter().find(|&&p| p as usize >= palette.len()) {
                return Err(Error::invalid(format!(
                    "layer {i} uses colour {bad}, but the palette has only {} colours",
                    palette.len()
                )));
            }
        }
        if current >= layers.len() {
            return Err(Error::invalid(format!(
                "the current layer is {current}, but there are only {} layers",
                layers.len()
            )));
        }
        Ok(Self {
            width,
            height,
            palette,
            layers,
            current,
            selection: None,
            reference: None,
            symmetry: Symmetry::default(),
            animations: Vec::new(),
            terrains: Vec::new(),
            mix: None,
            grid: None,
            tiles: Vec::new(),
            groups: Vec::new(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Bottom to top.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// The layers that show, bottom first: visible, not fully
    /// transparent, not muted, and soloed if any layer is.
    pub fn shown_layers(&self) -> Vec<usize> {
        let solo =
            self.layers.iter().any(|l| l.view.solo) || self.groups.iter().any(|g| g.view.solo);
        (0..self.layers.len())
            .filter(|&i| {
                let l = &self.layers[i];
                let g = self.group_of(i);
                let muted = l.view.mute || g.is_some_and(|g| g.view.mute);
                let soloed = l.view.solo || g.is_some_and(|g| g.view.solo);
                self.layer_visible(i) && self.layer_opacity(i) > 0 && !muted && (!solo || soloed)
            })
            .collect()
    }

    /// The group layer `index` is in, if any.
    pub fn group_of(&self, index: usize) -> Option<&Group> {
        let g = self.layers.get(index)?.props.group?;
        self.groups.get(g as usize)
    }

    /// Whether a layer is visible, its group too.
    pub fn layer_visible(&self, index: usize) -> bool {
        self.layers[index].props.visible && self.group_of(index).is_none_or(|g| g.visible)
    }

    /// A layer's opacity with its group's.
    pub fn layer_opacity(&self, index: usize) -> u8 {
        let own = self.layers[index].props.opacity as u32;
        match self.group_of(index) {
            Some(g) => ((own * g.opacity as u32 + 127) / 255) as u8,
            None => own as u8,
        }
    }

    /// The groups of layers.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Sets the groups; solo and mute, which undo does not touch, stay
    /// with each group as it was.
    pub(crate) fn set_groups(&mut self, groups: Vec<Group>) {
        let views: Vec<LayerView> = self.groups.iter().map(|g| g.view).collect();
        self.groups = groups;
        for (g, view) in self.groups.iter_mut().zip(views) {
            g.view = view;
        }
    }

    /// Sets the groups as read from a file.
    pub(crate) fn load_groups(&mut self, groups: Vec<Group>) {
        self.groups = groups;
    }

    pub(crate) fn group_mut(&mut self, index: usize) -> &mut Group {
        &mut self.groups[index]
    }

    /// Where a group's layers are in the stack, bottom and top, if it has
    /// any.
    pub fn group_span(&self, group: usize) -> Option<(usize, usize)> {
        let mut members =
            (0..self.layers.len()).filter(|&i| self.layers[i].props.group == Some(group as u16));
        let bottom = members.next()?;
        Some((bottom, members.next_back().unwrap_or(bottom)))
    }

    /// The same document as saved: every layer's view settings (solo,
    /// mute) back to normal.
    pub fn without_view(&self) -> std::borrow::Cow<'_, Document> {
        if self.layers.iter().all(|l| l.view == LayerView::default())
            && self.groups.iter().all(|g| g.view == LayerView::default())
        {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut doc = self.clone();
        for l in &mut doc.layers {
            l.view = LayerView::default();
        }
        for g in &mut doc.groups {
            g.view = LayerView::default();
        }
        std::borrow::Cow::Owned(doc)
    }

    /// The index of the layer drawing acts on.
    pub fn current_layer(&self) -> usize {
        self.current
    }

    /// The current layer's palette indices, row-major.
    pub fn pixels(&self) -> &[u8] {
        &self.layers[self.current].pixels
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && (x as u32) < self.width && (y as u32) < self.height
    }

    /// The current layer's palette index at a point, or `None` outside the
    /// canvas.
    pub fn get(&self, x: i32, y: i32) -> Option<u8> {
        self.contains(x, y)
            .then(|| self.pixels()[y as usize * self.width as usize + x as usize])
    }

    /// The highest palette index any pixel of any layer uses.
    pub fn highest_index_used(&self) -> u8 {
        self.layers
            .iter()
            .filter_map(|l| l.pixels.iter().copied().max())
            .max()
            .unwrap_or(0)
    }

    /// Fails unless `index` names a layer.
    pub fn check_layer(&self, index: usize) -> Result<(), Error> {
        if index < self.layers.len() {
            Ok(())
        } else {
            Err(Error::invalid(format!(
                "there is no layer {index}; layers are 0 (bottom) to {}",
                self.layers.len() - 1
            )))
        }
    }

    /// The selected pixels, if anything is selected.
    pub fn selection(&self) -> Option<&Mask> {
        self.selection.as_deref()
    }

    /// The selection, shared: a new one is a new `Arc`, so comparing
    /// pointers says whether it changed.
    pub fn selection_shared(&self) -> Option<Arc<Mask>> {
        self.selection.clone()
    }

    pub(crate) fn set_selection(&mut self, selection: Option<Arc<Mask>>) {
        self.selection = selection;
    }

    /// The animations, in the order they were made.
    pub fn animations(&self) -> &[Animation] {
        &self.animations
    }

    /// The animation called `name`, with its place in the list.
    pub fn animation(&self, name: &str) -> Option<(usize, &Animation)> {
        self.animations
            .iter()
            .enumerate()
            .find(|(_, a)| a.name == name)
    }

    pub(crate) fn set_animations(&mut self, animations: Vec<Animation>) {
        self.animations = animations;
    }

    /// The terrain sets, in the order they were made.
    pub fn terrain_sets(&self) -> &[TerrainSet] {
        &self.terrains
    }

    /// The terrain set called `name`, with its place in the list.
    pub fn terrain_set(&self, name: &str) -> Option<(usize, &TerrainSet)> {
        self.terrains
            .iter()
            .enumerate()
            .find(|(_, t)| t.name == name)
    }

    pub(crate) fn set_terrain_sets(&mut self, terrains: Vec<TerrainSet>) {
        self.terrains = terrains;
    }

    /// The random stamp's mix, if one is kept.
    pub fn tile_mix(&self) -> Option<&RandomMix> {
        self.mix.as_ref()
    }

    pub(crate) fn set_tile_mix(&mut self, mix: Option<RandomMix>) {
        self.mix = mix;
    }

    /// The mirror axes drawing follows.
    pub fn symmetry(&self) -> Symmetry {
        self.symmetry
    }

    pub(crate) fn set_symmetry(&mut self, symmetry: Symmetry) {
        self.symmetry = symmetry;
    }

    /// Where drawing is mirrored to, if any axis is on.
    pub fn mirror(&self) -> Option<Mirror> {
        self.symmetry.mirror(self.width, self.height, self.grid)
    }

    /// The reference picture, if there is one.
    pub fn reference(&self) -> Option<&Reference> {
        self.reference.as_ref()
    }

    pub(crate) fn set_reference(&mut self, reference: Option<Reference>) {
        self.reference = reference;
    }

    /// A layer's pixels to change, and the selection limiting them.
    pub(crate) fn layer_and_selection_mut(&mut self, index: usize) -> (&mut [u8], Option<&Mask>) {
        (&mut self.layers[index].pixels, self.selection.as_deref())
    }

    /// Every layer cut down to `rect`, which lies on the canvas.
    pub(crate) fn cropped(&self, rect: Bounds) -> Canvas {
        let w = self.width as usize;
        let (x, y) = (rect.x as usize, rect.y as usize);
        let (cw, ch) = (rect.width as usize, rect.height as usize);
        let layers = self
            .layers
            .iter()
            .map(|l| {
                let mut out = Vec::with_capacity(cw * ch);
                for row in y..y + ch {
                    out.extend_from_slice(&l.pixels[row * w + x..row * w + x + cw]);
                }
                out
            })
            .collect();
        Canvas {
            width: rect.width,
            height: rect.height,
            layers,
            slots: self.shifted_slots(rect.width, rect.height, -(rect.x as i64), -(rect.y as i64)),
            grid: self.grid,
            tiles: self.tiles.clone(),
            animations: self.shifted_animations(
                rect.width,
                rect.height,
                -(rect.x as i64),
                -(rect.y as i64),
            ),
            terrains: self.terrains.clone(),
            mix: self.mix.clone(),
        }
    }

    pub(crate) fn canvas(&self) -> Canvas {
        Canvas {
            width: self.width,
            height: self.height,
            layers: self.layers.iter().map(|l| l.pixels.clone()).collect(),
            slots: self.layers.iter().map(|l| l.slots.clone()).collect(),
            grid: self.grid,
            tiles: self.tiles.clone(),
            animations: self.animations.clone(),
            terrains: self.terrains.clone(),
            mix: self.mix.clone(),
        }
    }

    /// Every layer's slot links on a `width` by `height` canvas whose
    /// corner moved by (dx, dy) pixels. Links move only by whole tiles; a
    /// move that is not whole tiles drops them all.
    fn shifted_slots(
        &self,
        width: u32,
        height: u32,
        dx: i64,
        dy: i64,
    ) -> Vec<Vec<Option<TileRef>>> {
        let unlinked = || vec![Vec::new(); self.layers.len()];
        let Some(g) = self.grid else {
            return unlinked();
        };
        let (tw, th) = (g.tile_width as i64, g.tile_height as i64);
        if dx % tw != 0
            || dy % th != 0
            || !width.is_multiple_of(g.tile_width)
            || !height.is_multiple_of(g.tile_height)
        {
            return unlinked();
        }
        let (old_cols, old_rows) = (g.columns(self.width) as i64, g.rows(self.height) as i64);
        let (cols, rows) = (g.columns(width) as i64, g.rows(height) as i64);
        let (sx, sy) = (dx / tw, dy / th);
        self.layers
            .iter()
            .map(|l| {
                if !l.has_links() {
                    return Vec::new();
                }
                let mut out = vec![None; (cols * rows) as usize];
                for r in 0..old_rows {
                    for c in 0..old_cols {
                        let (nc, nr) = (c + sx, r + sy);
                        if (0..cols).contains(&nc) && (0..rows).contains(&nr) {
                            out[(nr * cols + nc) as usize] = l.slot((r * old_cols + c) as usize);
                        }
                    }
                }
                out
            })
            .collect()
    }

    /// The animations on a `width` by `height` canvas whose corner moved by
    /// (dx, dy) pixels: each keeps its first frame's slot where that slot
    /// went, and goes if it no longer fits.
    fn shifted_animations(&self, width: u32, height: u32, dx: i64, dy: i64) -> Vec<Animation> {
        let Some(g) = self.grid else {
            return Vec::new();
        };
        let (tw, th) = (g.tile_width as i64, g.tile_height as i64);
        if dx % tw != 0 || dy % th != 0 {
            return Vec::new();
        }
        let old_cols = g.columns(self.width) as i64;
        let (cols, rows) = (g.columns(width) as i64, g.rows(height) as i64);
        self.animations
            .iter()
            .filter_map(|a| {
                let (c, r) = (
                    a.start as i64 % old_cols + dx / tw,
                    a.start as i64 / old_cols + dy / th,
                );
                let start = r * cols + c;
                ((0..cols).contains(&c)
                    && r >= 0
                    && start as usize + a.len() <= (cols * rows) as usize)
                    .then(|| Animation {
                        start: start as usize,
                        ..a.clone()
                    })
            })
            .collect()
    }

    /// Every pixel on every layer, and every tile, through `map`.
    pub(crate) fn renumber(&mut self, map: &[u8; 256]) {
        for layer in &mut self.layers {
            for p in &mut layer.pixels {
                *p = map[*p as usize];
            }
        }
        for tile in &mut self.tiles {
            *tile = tile.iter().map(|&p| map[p as usize]).collect();
        }
    }

    /// How many pixels use each colour, over every layer and tile.
    pub fn usage(&self) -> [u64; 256] {
        // Four tallies, so runs of one colour do not wait on each other.
        let mut counts = [[0u32; 256]; 4];
        for layer in &self.layers {
            let (quads, rest) = layer.pixels.as_chunks::<4>();
            for q in quads {
                counts[0][q[0] as usize] += 1;
                counts[1][q[1] as usize] += 1;
                counts[2][q[2] as usize] += 1;
                counts[3][q[3] as usize] += 1;
            }
            for &p in rest {
                counts[0][p as usize] += 1;
            }
        }
        for tile in &self.tiles {
            for &p in tile.iter() {
                counts[1][p as usize] += 1;
            }
        }
        std::array::from_fn(|i| counts.iter().map(|c| c[i] as u64).sum())
    }

    pub(crate) fn set_canvas(&mut self, canvas: &Canvas) {
        self.width = canvas.width;
        self.height = canvas.height;
        for (layer, pixels) in self.layers.iter_mut().zip(&canvas.layers) {
            layer.pixels.clone_from(pixels);
        }
        for (layer, slots) in self.layers.iter_mut().zip(&canvas.slots) {
            layer.slots.clone_from(slots);
        }
        self.grid = canvas.grid;
        self.tiles.clone_from(&canvas.tiles);
        self.animations.clone_from(&canvas.animations);
        self.terrains.clone_from(&canvas.terrains);
        self.mix.clone_from(&canvas.mix);
    }

    /// Where the old picture's corner lands when resizing to `width` by
    /// `height` with `anchor`.
    pub(crate) fn anchor_offset(&self, width: u32, height: u32, anchor: usize) -> (i64, i64) {
        let place = |old: u32, new: u32, at: usize| -> i64 {
            let room = new as i64 - old as i64;
            match at {
                0 => 0,
                1 => room.div_euclid(2),
                _ => room,
            }
        };
        (
            place(self.width, width, anchor % 3),
            place(self.height, height, anchor / 3),
        )
    }

    /// Every layer on a `width` by `height` canvas, the old picture placed
    /// by `anchor` (an index into [`ANCHORS`]); new pixels are colour 0 and
    /// pixels that fall outside are cut off. Centred, an odd difference
    /// puts the extra pixel right and below.
    pub(crate) fn resized(&self, width: u32, height: u32, anchor: usize) -> Canvas {
        let (dx, dy) = self.anchor_offset(width, height, anchor);
        // The columns of the old picture that land on the new canvas.
        let x0 = (-dx).max(0);
        let x1 = (width as i64 - dx).min(self.width as i64);
        let layers = self
            .layers
            .iter()
            .map(|layer| {
                let mut out = vec![0; width as usize * height as usize];
                if x0 < x1 {
                    for y in 0..self.height as i64 {
                        let ny = y + dy;
                        if ny < 0 || ny >= height as i64 {
                            continue;
                        }
                        let from = (y * self.width as i64 + x0) as usize;
                        let to = (ny * width as i64 + x0 + dx) as usize;
                        let n = (x1 - x0) as usize;
                        out[to..to + n].copy_from_slice(&layer.pixels[from..from + n]);
                    }
                }
                out
            })
            .collect();
        Canvas {
            width,
            height,
            layers,
            slots: self.shifted_slots(width, height, dx, dy),
            grid: self.grid,
            tiles: self.tiles.clone(),
            animations: self.shifted_animations(width, height, dx, dy),
            terrains: self.terrains.clone(),
            mix: self.mix.clone(),
        }
    }

    pub(crate) fn layer_mut(&mut self, index: usize) -> &mut Layer {
        &mut self.layers[index]
    }

    pub(crate) fn insert_layer(&mut self, index: usize, layer: Layer) {
        self.layers.insert(index, layer);
    }

    pub(crate) fn remove_layer(&mut self, index: usize) -> Layer {
        let layer = self.layers.remove(index);
        self.current = self.current.min(self.layers.len() - 1);
        layer
    }

    pub(crate) fn move_layer(&mut self, from: usize, to: usize) {
        let layer = self.layers.remove(from);
        self.layers.insert(to, layer);
    }

    /// Selects a layer, clamped to the stack.
    pub(crate) fn set_current(&mut self, index: usize) {
        self.current = index.min(self.layers.len() - 1);
    }

    /// The tile size, on a tiled document.
    pub fn grid(&self) -> Option<Grid> {
        self.grid
    }

    /// The tileset.
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// Slots across and down; (1, 1) without a grid.
    pub fn slot_counts(&self) -> (u32, u32) {
        self.grid
            .map_or((1, 1), |g| (g.columns(self.width), g.rows(self.height)))
    }

    /// The slot holding canvas pixel (x, y), on a tiled document.
    pub fn slot_at(&self, x: i32, y: i32) -> Option<usize> {
        let g = self.grid?;
        self.contains(x, y)
            .then(|| g.slot_at(x as u32, y as u32, self.width))
    }

    /// The pixels a slot covers.
    pub fn slot_bounds(&self, slot: usize) -> Option<Bounds> {
        let g = self.grid?;
        let (x, y) = g.slot_origin(slot, self.width);
        Some(Bounds {
            x: x as i32,
            y: y as i32,
            width: g.tile_width,
            height: g.tile_height,
        })
    }

    /// Whether any slot on any layer is linked to a tile.
    pub fn has_links(&self) -> bool {
        self.layers.iter().any(Layer::has_links)
    }

    /// Every slot linked to `tile`: (layer, slot, link).
    pub fn instances(&self, tile: usize) -> Vec<(usize, usize, TileRef)> {
        let mut out = Vec::new();
        for (l, layer) in self.layers.iter().enumerate() {
            for (s, r) in layer.slots.iter().enumerate() {
                if let Some(r) = r.filter(|r| r.tile as usize == tile) {
                    out.push((l, s, r));
                }
            }
        }
        out
    }

    /// A slot's pixels on a layer, row by row.
    pub fn slot_pixels(&self, layer: usize, slot: usize) -> Vec<u8> {
        let Some(b) = self.slot_bounds(slot) else {
            return Vec::new();
        };
        let w = self.width as usize;
        let mut out = Vec::with_capacity(b.width as usize * b.height as usize);
        let pixels = &self.layers[layer].pixels;
        for y in b.y as usize..b.y as usize + b.height as usize {
            let from = y * w + b.x as usize;
            out.extend_from_slice(&pixels[from..from + b.width as usize]);
        }
        out
    }

    /// The canvas index of pixel (x, y) of a tile linked at `slot` with
    /// `link`.
    pub(crate) fn tile_pixel_on_canvas(
        &self,
        slot: usize,
        link: TileRef,
        tx: u32,
        ty: u32,
    ) -> usize {
        let g = self.grid.expect("a tiled document");
        let (ox, oy) = g.slot_origin(slot, self.width);
        let (sx, sy) = link.orient.to_slot(tx, ty, g.tile_width, g.tile_height);
        ((oy + sy) * self.width + ox + sx) as usize
    }

    /// Whether a linked slot's pixels are its tile's, as linked.
    pub fn slot_matches(&self, layer: usize, slot: usize) -> bool {
        let (Some(g), Some(r)) = (self.grid, self.layers[layer].slot(slot)) else {
            return true;
        };
        let Some(tile) = self.tiles.get(r.tile as usize) else {
            return false;
        };
        oriented(tile, r.orient, &g) == self.slot_pixels(layer, slot)
    }

    pub(crate) fn set_slot(&mut self, layer: usize, slot: usize, link: Option<TileRef>) {
        let (cols, rows) = self.slot_counts();
        let slots = &mut self.layers[layer].slots;
        if slots.is_empty() {
            if link.is_none() {
                return;
            }
            *slots = vec![None; (cols * rows) as usize];
        }
        slots[slot] = link;
        if link.is_none() && slots.iter().all(Option::is_none) {
            slots.clear();
        }
    }

    pub(crate) fn set_tile_pixel(&mut self, tile: usize, index: usize, value: u8) {
        let mut pixels = self.tiles[tile].to_vec();
        pixels[index] = value;
        self.tiles[tile] = pixels.into();
    }

    pub(crate) fn set_tile(&mut self, tile: usize, pixels: Tile) {
        self.tiles[tile] = pixels;
    }

    pub(crate) fn push_tile(&mut self, pixels: Tile) {
        self.tiles.push(pixels);
    }

    pub(crate) fn pop_tile(&mut self) {
        self.tiles.pop();
    }

    pub(crate) fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    pub(crate) fn palette_mut(&mut self) -> &mut Palette {
        &mut self.palette
    }
}

fn check_side(name: &str, value: u32) -> Result<(), Error> {
    if (1..=MAX_SIDE).contains(&value) {
        Ok(())
    } else {
        Err(Error::invalid(format!(
            "{name} must be 1 to {MAX_SIDE} pixels, not {value}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_canvas_is_one_layer_of_colour_zero() {
        let d = Document::new(3, 2, Palette::starter()).unwrap();
        assert_eq!(d.layers().len(), 1);
        assert_eq!(d.layers()[0].props.name, "Layer 1");
        assert_eq!(d.pixels(), &[0; 6]);
        assert_eq!(d.get(2, 1), Some(0));
        assert_eq!(d.get(3, 0), None);
        assert_eq!(d.get(-1, 0), None);
    }

    #[test]
    fn size_is_limited() {
        assert!(Document::new(0, 1, Palette::starter()).is_err());
        assert!(Document::new(1, MAX_SIDE + 1, Palette::starter()).is_err());
    }

    #[test]
    fn stored_parts_are_checked() {
        let props = LayerProps::named("A");
        let ok = Layer::from_parts(props.clone(), vec![0, 1]);
        assert!(Document::from_parts(2, 1, Palette::starter(), vec![ok.clone()], 0).is_ok());
        assert!(Document::from_parts(2, 1, Palette::starter(), vec![], 0).is_err());
        assert!(Document::from_parts(2, 1, Palette::starter(), vec![ok.clone()], 1).is_err());
        let short = Layer::from_parts(props.clone(), vec![0]);
        assert!(Document::from_parts(2, 1, Palette::starter(), vec![short], 0).is_err());
        let off_palette = Layer::from_parts(props, vec![0, 16]);
        assert!(Document::from_parts(2, 1, Palette::starter(), vec![off_palette], 0).is_err());
    }
}
