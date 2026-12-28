//! Tiles: the grid a tiled document is cut into, the tileset, and the eight
//! orientations a tile can be placed in.
//!
//! A tiled document's canvas is a grid of slots, each one tile in size. A
//! slot on a layer either holds free pixels or is linked to a tileset tile
//! in one of eight orientations. Layers always keep their full pixels; a
//! linked slot's pixels are kept equal to its tile, so drawing, showing and
//! exporting work the same with tiles as without.

use std::collections::HashMap;
use std::sync::Arc;

use crate::Error;

/// The most tiles a tileset holds.
pub const MAX_TILES: usize = 4096;
/// The largest tile side, in pixels.
pub const MAX_TILE_SIDE: u32 = 512;

/// The size of the tiles a document is cut into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Grid {
    pub tile_width: u32,
    pub tile_height: u32,
}

impl Grid {
    /// A grid for a canvas of `width` by `height`, checked: the canvas must
    /// be a whole number of tiles.
    pub fn new(tile_width: u32, tile_height: u32, width: u32, height: u32) -> Result<Self, Error> {
        for (name, side) in [("tile_width", tile_width), ("tile_height", tile_height)] {
            if side == 0 || side > MAX_TILE_SIDE {
                return Err(Error::invalid(format!(
                    "{name} must be 1 to {MAX_TILE_SIDE} pixels, not {side}"
                )));
            }
        }
        if !width.is_multiple_of(tile_width) || !height.is_multiple_of(tile_height) {
            return Err(Error::invalid(format!(
                "a {width}x{height} canvas is not a whole number of {tile_width}x{tile_height} tiles"
            )));
        }
        Ok(Self {
            tile_width,
            tile_height,
        })
    }

    pub fn square(&self) -> bool {
        self.tile_width == self.tile_height
    }

    /// Pixels in one tile.
    pub fn area(&self) -> usize {
        self.tile_width as usize * self.tile_height as usize
    }

    /// Slots across a canvas `width` wide.
    pub fn columns(&self, width: u32) -> u32 {
        width / self.tile_width
    }

    pub fn rows(&self, height: u32) -> u32 {
        height / self.tile_height
    }

    /// The slot holding canvas pixel (x, y), counted along rows from the
    /// top-left; the caller checks the pixel is on the canvas.
    pub fn slot_at(&self, x: u32, y: u32, width: u32) -> usize {
        (y / self.tile_height * self.columns(width) + x / self.tile_width) as usize
    }

    /// The canvas pixel at the top-left of `slot`.
    pub fn slot_origin(&self, slot: usize, width: u32) -> (u32, u32) {
        let columns = self.columns(width) as usize;
        (
            (slot % columns) as u32 * self.tile_width,
            (slot / columns) as u32 * self.tile_height,
        )
    }

    /// Whether an orientation keeps a tile's shape: every orientation for
    /// square tiles, and only those without a quarter turn otherwise.
    pub fn allows(&self, orient: Orient) -> bool {
        self.square() || orient.turns().is_multiple_of(2)
    }

    /// The orientations allowed for this grid's tiles.
    pub fn orientations(&self) -> impl Iterator<Item = Orient> + '_ {
        Orient::ALL.into_iter().filter(|&o| self.allows(o))
    }
}

/// What drawing on a linked slot does to its tile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileMode {
    /// The tile changes, and every slot linked to it with it.
    #[default]
    All,
    /// As `All` for a tile used once; a tile used more than once is left
    /// alone and the slot drawn on gets a new tile of its own.
    Auto,
    /// Every slot drawn on gets a new tile of its own.
    New,
}

impl TileMode {
    pub const NAMES: &'static [&'static str] = &["all", "auto", "new"];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "all" => Some(Self::All),
            "auto" => Some(Self::Auto),
            "new" => Some(Self::New),
            _ => None,
        }
    }
}

/// How a tile is turned when placed: mirrored left to right or not, then
/// turned clockwise by quarter turns. Eight in all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Orient(u8);

impl Orient {
    pub const IDENTITY: Orient = Orient(0);
    pub const ALL: [Orient; 8] = [
        Orient(0),
        Orient(1),
        Orient(2),
        Orient(3),
        Orient(4),
        Orient(5),
        Orient(6),
        Orient(7),
    ];

    /// `turns` clockwise quarter turns (taken modulo 4), after mirroring
    /// left to right if `mirrored`.
    pub fn new(turns: u8, mirrored: bool) -> Self {
        Self((turns % 4) | if mirrored { 4 } else { 0 })
    }

    /// From its number, 0 to 7: the turns plus 4 when mirrored.
    pub fn from_index(index: u8) -> Option<Self> {
        (index < 8).then_some(Self(index))
    }

    pub fn index(self) -> u8 {
        self.0
    }

    pub fn turns(self) -> u8 {
        self.0 & 3
    }

    pub fn mirrored(self) -> bool {
        self.0 & 4 != 0
    }

    /// Where pixel (x, y) of a `w` by `h` tile lands in a slot.
    pub fn to_slot(self, x: u32, y: u32, w: u32, h: u32) -> (u32, u32) {
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        if self.mirrored() {
            x = w - 1 - x;
        }
        for _ in 0..self.turns() {
            (x, y) = (h - 1 - y, x);
            (w, h) = (h, w);
        }
        (x, y)
    }

    /// Which pixel of a `w` by `h` tile shows at (x, y) of a slot.
    pub fn to_tile(self, x: u32, y: u32, w: u32, h: u32) -> (u32, u32) {
        // The slot's own size: turned by an odd number of quarter turns,
        // the sides swap (only for square tiles, so they are equal).
        let (mut x, mut y) = (x, y);
        let (mut sw, mut sh) = if self.turns() % 2 == 1 {
            (h, w)
        } else {
            (w, h)
        };
        for _ in 0..self.turns() {
            // One quarter turn back, anticlockwise.
            (x, y) = (y, sw - 1 - x);
            (sw, sh) = (sh, sw);
        }
        if self.mirrored() {
            x = w - 1 - x;
        }
        (x, y)
    }

    /// This orientation followed by `then`: placing a tile with the result
    /// looks like placing it with `self` and then turning the slot by
    /// `then`.
    pub fn then(self, then: Orient) -> Orient {
        // Found by trying each, on a 3x3 square: corners and edges tell
        // all eight apart.
        let probe = [(0, 0), (1, 0), (0, 1)];
        *Orient::ALL
            .iter()
            .find(|c| {
                probe.iter().all(|&(x, y)| {
                    let (a, b) = self.to_slot(x, y, 3, 3);
                    then.to_slot(a, b, 3, 3) == c.to_slot(x, y, 3, 3)
                })
            })
            .expect("the eight orientations are closed under composition")
    }

    /// The orientation that undoes this one.
    pub fn inverse(self) -> Orient {
        *Orient::ALL
            .iter()
            .find(|&&c| self.then(c) == Orient::IDENTITY)
            .expect("every orientation has an inverse")
    }

    /// In words: "as drawn", "turned 90°", "mirrored, turned 180°".
    pub fn describe(self) -> String {
        let turn = match self.turns() {
            0 => None,
            t => Some(format!("turned {}°", t as u32 * 90)),
        };
        match (self.mirrored(), turn) {
            (false, None) => "as drawn".into(),
            (false, Some(t)) => t,
            (true, None) => "mirrored".into(),
            (true, Some(t)) => format!("mirrored, {t}"),
        }
    }
}

/// A small, repeatable random number source (SplitMix64, public domain:
/// Sebastiano Vigna's reference): the same seed always gives the same
/// numbers, on every machine.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 to `n - 1`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
}

/// Tiles to pick from at random, each with its weight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileMix(pub Vec<(usize, u32)>);

/// The largest weight in a mix.
pub const MAX_WEIGHT: u32 = 1000;

/// The random stamp's mix as the document keeps it: the tiles
/// and their weights, and whether each is also turned or mirrored at
/// random. `paint_tiles` uses it when given no tiles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RandomMix {
    pub tiles: TileMix,
    pub turn: bool,
    pub mirror: bool,
}

impl RandomMix {
    /// As the document's JSON and `info` show it.
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({ "tiles": self.tiles.text(), "turn": self.turn, "mirror": self.mirror })
    }

    /// The mix after the tileset is rebuilt, old tile `i` now `map[i]` (or
    /// gone): tiles that went are dropped, and two that became one add
    /// their weights. None when no tile is left.
    pub fn renumbered(&self, map: impl Fn(usize) -> Option<usize>) -> Option<Self> {
        let mut tiles: Vec<(usize, u32)> = Vec::new();
        for &(t, w) in &self.tiles.0 {
            let Some(n) = map(t) else { continue };
            match tiles.iter_mut().find(|(m, _)| *m == n) {
                Some((_, sum)) => *sum = (*sum + w).min(MAX_WEIGHT),
                None => tiles.push((n, w)),
            }
        }
        (!tiles.is_empty()).then_some(Self {
            tiles: TileMix(tiles),
            ..*self
        })
    }
}

impl TileMix {
    /// From text such as "0:3, 1, 5:2": tile 0 at weight 3, tile 1 at
    /// weight 1, tile 5 at weight 2.
    pub fn parse(text: &str, tiles: usize) -> Result<Self, String> {
        let mut mix: Vec<(usize, u32)> = Vec::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (tile, weight) = match part.split_once(':') {
                Some((t, w)) => (t.trim(), w.trim()),
                None => (part, "1"),
            };
            let tile: usize = tile.parse().map_err(|_| {
                format!(
                    "\"{part}\" is not a tile number, or a tile number and a weight such as 3:2"
                )
            })?;
            let weight: u32 = weight
                .parse()
                .ok()
                .filter(|w| (1..=MAX_WEIGHT).contains(w))
                .ok_or_else(|| {
                    format!("\"{part}\": weights are whole numbers from 1 to {MAX_WEIGHT}")
                })?;
            if tile >= tiles {
                return Err(match tiles {
                    0 => "the tileset is empty".to_owned(),
                    n => format!(
                        "there is no tile {tile}; the tileset has tiles 0 to {}",
                        n - 1
                    ),
                });
            }
            if mix.iter().any(|&(t, _)| t == tile) {
                return Err(format!("tile {tile} is named twice"));
            }
            mix.push((tile, weight));
        }
        if mix.is_empty() {
            return Err("give at least one tile, such as \"0:3, 1\"".into());
        }
        Ok(Self(mix))
    }

    /// As text that [`TileMix::parse`] reads back.
    pub fn text(&self) -> String {
        self.0
            .iter()
            .map(|&(t, w)| {
                if w == 1 {
                    t.to_string()
                } else {
                    format!("{t}:{w}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// One tile, each as likely as its weight.
    pub fn pick(&self, rng: &mut Rng) -> usize {
        let total: u64 = self.0.iter().map(|&(_, w)| w as u64).sum();
        let mut n = rng.below(total);
        for &(t, w) in &self.0 {
            if n < w as u64 {
                return t;
            }
            n -= w as u64;
        }
        self.0[self.0.len() - 1].0
    }
}

/// A slot's link to a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileRef {
    pub tile: u16,
    pub orient: Orient,
}

impl TileRef {
    pub fn new(tile: usize, orient: Orient) -> Self {
        Self {
            tile: tile as u16,
            orient,
        }
    }

    /// As one number for the file: the tile times 8, plus the orientation.
    pub fn code(self) -> i64 {
        self.tile as i64 * 8 + self.orient.index() as i64
    }

    pub fn from_code(code: i64) -> Option<Self> {
        if code < 0 || code >= (MAX_TILES * 8) as i64 {
            return None;
        }
        Some(Self {
            tile: (code / 8) as u16,
            orient: Orient((code % 8) as u8),
        })
    }
}

/// One tile's pixels, palette indices row by row. Shared, so copying a
/// tileset for undo is cheap.
pub type Tile = Arc<[u8]>;

/// A tile's pixels as they show in a slot with `orient`.
pub fn oriented(tile: &[u8], orient: Orient, grid: &Grid) -> Vec<u8> {
    let (w, h) = (grid.tile_width, grid.tile_height);
    let mut out = vec![0; tile.len()];
    for y in 0..h {
        for x in 0..w {
            let (sx, sy) = orient.to_slot(x, y, w, h);
            out[(sy * w + sx) as usize] = tile[(y * w + x) as usize];
        }
    }
    out
}

/// The tile a slot's pixels would make when linked with `orient`: the
/// pixels turned back, so the tile placed with `orient` shows them.
pub fn unoriented(slot: &[u8], orient: Orient, grid: &Grid) -> Vec<u8> {
    oriented(slot, orient.inverse(), grid)
}

/// Finds tiles by their pixels, in any allowed orientation: a rotated or
/// mirrored copy matches the tile it copies.
#[derive(Default)]
pub struct TileIndex {
    /// Each tile's smallest orientation, and how to get there from it.
    by_form: HashMap<Vec<u8>, (usize, Orient)>,
}

impl TileIndex {
    /// An index of `tiles`; of duplicates, the first is kept.
    pub fn new<'a>(grid: &Grid, tiles: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut index = Self::default();
        for (i, tile) in tiles.into_iter().enumerate() {
            index.add(grid, i, tile);
        }
        index
    }

    /// Adds tile `i`, unless the same picture is there already.
    pub fn add(&mut self, grid: &Grid, i: usize, pixels: &[u8]) {
        let (form, to_form) = canonical(pixels, grid);
        self.by_form.entry(form).or_insert((i, to_form));
    }

    /// The tile showing `pixels` in some orientation, and that orientation.
    pub fn find(&self, grid: &Grid, pixels: &[u8]) -> Option<TileRef> {
        let (form, to_form) = canonical(pixels, grid);
        let &(tile, tile_to_form) = self.by_form.get(&form)?;
        // tile --tile_to_form--> form <--to_form-- pixels
        Some(TileRef::new(tile, tile_to_form.then(to_form.inverse())))
    }
}

/// The smallest of a picture's allowed orientations, and the orientation
/// that gives it.
fn canonical(pixels: &[u8], grid: &Grid) -> (Vec<u8>, Orient) {
    let mut best: Option<(Vec<u8>, Orient)> = None;
    for o in grid.orientations() {
        let form = if o == Orient::IDENTITY {
            pixels.to_vec()
        } else {
            oriented(pixels, o, grid)
        };
        if best.as_ref().is_none_or(|(b, _)| form < *b) {
            best = Some((form, o));
        }
    }
    best.expect("the identity is always allowed")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(w: u32, h: u32) -> Grid {
        Grid {
            tile_width: w,
            tile_height: h,
        }
    }

    #[test]
    fn orientations_map_there_and_back() {
        for o in Orient::ALL {
            for y in 0..4 {
                for x in 0..4 {
                    let (sx, sy) = o.to_slot(x, y, 4, 4);
                    assert_eq!(o.to_tile(sx, sy, 4, 4), (x, y), "{o:?}");
                }
            }
        }
        for o in [Orient::new(0, false), Orient::new(2, true)] {
            let (sx, sy) = o.to_slot(1, 0, 3, 2);
            assert_eq!(o.to_tile(sx, sy, 3, 2), (1, 0));
        }
    }

    #[test]
    fn one_quarter_turn_is_clockwise() {
        // The top-left pixel of a tile goes to the top-right.
        assert_eq!(Orient::new(1, false).to_slot(0, 0, 4, 4), (3, 0));
        assert_eq!(Orient::new(0, true).to_slot(0, 0, 4, 4), (3, 0));
        assert_eq!(Orient::new(0, true).to_slot(0, 1, 4, 4), (3, 1));
    }

    #[test]
    fn composition_and_inverse() {
        for a in Orient::ALL {
            assert_eq!(a.then(a.inverse()), Orient::IDENTITY);
            for b in Orient::ALL {
                for (x, y) in [(0, 0), (2, 1), (3, 3)] {
                    let (p, q) = a.to_slot(x, y, 4, 4);
                    assert_eq!(b.to_slot(p, q, 4, 4), a.then(b).to_slot(x, y, 4, 4));
                }
            }
        }
        let quarter = Orient::new(1, false);
        assert_eq!(quarter.then(quarter), Orient::new(2, false));
        let mirror = Orient::new(0, true);
        assert_eq!(mirror.then(mirror), Orient::IDENTITY);
    }

    #[test]
    fn a_turned_or_mirrored_copy_is_found() {
        let g = grid(3, 3);
        let tile: Vec<u8> = (1..=9).collect();
        let index = TileIndex::new(&g, [tile.as_slice()]);
        for o in Orient::ALL {
            let shown = oriented(&tile, o, &g);
            let found = index.find(&g, &shown).expect("found");
            assert_eq!(found.tile, 0);
            assert_eq!(oriented(&tile, found.orient, &g), shown, "{o:?}");
            assert_eq!(unoriented(&shown, found.orient, &g), tile);
        }
        assert!(index.find(&g, &[0; 9]).is_none());
    }

    #[test]
    fn tall_tiles_only_turn_halfway() {
        let g = grid(2, 3);
        assert_eq!(g.orientations().count(), 4);
        let tile: Vec<u8> = (1..=6).collect();
        let index = TileIndex::new(&g, [tile.as_slice()]);
        let flipped = oriented(&tile, Orient::new(2, true), &g);
        let found = index.find(&g, &flipped).unwrap();
        assert_eq!(oriented(&tile, found.orient, &g), flipped);
    }

    #[test]
    fn the_grid_checks_the_canvas() {
        assert!(Grid::new(16, 16, 64, 48).is_ok());
        assert!(Grid::new(16, 16, 60, 48).is_err());
        assert!(Grid::new(0, 16, 64, 48).is_err());
        let g = Grid::new(16, 8, 64, 32).unwrap();
        assert_eq!(g.slot_at(17, 9, 64), 5);
        assert_eq!(g.slot_origin(5, 64), (16, 8));
    }

    #[test]
    fn codes_round_trip() {
        let r = TileRef::new(37, Orient::new(3, true));
        assert_eq!(TileRef::from_code(r.code()), Some(r));
        assert_eq!(TileRef::from_code(-1), None);
    }
}

#[cfg(test)]
mod random_tests {
    use super::*;

    #[test]
    fn mixes_read_and_write_text() {
        let mix = TileMix::parse("0:3, 1, 5:2", 6).unwrap();
        assert_eq!(mix.0, [(0, 3), (1, 1), (5, 2)]);
        assert_eq!(mix.text(), "0:3, 1, 5:2");
        assert!(TileMix::parse("7", 6).unwrap_err().contains("tiles 0 to 5"));
        assert!(
            TileMix::parse("1, 1:2", 6)
                .unwrap_err()
                .contains("named twice")
        );
        assert!(TileMix::parse("1:0", 6).unwrap_err().contains("1 to 1000"));
        assert!(
            TileMix::parse("grass", 6)
                .unwrap_err()
                .contains("not a tile number")
        );
        assert!(
            TileMix::parse(" , ", 6)
                .unwrap_err()
                .contains("at least one")
        );
    }

    #[test]
    fn picks_follow_the_weights_and_the_seed() {
        let mix = TileMix(vec![(0, 3), (1, 1)]);
        let mut rng = Rng::new(42);
        let picks: Vec<usize> = (0..4000).map(|_| mix.pick(&mut rng)).collect();
        let zeros = picks.iter().filter(|&&t| t == 0).count();
        assert!((2850..3150).contains(&zeros), "{zeros} of 4000, about 3000");
        let mut again = Rng::new(42);
        let repeat: Vec<usize> = (0..4000).map(|_| mix.pick(&mut again)).collect();
        assert_eq!(picks, repeat, "the same seed, the same picks");
    }
}
