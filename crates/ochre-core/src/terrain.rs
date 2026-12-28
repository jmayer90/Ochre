//! Terrain sets, as Tiled has them ("Wang sets"): a set names
//! its terrains, and gives some tiles a terrain at each corner, each edge,
//! or both. Painting a terrain then picks, for each slot, the tile whose
//! corners and edges fit its neighbours. Also the two generators that make
//! a whole set from six hand-drawn pieces: the dual grid (corner tiles,
//! pieces turned) and the 47-tile blob (put together from quarters).
//!
//! The reference is Tiled's own documentation of Wang sets: eight values
//! per tile, clockwise from the top edge (top, top right, right, bottom
//! right, bottom, bottom left, left, top left), 0 for none. Ochre keeps a
//! ninth, the centre: the slot's own terrain, which Tiled has no place
//! for. Without it a blob's lone island (background all round) could not
//! be told from the background.

use std::collections::BTreeMap;

use crate::Error;
use crate::tiles::{Grid, Orient, TileRef, oriented};

/// At most this many terrain sets in a document.
pub const MAX_TERRAIN_SETS: usize = 64;
/// At most this many terrains in a set (numbered from 1; 0 is none).
pub const MAX_TERRAINS: usize = 16;

/// A tile's terrain at its nine places: Tiled's eight (top, top right,
/// right, bottom right, bottom, bottom left, left, top left; edges even,
/// corners odd), then the centre.
pub type Wang = [u8; 9];

/// The names of the nine places, in [`Wang`] order.
pub const PLACES: [&str; 9] = [
    "top",
    "top_right",
    "right",
    "bottom_right",
    "bottom",
    "bottom_left",
    "left",
    "top_left",
    "centre",
];

const TOP: usize = 0;
const TOP_RIGHT: usize = 1;
const RIGHT: usize = 2;
const BOTTOM_RIGHT: usize = 3;
const BOTTOM: usize = 4;
const BOTTOM_LEFT: usize = 5;
const LEFT: usize = 6;
const TOP_LEFT: usize = 7;
const CENTRE: usize = 8;

/// Where each place sits on a 3x3 square, for turning.
const SPOTS: [(u32, u32); 8] = [
    (1, 0),
    (2, 0),
    (2, 1),
    (2, 2),
    (1, 2),
    (0, 2),
    (0, 1),
    (0, 0),
];

/// Which places a set uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerrainKind {
    /// Corners only: painted where four slots meet (the dual grid).
    Corner,
    /// Edges only: painted a slot at a time.
    Edge,
    /// Corners and edges: painted a slot at a time (the 47-tile blob).
    Mixed,
}

impl TerrainKind {
    pub const NAMES: [&'static str; 3] = ["corner", "edge", "mixed"];

    pub fn name(self) -> &'static str {
        match self {
            TerrainKind::Corner => "corner",
            TerrainKind::Edge => "edge",
            TerrainKind::Mixed => "mixed",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "corner" => Some(TerrainKind::Corner),
            "edge" => Some(TerrainKind::Edge),
            "mixed" => Some(TerrainKind::Mixed),
            _ => None,
        }
    }

    /// Whether this kind uses place `i` of a [`Wang`]. Corner sets are
    /// painted where slots meet, so they have no centre.
    pub fn uses(self, i: usize) -> bool {
        match self {
            TerrainKind::Corner => i % 2 == 1 && i < CENTRE,
            TerrainKind::Edge => i.is_multiple_of(2),
            TerrainKind::Mixed => true,
        }
    }
}

/// A named terrain set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainSet {
    pub name: String,
    pub kind: TerrainKind,
    /// The terrains' names; terrain `n` is `terrains[n - 1]`.
    pub terrains: Vec<String>,
    /// The tiles in the set and their terrain at each place.
    pub tiles: BTreeMap<u16, Wang>,
}

impl TerrainSet {
    /// The terrains' numbers and names, for messages.
    pub fn describe_terrains(&self) -> String {
        self.terrains
            .iter()
            .enumerate()
            .map(|(i, t)| format!("{} {t}", i + 1))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The terrain numbered `n`, checked.
    pub fn check_terrain(&self, what: &str, n: u8) -> Result<(), Error> {
        if n == 0 || n as usize > self.terrains.len() {
            return Err(Error::invalid(format!(
                "{what}: terrain set \"{}\" has terrains {}; there is no terrain {n}",
                self.name,
                self.describe_terrains()
            )));
        }
        Ok(())
    }
}

/// A name for a set or a terrain: 1 to 64 characters, no commas.
pub fn check_name(what: &str, name: &str) -> Result<(), Error> {
    if name.trim().is_empty() || name.chars().count() > 64 || name.contains(',') {
        return Err(Error::invalid(format!(
            "{what}: names are 1 to 64 characters without commas, not \"{name}\""
        )));
    }
    Ok(())
}

/// A tile's terrain as a slot shows it, placed with `orient`.
pub fn turned(wang: &Wang, orient: Orient) -> Wang {
    let mut out = [0; 9];
    out[CENTRE] = wang[CENTRE];
    for (i, &(x, y)) in SPOTS.iter().enumerate() {
        let to = orient.to_slot(x, y, 3, 3);
        let j = SPOTS.iter().position(|&s| s == to).expect("a place");
        out[j] = wang[i];
    }
    out
}

/// What a slot's link says about its terrain, as the slot shows it.
pub fn slot_wang(set: &TerrainSet, link: Option<TileRef>) -> Option<Wang> {
    let r = link?;
    set.tiles.get(&r.tile).map(|w| turned(w, r.orient))
}

/// How well a candidate fits what is wanted: lower is better.
/// `want` 0 is no wish; `firm` places must match above all.
fn cost(have: &Wang, want: &Wang, firm: &[bool; 9], paint: u8) -> (u32, u32, u32) {
    let (mut firm_miss, mut miss, mut spread) = (0, 0, 0);
    for i in 0..9 {
        if want[i] == 0 {
            // Unknown: better not to spread the painted terrain into it.
            if have[i] == paint && paint != 0 {
                spread += 1;
            }
        } else if have[i] != want[i] {
            if firm[i] {
                firm_miss += 1;
            } else {
                miss += 1;
            }
        }
    }
    (firm_miss, miss, spread)
}

/// The best tile for a slot: fewest misses on `firm` places, then on the
/// others, then the least spread of `paint` into unknown places, then
/// unturned, then the lowest tile number. Also whether it fits exactly.
pub fn best_tile(
    set: &TerrainSet,
    grid: &Grid,
    want: &Wang,
    firm: &[bool; 9],
    paint: u8,
) -> Option<(TileRef, bool)> {
    /// Misses on firm places, other misses, spread, turned, tile.
    type Rank = (u32, u32, u32, bool, u16);
    let mut best: Option<(Rank, TileRef)> = None;
    for (&tile, wang) in &set.tiles {
        for orient in grid.orientations() {
            let have = turned(wang, orient);
            let (f, m, s) = cost(&have, want, firm, paint);
            let key = (f, m, s, orient != Orient::IDENTITY, tile);
            if best.as_ref().is_none_or(|(k, _)| key < *k) {
                best = Some((key, TileRef::new(tile as usize, orient)));
            }
        }
    }
    best.map(|((f, m, ..), r)| (r, f == 0 && m == 0))
}

/// The layouts `generate_terrain` makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Six pieces turned into the 16 corner tiles of two terrains.
    DualGrid,
    /// Six pieces cut into quarters for the 47 blob tiles and a background.
    Blob,
}

impl Layout {
    pub const NAMES: [&'static str; 2] = ["dual_grid", "blob"];

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "dual_grid" => Some(Layout::DualGrid),
            "blob" => Some(Layout::Blob),
            _ => None,
        }
    }

    pub fn kind(self) -> TerrainKind {
        match self {
            Layout::DualGrid => TerrainKind::Corner,
            Layout::Blob => TerrainKind::Mixed,
        }
    }

    /// How many tiles it makes, and the block of slots they are laid out
    /// in (columns, rows).
    pub fn block(self) -> (u32, u32) {
        match self {
            Layout::DualGrid => (4, 4),
            Layout::Blob => (8, 6),
        }
    }
}

/// The background is terrain 1 and the painted terrain 2.
const OUT: u8 = 1;
const IN: u8 = 2;

/// The 16 dual-grid tiles from six square pieces: no corner, the bottom
/// right corner, the bottom half, the top left and bottom right corners,
/// every corner but the top left, and all four. The others are those
/// turned. In order of their corners as a number (top left 1, top right
/// 2, bottom right 4, bottom left 8).
pub fn dual_grid(pieces: &[Vec<u8>], grid: &Grid) -> Vec<(Vec<u8>, Wang)> {
    // The corners each piece has, as bits: top left 1, top right 2,
    // bottom right 4, bottom left 8; turning clockwise moves each bit up
    // one, round.
    const BASE: [u8; 6] = [0, 4, 12, 5, 14, 15];
    let turn = |m: u8| ((m << 1) | (m >> 3)) & 15;
    (0..16u8)
        .map(|mask| {
            let (piece, turns) = (0..6)
                .flat_map(|p| (0..4u8).map(move |t| (p, t)))
                .find(|&(p, t)| (0..t).fold(BASE[p], |m, _| turn(m)) == mask)
                .expect("six pieces turned make every corner set");
            let pixels = oriented(&pieces[piece], Orient::new(turns, false), grid);
            let corner = |bit: u8| if mask & bit != 0 { IN } else { OUT };
            let mut wang = [0; 9];
            wang[TOP_LEFT] = corner(1);
            wang[TOP_RIGHT] = corner(2);
            wang[BOTTOM_RIGHT] = corner(4);
            wang[BOTTOM_LEFT] = corner(8);
            (pixels, wang)
        })
        .collect()
}

/// The background tile and the 47 blob tiles from six pieces: the
/// background, an island (terrain alone), a strip running left to right,
/// a strip running up and down, a cross of four joined sides with open
/// corners, and the inside (terrain all round). Each tile's quarters come
/// from the piece that shows that quarter's case.
pub fn blob(pieces: &[Vec<u8>], grid: &Grid) -> Vec<(Vec<u8>, Wang)> {
    const ISLAND: usize = 1;
    const ACROSS: usize = 2;
    const DOWN: usize = 3;
    const CROSS: usize = 4;
    const INSIDE: usize = 5;
    let (w, h) = (grid.tile_width as usize, grid.tile_height as usize);
    let (hw, hh) = (w / 2, h / 2);
    let mut out = vec![(pieces[0].clone(), [OUT; 9])];
    let mut seen = std::collections::HashSet::new();
    for n in 0..=255u16 {
        // Neighbours in the same places as a Wang: edges even, corners odd.
        let mut joined = [false; 8];
        for (i, j) in joined.iter_mut().enumerate() {
            *j = n & (1 << i) != 0;
        }
        // A corner counts only with both its sides.
        for c in [TOP_RIGHT, BOTTOM_RIGHT, BOTTOM_LEFT, TOP_LEFT] {
            joined[c] &= joined[c - 1] && joined[(c + 1) % 8];
        }
        if !seen.insert(joined) {
            continue;
        }
        let mut pixels = vec![0; w * h];
        // Each quarter: its vertical side (top or bottom), its horizontal
        // side (left or right), and its corner.
        for (x0, y0, up_down, side, corner) in [
            (0, 0, TOP, LEFT, TOP_LEFT),
            (hw, 0, TOP, RIGHT, TOP_RIGHT),
            (hw, hh, BOTTOM, RIGHT, BOTTOM_RIGHT),
            (0, hh, BOTTOM, LEFT, BOTTOM_LEFT),
        ] {
            let piece = match (joined[up_down], joined[side], joined[corner]) {
                (false, false, _) => ISLAND,
                (false, true, _) => ACROSS,
                (true, false, _) => DOWN,
                (true, true, false) => CROSS,
                (true, true, true) => INSIDE,
            };
            let (x1, y1) = (if x0 == 0 { hw } else { w }, if y0 == 0 { hh } else { h });
            for y in y0..y1 {
                for x in x0..x1 {
                    pixels[y * w + x] = pieces[piece][y * w + x];
                }
            }
        }
        let mut wang = [OUT; 9];
        wang[CENTRE] = IN;
        for (i, &j) in joined.iter().enumerate() {
            if j {
                wang[i] = IN;
            }
        }
        out.push((pixels, wang));
    }
    out
}

/// Paints on a corner set: the corners where four slots meet, `cols + 1`
/// by `rows + 1`. Returns each slot to change and its new link, and how
/// many fit only roughly.
pub fn paint_corners(
    set: &TerrainSet,
    grid: &Grid,
    (cols, rows): (usize, usize),
    links: &[Option<TileRef>],
    painted: &[(usize, usize)],
    terrain: u8,
) -> (Vec<(usize, TileRef)>, usize) {
    let vw = cols + 1;
    let mut corners = vec![0u8; vw * (rows + 1)];
    let mut firm = vec![false; corners.len()];
    // What the slots say now; the first to speak for a corner wins.
    for s in 0..cols * rows {
        let Some(w) = slot_wang(set, links.get(s).copied().flatten()) else {
            continue;
        };
        let (c, r) = (s % cols, s / cols);
        for (place, (dc, dr)) in [
            (TOP_LEFT, (0, 0)),
            (TOP_RIGHT, (1, 0)),
            (BOTTOM_RIGHT, (1, 1)),
            (BOTTOM_LEFT, (0, 1)),
        ] {
            let v = &mut corners[(r + dr) * vw + c + dc];
            if *v == 0 {
                *v = w[place];
            }
        }
    }
    let mut slots = std::collections::BTreeSet::new();
    for &(c, r) in painted {
        if c > cols || r > rows {
            continue;
        }
        corners[r * vw + c] = terrain;
        firm[r * vw + c] = true;
        for (dc, dr) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            if c >= dc && r >= dr && c - dc < cols && r - dr < rows {
                slots.insert((r - dr) * cols + c - dc);
            }
        }
    }
    let mut changes = Vec::new();
    let mut rough = 0;
    for s in slots {
        let (c, r) = (s % cols, s / cols);
        let at = [
            (TOP_LEFT, r * vw + c),
            (TOP_RIGHT, r * vw + c + 1),
            (BOTTOM_RIGHT, (r + 1) * vw + c + 1),
            (BOTTOM_LEFT, (r + 1) * vw + c),
        ];
        let mut want = [0; 9];
        let mut hard = [false; 9];
        for &(place, v) in &at {
            want[place] = corners[v];
            hard[place] = firm[v];
        }
        let Some((link, exact)) = best_tile(set, grid, &want, &hard, terrain) else {
            continue;
        };
        if !exact {
            rough += 1;
        }
        // The chosen tile settles the corners nobody had a say in.
        let shown = slot_wang(set, Some(link)).expect("a set tile");
        for &(place, v) in &at {
            if corners[v] == 0 {
                corners[v] = shown[place];
            }
        }
        if links.get(s).copied().flatten() != Some(link) {
            changes.push((s, link));
        }
    }
    (changes, rough)
}

/// A slot's own terrain: its tile's centre, or else the highest terrain
/// it shows.
fn cell_terrain(w: &Wang) -> u8 {
    match w[CENTRE] {
        0 => w.iter().copied().max().unwrap_or(0),
        c => c,
    }
}

/// Paints on an edge or mixed set, a slot at a time. Each slot's terrain
/// is its tile's centre (or the highest it shows); where two terrains meet the lower one
/// wins the edge or corner between them, so higher terrains draw their
/// borders inside themselves. Slots off the canvas or without a terrain
/// tile count as the same terrain as their neighbour.
pub fn paint_cells(
    set: &TerrainSet,
    grid: &Grid,
    (cols, rows): (usize, usize),
    links: &[Option<TileRef>],
    painted: &[usize],
    terrain: u8,
) -> (Vec<(usize, TileRef)>, usize) {
    let mut cells: Vec<u8> = (0..cols * rows)
        .map(|s| slot_wang(set, links.get(s).copied().flatten()).map_or(0, |w| cell_terrain(&w)))
        .collect();
    let mut slots = std::collections::BTreeSet::new();
    for &s in painted {
        if s >= cells.len() {
            continue;
        }
        cells[s] = terrain;
        let (c, r) = ((s % cols) as i64, (s / cols) as i64);
        for dr in -1..=1 {
            for dc in -1..=1 {
                let (nc, nr) = (c + dc, r + dr);
                if nc >= 0 && nr >= 0 && (nc as usize) < cols && (nr as usize) < rows {
                    slots.insert(nr as usize * cols + nc as usize);
                }
            }
        }
    }
    let painted: std::collections::HashSet<usize> = painted.iter().copied().collect();
    let mut changes = Vec::new();
    let mut rough = 0;
    for s in slots {
        let v = cells[s];
        if v == 0 {
            continue;
        }
        let (c, r) = ((s % cols) as i64, (s / cols) as i64);
        let at = |dc: i64, dr: i64| -> u8 {
            let (nc, nr) = (c + dc, r + dr);
            if nc < 0 || nr < 0 || nc as usize >= cols || nr as usize >= rows {
                return v;
            }
            match cells[nr as usize * cols + nc as usize] {
                0 => v,
                n => n,
            }
        };
        let mut want = [0u8; 9];
        want[CENTRE] = v;
        let (top, right, bottom, left) = (at(0, -1), at(1, 0), at(0, 1), at(-1, 0));
        want[TOP] = v.min(top);
        want[RIGHT] = v.min(right);
        want[BOTTOM] = v.min(bottom);
        want[LEFT] = v.min(left);
        want[TOP_RIGHT] = v.min(top).min(right).min(at(1, -1));
        want[BOTTOM_RIGHT] = v.min(bottom).min(right).min(at(1, 1));
        want[BOTTOM_LEFT] = v.min(bottom).min(left).min(at(-1, 1));
        want[TOP_LEFT] = v.min(top).min(left).min(at(-1, -1));
        for (i, w) in want.iter_mut().enumerate() {
            if !set.kind.uses(i) {
                *w = 0;
            }
        }
        let firm = [painted.contains(&s); 9];
        let Some((link, exact)) = best_tile(set, grid, &want, &firm, 0) else {
            continue;
        };
        if !exact {
            rough += 1;
        }
        if links.get(s).copied().flatten() != Some(link) {
            changes.push((s, link));
        }
    }
    (changes, rough)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(side: u32) -> Grid {
        Grid::new(side, side, side * 8, side * 8).unwrap()
    }

    #[test]
    fn turning_moves_places_clockwise() {
        let mut w = [0; 9];
        w[TOP] = 1;
        w[TOP_RIGHT] = 2;
        let t = turned(&w, Orient::new(1, false));
        assert_eq!((t[RIGHT], t[BOTTOM_RIGHT]), (1, 2));
        let m = turned(&w, Orient::new(0, true));
        assert_eq!((m[TOP], m[TOP_LEFT]), (1, 2));
    }

    /// A piece whose pixels say which corners it has: 1 in a quarter that
    /// is terrain, 0 elsewhere.
    fn corner_piece(mask: u8) -> Vec<u8> {
        let mut p = vec![0; 16];
        for (bit, (x0, y0)) in [(1, (0, 0)), (2, (2, 0)), (4, (2, 2)), (8, (0, 2))] {
            if mask & bit != 0 {
                for y in y0..y0 + 2 {
                    for x in x0..x0 + 2 {
                        p[y * 4 + x] = 1;
                    }
                }
            }
        }
        p
    }

    #[test]
    fn the_dual_grid_makes_sixteen_tiles_whose_pixels_match_their_corners() {
        let g = grid(4);
        let pieces: Vec<Vec<u8>> = [0, 4, 12, 5, 14, 15].map(corner_piece).to_vec();
        let tiles = dual_grid(&pieces, &g);
        assert_eq!(tiles.len(), 16);
        for (mask, (pixels, wang)) in tiles.iter().enumerate() {
            assert_eq!(*pixels, corner_piece(mask as u8), "mask {mask}");
            assert_eq!(wang[TOP_LEFT], if mask & 1 != 0 { IN } else { OUT });
            assert_eq!(wang[BOTTOM_LEFT], if mask & 8 != 0 { IN } else { OUT });
            assert_eq!(wang[TOP], 0, "corners only");
        }
    }

    #[test]
    fn the_blob_makes_forty_seven_tiles_and_a_background() {
        let g = grid(4);
        // Each piece filled with its own number, so every quarter says
        // where it came from.
        let pieces: Vec<Vec<u8>> = (0..6).map(|p| vec![p as u8 + 10; 16]).collect();
        let tiles = blob(&pieces, &g);
        assert_eq!(tiles.len(), 48);
        let wangs: std::collections::HashSet<Wang> = tiles.iter().map(|t| t.1).collect();
        assert_eq!(wangs.len(), 48, "all different");
        assert_eq!(tiles[0], (pieces[0].clone(), [OUT; 9]), "the background");
        // Alone: background all round, its own centre; four island
        // quarters. Inside: terrain everywhere, four inside quarters.
        let mut alone = [OUT; 9];
        alone[CENTRE] = IN;
        let island = tiles.iter().find(|t| t.1 == alone).unwrap();
        assert_eq!(island.0, pieces[1]);
        let inside = tiles.iter().find(|t| t.1 == [IN; 9]).unwrap();
        assert_eq!(inside.0, pieces[5]);
        // Joined above only: the top quarters are the down strip's, the
        // bottom ones the island's.
        let mut w = alone;
        w[TOP] = IN;
        let up = tiles.iter().find(|t| t.1 == w).unwrap();
        assert_eq!((up.0[0], up.0[15]), (13, 11));
    }

    fn corner_set(g: &Grid) -> TerrainSet {
        let pieces: Vec<Vec<u8>> = [0, 4, 12, 5, 14, 15].map(corner_piece).to_vec();
        TerrainSet {
            name: "grass".into(),
            kind: TerrainKind::Corner,
            terrains: vec!["dirt".into(), "grass".into()],
            tiles: dual_grid(&pieces, g)
                .into_iter()
                .enumerate()
                .map(|(i, (_, w))| (i as u16, w))
                .collect(),
        }
    }

    #[test]
    fn painting_a_corner_turns_the_four_slots_round_it() {
        let g = grid(4);
        let set = corner_set(&g);
        // 3x3 slots, all dirt (tile 0).
        let links = vec![Some(TileRef::new(0, Orient::IDENTITY)); 9];
        let (changes, rough) = paint_corners(&set, &g, (3, 3), &links, &[(1, 1)], IN);
        assert_eq!(rough, 0);
        // Slot 0 gets grass at its bottom right corner (tile 4), slot 1 at
        // its bottom left (8), slot 3 top right (2), slot 4 top left (1).
        let tiles: Vec<(usize, u16)> = changes.iter().map(|(s, r)| (*s, r.tile)).collect();
        assert_eq!(tiles, [(0, 4), (1, 8), (3, 2), (4, 1)]);
        assert!(changes.iter().all(|(_, r)| r.orient == Orient::IDENTITY));
    }

    #[test]
    fn with_only_six_tiles_turned_ones_fill_in() {
        let g = grid(4);
        let mut set = corner_set(&g);
        set.tiles.retain(|t, _| [0, 4, 12, 5, 14, 15].contains(t));
        let links = vec![Some(TileRef::new(0, Orient::IDENTITY)); 9];
        let (changes, rough) = paint_corners(&set, &g, (3, 3), &links, &[(1, 1)], IN);
        assert_eq!(rough, 0);
        for (s, r) in changes {
            let shown = slot_wang(&set, Some(r)).unwrap();
            let corner = [BOTTOM_RIGHT, BOTTOM_LEFT, 0, TOP_RIGHT, TOP_LEFT][s];
            assert_eq!(shown[corner], IN, "slot {s}");
            assert_eq!(shown.iter().filter(|&&v| v == IN).count(), 1);
        }
    }

    #[test]
    fn painting_cells_on_a_blob_set_draws_borders_inside() {
        let g = grid(4);
        let pieces: Vec<Vec<u8>> = (0..6).map(|p| vec![p as u8; 16]).collect();
        let set = TerrainSet {
            name: "water".into(),
            kind: TerrainKind::Mixed,
            terrains: vec!["land".into(), "water".into()],
            tiles: blob(&pieces, &g)
                .into_iter()
                .enumerate()
                .map(|(i, (_, w))| (i as u16, w))
                .collect(),
        };
        let background = Some(TileRef::new(0, Orient::IDENTITY));
        let mut links = vec![background; 9];
        // Water in the middle slot: an island, neighbours stay land.
        let (changes, rough) = paint_cells(&set, &g, (3, 3), &links, &[4], IN);
        assert_eq!(rough, 0);
        assert_eq!(changes.len(), 1);
        let (s, r) = changes[0];
        assert_eq!(s, 4);
        let island = slot_wang(&set, Some(r)).unwrap();
        assert!(island[..8].iter().all(|&v| v == OUT), "{island:?}");
        assert_eq!(island[CENTRE], IN, "the island tile, not the background");
        links[4] = Some(r);
        // Water to its right too: the middle joins on its right edge.
        let (changes, _) = paint_cells(&set, &g, (3, 3), &links, &[5], IN);
        let middle = changes.iter().find(|(s, _)| *s == 4).unwrap().1;
        let w = slot_wang(&set, Some(middle)).unwrap();
        assert_eq!((w[RIGHT], w[LEFT], w[TOP_RIGHT]), (IN, OUT, OUT));
    }
}
