//! The session's terrain commands: making terrain sets, giving
//! tiles their terrain, generating a whole set from six pieces, and
//! painting with a terrain. The pure work is in [`crate::terrain`].

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{Outcome, Session};
use crate::history::{Op, SlotChange};
use crate::terrain::{
    self, Layout, MAX_TERRAIN_SETS, MAX_TERRAINS, PLACES, TerrainKind, TerrainSet, Wang,
};
use crate::tiles::{Grid, MAX_TILES, Tile, TileRef};
use crate::{Error, Orient};

impl Session {
    fn terrain_grid(&self, what: &str) -> Result<Grid, Error> {
        self.doc.grid().ok_or_else(|| {
            Error::state(format!(
                "{what}: terrain needs a tiled document; give a grid with set_tile_grid"
            ))
        })
    }

    fn find_terrain_set(&self, what: &str, name: &str) -> Result<(usize, TerrainSet), Error> {
        self.doc
            .terrain_set(name)
            .map(|(i, t)| (i, t.clone()))
            .ok_or_else(|| {
                let names: Vec<&str> = self
                    .doc
                    .terrain_sets()
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect();
                Error::invalid(if names.is_empty() {
                    format!("{what}: there is no terrain set \"{name}\"; the document has none")
                } else {
                    format!(
                        "{what}: there is no terrain set \"{name}\"; there are: {}",
                        names.join(", ")
                    )
                })
            })
    }

    fn check_new_set(&self, what: &str, name: &str) -> Result<(), Error> {
        terrain::check_name(what, name)?;
        if self.doc.terrain_set(name).is_some() {
            return Err(Error::invalid(format!(
                "{what}: there is already a terrain set \"{name}\"; delete it with delete_terrain_set or choose another name"
            )));
        }
        if self.doc.terrain_sets().len() >= MAX_TERRAIN_SETS {
            return Err(Error::invalid(format!(
                "{what}: a document has at most {MAX_TERRAIN_SETS} terrain sets"
            )));
        }
        Ok(())
    }

    fn set_terrains_step(&mut self, label: &str, mut ops: Vec<Op>, after: Vec<TerrainSet>) {
        let before = self.doc.terrain_sets().to_vec();
        ops.insert(0, Op::Terrains(Box::new([before, after])));
        self.apply(label, ops);
    }

    pub(super) fn add_terrain_set(
        &mut self,
        name: &str,
        kind: TerrainKind,
        terrains: &str,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "add_terrain_set";
        self.terrain_grid(WHAT)?;
        self.check_new_set(WHAT, name)?;
        let names: Vec<String> = terrains.split(',').map(|t| t.trim().to_owned()).collect();
        if names.len() > MAX_TERRAINS {
            return Err(Error::invalid(format!(
                "{WHAT}: a set has at most {MAX_TERRAINS} terrains"
            )));
        }
        for (i, n) in names.iter().enumerate() {
            terrain::check_name(WHAT, n)?;
            if names[..i].contains(n) {
                return Err(Error::invalid(format!("{WHAT}: \"{n}\" is named twice")));
            }
        }
        let set = TerrainSet {
            name: name.to_owned(),
            kind,
            terrains: names,
            tiles: BTreeMap::new(),
        };
        let summary = format!(
            "Added terrain set \"{name}\" ({} terrain): {}. Give tiles their terrain with set_terrain_tile",
            kind.name(),
            set.describe_terrains()
        );
        let mut after = self.doc.terrain_sets().to_vec();
        after.push(set);
        self.set_terrains_step("Add terrain set", Vec::new(), after);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    pub(super) fn delete_terrain_set(&mut self, name: &str) -> Result<Outcome, Error> {
        let (i, _) = self.find_terrain_set("delete_terrain_set", name)?;
        let mut after = self.doc.terrain_sets().to_vec();
        after.remove(i);
        self.set_terrains_step("Delete terrain set", Vec::new(), after);
        Ok(Outcome::text(self.note_transaction(format!(
            "Deleted terrain set \"{name}\"; its tiles stay in the tileset"
        ))))
    }

    /// Gives `tile` its terrain at the places given; the rest stay as they
    /// were (none, for a tile new to the set). A tile left with no terrain
    /// leaves the set.
    pub(super) fn set_terrain_tile(
        &mut self,
        name: &str,
        tile: usize,
        places: [Option<u8>; 9],
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "set_terrain_tile";
        self.terrain_grid(WHAT)?;
        let (i, mut set) = self.find_terrain_set(WHAT, name)?;
        if tile >= self.doc.tiles().len() {
            return Err(Error::invalid(format!(
                "{WHAT}: there is no tile {tile}; the tileset has {} tiles",
                self.doc.tiles().len()
            )));
        }
        let mut wang = set.tiles.get(&(tile as u16)).copied().unwrap_or([0; 9]);
        for (p, v) in places.iter().enumerate() {
            let Some(v) = *v else { continue };
            if !set.kind.uses(p) {
                return Err(Error::invalid(format!(
                    "{WHAT}: a {} set has no terrain at the {}",
                    set.kind.name(),
                    PLACES[p].replace('_', " ")
                )));
            }
            if v != 0 {
                set.check_terrain(WHAT, v)?;
            }
            wang[p] = v;
        }
        let summary = if wang.iter().all(|&v| v == 0) {
            set.tiles.remove(&(tile as u16));
            format!("Tile {tile} has no terrain in \"{name}\" now; it left the set")
        } else {
            set.tiles.insert(tile as u16, wang);
            format!("Tile {tile} in \"{name}\": {}", describe_wang(&set, &wang))
        };
        let mut after = self.doc.terrain_sets().to_vec();
        after[i] = set;
        self.set_terrains_step("Set terrain tile", Vec::new(), after);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Makes a terrain set from six pieces in the slots from (x, y) on,
    /// on the current layer, or with `extend` adds their tiles to the set
    /// called `name`; lays the tiles out from `place` if given.
    pub(super) fn generate_terrain(
        &mut self,
        name: &str,
        layout: Layout,
        (x, y): (i32, i32),
        (terrain_name, background): (Option<&str>, Option<&str>),
        place: Option<(i32, i32)>,
        extend: bool,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "generate_terrain";
        let g = self.terrain_grid(WHAT)?;
        // The set the tiles join: a new one, or with `extend` the one
        // called `name`, and its place in the list.
        let (at, mut set) = if extend {
            let (i, set) = self.find_terrain_set(WHAT, name)?;
            if set.kind != layout.kind() {
                return Err(Error::invalid(format!(
                    "{WHAT}: terrain set \"{name}\" is a {} set, which the {} layout does not make",
                    set.kind.name(),
                    Layout::NAMES[layout as usize]
                )));
            }
            (Some(i), set)
        } else {
            self.check_new_set(WHAT, name)?;
            let set = TerrainSet {
                name: name.to_owned(),
                kind: layout.kind(),
                terrains: Vec::new(),
                tiles: BTreeMap::new(),
            };
            (None, set)
        };
        let terrain_name = match (terrain_name, extend) {
            (Some(t), _) => t,
            (None, false) => name,
            (None, true) => {
                return Err(Error::invalid(format!(
                    "{WHAT}: name the terrain these pieces add to \"{name}\" with terrain"
                )));
            }
        };
        let first = set.terrains.first().cloned();
        let background = match (background, &first) {
            (Some(b), _) => b,
            (None, Some(first)) => first.as_str(),
            (None, None) => "background",
        };
        for n in [terrain_name, background] {
            terrain::check_name(WHAT, n)?;
        }
        if terrain_name == background {
            return Err(Error::invalid(format!(
                "{WHAT}: the terrain and the background need different names"
            )));
        }
        // Each name's number in the set, adding the new ones.
        let mut number = |n: &str| -> Result<u8, Error> {
            if let Some(i) = set.terrains.iter().position(|t| t == n) {
                return Ok(i as u8 + 1);
            }
            if set.terrains.len() >= MAX_TERRAINS {
                return Err(Error::invalid(format!(
                    "{WHAT}: a set has at most {MAX_TERRAINS} terrains"
                )));
            }
            set.terrains.push(n.to_owned());
            Ok(set.terrains.len() as u8)
        };
        let (bg_n, terrain_n) = (number(background)?, number(terrain_name)?);
        // Painting a slot at a time gives the border to the lower-numbered
        // terrain, and the pieces draw the border inside the terrain, so
        // the background has to come first.
        if layout == Layout::Blob && bg_n > terrain_n {
            return Err(Error::invalid(format!(
                "{WHAT}: in \"{name}\", {background} is terrain {bg_n} and {terrain_name} terrain {terrain_n}; where two meet the lower number takes the border, so draw the pieces the other way round, with {terrain_name} as the background"
            )));
        }
        match layout {
            Layout::DualGrid if !g.square() => {
                return Err(Error::invalid(format!(
                    "{WHAT}: the dual grid turns its pieces, so it needs square tiles, not {}x{}",
                    g.tile_width, g.tile_height
                )));
            }
            Layout::Blob if g.tile_width < 2 || g.tile_height < 2 => {
                return Err(Error::invalid(format!(
                    "{WHAT}: the blob is made of quarter tiles, so tiles need to be at least 2x2"
                )));
            }
            _ => {}
        }
        let start = self.doc.slot_at(x, y).ok_or_else(|| {
            Error::invalid(format!(
                "{WHAT}: ({x}, {y}) is off the {}x{} canvas",
                self.doc.width(),
                self.doc.height()
            ))
        })?;
        let (cols, rows) = self.doc.slot_counts();
        let total = (cols * rows) as usize;
        if start + 6 > total {
            return Err(Error::invalid(format!(
                "{WHAT}: six pieces from slot {start} run past the last slot; the canvas has {total} slots"
            )));
        }
        let layer = self.doc.current_layer();
        let pieces: Vec<Vec<u8>> = (start..start + 6)
            .map(|s| self.doc.slot_pixels(layer, s))
            .collect();
        // The generators number the background 1 and the terrain 2.
        let made: Vec<(Vec<u8>, terrain::Wang)> = match layout {
            Layout::DualGrid => terrain::dual_grid(&pieces, &g),
            Layout::Blob => terrain::blob(&pieces, &g),
        }
        .into_iter()
        .map(|(pixels, wang)| {
            let wang = wang.map(|t| match t {
                1 => bg_n,
                2 => terrain_n,
                other => other,
            });
            (pixels, wang)
        })
        .collect();

        // Where the tiles go on the canvas, if asked: a block of empty
        // slots.
        let (bw, bh) = layout.block();
        let block: Option<Vec<usize>> = match place {
            None => None,
            Some((px, py)) => {
                let first = self.doc.slot_at(px, py).ok_or_else(|| {
                    Error::invalid(format!("{WHAT}: ({px}, {py}) is off the canvas"))
                })?;
                let (c, r) = (first as u32 % cols, first as u32 / cols);
                if c + bw > cols || r + bh > rows {
                    return Err(Error::invalid(format!(
                        "{WHAT}: the tiles need a block of {bw}x{bh} slots, which from column {c}, row {r} runs off the {cols}x{rows} slots"
                    )));
                }
                let slots: Vec<usize> = (0..bh)
                    .flat_map(|dr| (0..bw).map(move |dc| ((r + dr) * cols + c + dc) as usize))
                    .collect();
                if let Some(&busy) = slots.iter().find(|&&s| {
                    self.doc.layers()[layer].slot(s).is_some()
                        || self.doc.slot_pixels(layer, s).iter().any(|&p| p != 0)
                }) {
                    return Err(Error::invalid(format!(
                        "{WHAT}: slot {busy} (column {}, row {}) in the {bw}x{bh} block is not empty; place the tiles over empty slots",
                        busy as u32 % cols,
                        busy as u32 / cols
                    )));
                }
                Some(slots)
            }
        };

        // Each tile: an identical one already in the tileset, or a new one.
        let mut tiles: Vec<Tile> = self.doc.tiles().to_vec();
        let mut ops = Vec::new();
        let in_set = set.tiles.len();
        let mut set_tiles = std::mem::take(&mut set.tiles);
        let mut links = Vec::new();
        let mut new = 0;
        for (pixels, wang) in &made {
            let tile = match tiles.iter().position(|t| **t == **pixels) {
                Some(t) => t,
                None => {
                    if tiles.len() >= MAX_TILES {
                        return Err(Error::invalid(format!(
                            "{WHAT}: the tileset would pass {MAX_TILES} tiles"
                        )));
                    }
                    let t: Tile = pixels.clone().into();
                    tiles.push(t.clone());
                    ops.push(Op::PushTile(t));
                    new += 1;
                    tiles.len() - 1
                }
            };
            set_tiles.entry(tile as u16).or_insert(*wang);
            links.push(TileRef::new(tile, Orient::IDENTITY));
        }
        let shared = made.len() - (set_tiles.len() - in_set);
        set.tiles = set_tiles;
        let summary_terrains = set.describe_terrains();
        let mut after = self.doc.terrain_sets().to_vec();
        match at {
            Some(i) => after[i] = set,
            None => after.push(set),
        }
        let before = self.doc.terrain_sets().to_vec();
        ops.push(Op::Terrains(Box::new([before, after])));
        // The new tiles exist once these ops run, so place them after.
        for op in &ops {
            op.apply(&mut self.doc);
        }
        let mut placed = Vec::new();
        if let Some(slots) = &block {
            let mut slot_changes = Vec::new();
            for (&s, &link) in slots.iter().zip(&links) {
                placed.extend(self.slot_redraw(layer, s, link));
                slot_changes.push(SlotChange {
                    layer: layer as u16,
                    slot: s as u32,
                    before: None,
                    after: Some(link),
                });
            }
            let more = vec![Op::Slots(slot_changes), Op::Pixels(placed)];
            for op in &more {
                op.apply(&mut self.doc);
            }
            ops.extend(more);
        }
        self.record(crate::history::Step::new("Generate terrain", ops));

        let mut summary = format!(
            "{} terrain set \"{name}\" ({}): {} tiles, {new} new",
            if extend { "Added to" } else { "Generated" },
            match layout {
                Layout::DualGrid => "dual grid, corners",
                Layout::Blob => "blob, edges and corners",
            },
            made.len()
        );
        if shared > 0 {
            summary.push_str(&format!(
                "; {shared} came out the same as another and share its tile"
            ));
        }
        summary.push_str(&format!("; terrains {summary_terrains}"));
        if block.is_some() {
            summary.push_str(&format!("; laid out in {bw}x{bh} slots"));
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Paints `terrain` of a set at canvas points: on a corner set the
    /// nearest place where slots meet, otherwise the slot under the point.
    pub(super) fn paint_terrain(
        &mut self,
        name: &str,
        terrain: u8,
        points: &[(i32, i32)],
        layer: Option<usize>,
    ) -> Result<Outcome, Error> {
        let layer = self.layer_or_current(layer)?;
        let TerrainPaint {
            set,
            links,
            changes,
            rough,
            painted,
        } = self.terrain_paint(name, terrain, points, layer)?;
        let terrain_name = &set.terrains[terrain as usize - 1];
        let places = match (set.kind, painted) {
            (TerrainKind::Corner, 1) => "1 corner".to_owned(),
            (TerrainKind::Corner, n) => format!("{n} corners"),
            (_, 1) => "1 slot".to_owned(),
            (_, n) => format!("{n} slots"),
        };
        if changes.is_empty() {
            return Ok(Outcome::text(format!(
                "Painted {terrain_name} at {places}: every slot already fits"
            )));
        }
        let mut slot_changes = Vec::new();
        let mut pixels = Vec::new();
        for &(s, link) in &changes {
            pixels.extend(self.slot_redraw(layer, s, link));
            slot_changes.push(SlotChange {
                layer: layer as u16,
                slot: s as u32,
                before: links[s],
                after: Some(link),
            });
        }
        self.apply(
            "Paint terrain",
            vec![Op::Slots(slot_changes), Op::Pixels(pixels)],
        );
        let mut summary = format!(
            "Painted {terrain_name} at {places}: {} slots changed",
            changes.len()
        );
        if rough > 0 {
            summary.push_str(&format!(
                "; {rough} fit only roughly, as the set has no tile with exactly those terrains"
            ));
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// What painting `terrain` at `points` on the current layer would
    /// change, without changing it: each slot and the link it would get.
    /// The window's terrain brush shows this while it is dragged.
    pub fn preview_terrain(
        &self,
        name: &str,
        terrain: u8,
        points: &[(i32, i32)],
    ) -> Result<Vec<(usize, TileRef)>, Error> {
        let layer = self.doc.current_layer();
        Ok(self.terrain_paint(name, terrain, points, layer)?.changes)
    }

    /// Works out a terrain painting without making it.
    fn terrain_paint(
        &self,
        name: &str,
        terrain: u8,
        points: &[(i32, i32)],
        layer: usize,
    ) -> Result<TerrainPaint, Error> {
        const WHAT: &str = "paint_terrain";
        let g = self.terrain_grid(WHAT)?;
        let (_, set) = self.find_terrain_set(WHAT, name)?;
        set.check_terrain(WHAT, terrain)?;
        if set.tiles.is_empty() {
            return Err(Error::state(format!(
                "{WHAT}: terrain set \"{name}\" has no tiles yet; give tiles their terrain with set_terrain_tile, or make a set with generate_terrain"
            )));
        }
        let (cols, rows) = self.doc.slot_counts();
        let (cols, rows) = (cols as usize, rows as usize);
        let links: Vec<Option<TileRef>> = (0..cols * rows)
            .map(|s| self.doc.layers()[layer].slot(s))
            .collect();
        let (tw, th) = (g.tile_width as i32, g.tile_height as i32);
        let (changes, rough, painted) = if set.kind == TerrainKind::Corner {
            let mut at: Vec<(usize, usize)> = Vec::new();
            for &(x, y) in points {
                let (c, r) = ((x + tw / 2).div_euclid(tw), (y + th / 2).div_euclid(th));
                if (0..=cols as i32).contains(&c) && (0..=rows as i32).contains(&r) {
                    let p = (c as usize, r as usize);
                    if !at.contains(&p) {
                        at.push(p);
                    }
                }
            }
            let (ch, rough) = terrain::paint_corners(&set, &g, (cols, rows), &links, &at, terrain);
            (ch, rough, at.len())
        } else {
            let mut at: Vec<usize> = Vec::new();
            for &(x, y) in points {
                if let Some(s) = self.doc.slot_at(x, y)
                    && !at.contains(&s)
                {
                    at.push(s);
                }
            }
            let (ch, rough) = terrain::paint_cells(&set, &g, (cols, rows), &links, &at, terrain);
            (ch, rough, at.len())
        };
        if painted == 0 {
            return Err(Error::invalid(format!(
                "{WHAT}: every point is off the canvas"
            )));
        }
        Ok(TerrainPaint {
            set,
            links,
            changes,
            rough,
            painted,
        })
    }

    pub(super) fn terrains_json(&self) -> Value {
        self.doc
            .terrain_sets()
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "kind": t.kind.name(),
                    "terrains": t.terrains,
                    "tiles": t.tiles.iter().map(|(tile, w)| {
                        let mut places = serde_json::Map::new();
                        places.insert("tile".into(), json!(tile));
                        for (p, &v) in w.iter().enumerate() {
                            if v != 0 {
                                places.insert(PLACES[p].into(), json!(v));
                            }
                        }
                        Value::Object(places)
                    }).collect::<Vec<_>>(),
                })
            })
            .collect()
    }
}

/// "grass at the top left and top right, dirt at the bottom right..."
fn describe_wang(set: &TerrainSet, wang: &Wang) -> String {
    let mut parts = Vec::new();
    for (n, terrain) in set.terrains.iter().enumerate() {
        let at: Vec<String> = (0..9)
            .filter(|&p| wang[p] as usize == n + 1)
            .map(|p| PLACES[p].replace('_', " "))
            .collect();
        if !at.is_empty() {
            parts.push(format!("{terrain} at the {}", at.join(", ")));
        }
    }
    parts.join("; ")
}

/// A terrain painting worked out: the set, the layer's links before, each
/// slot to change with its new link, how many fit only roughly, and how
/// many corners or slots were painted.
struct TerrainPaint {
    set: TerrainSet,
    links: Vec<Option<TileRef>>,
    changes: Vec<(usize, TileRef)>,
    rough: usize,
    painted: usize,
}
