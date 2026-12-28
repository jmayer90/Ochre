//! The session's tile commands, and how edits to linked slots reach their
//! tile and every other slot linked to it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::json;

use super::{Live, Outcome, Session};
use crate::document::{Canvas, Layer, LayerProps};
use crate::history::{Op, PixelChange, SlotChange, TilePixelChange};
use crate::render::{self, Backdrop, RenderOptions};
use crate::tiles::{
    Grid, MAX_TILES, Orient, RandomMix, Rng, Tile, TileIndex, TileMix, TileMode, TileRef, oriented,
    unoriented,
};
use crate::{Bounds, Document, Error};

/// How slots for a tile command are chosen: one, a region, or all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotRegion {
    /// The slot holding this pixel.
    At(i32, i32),
    /// Every slot touching this rectangle.
    Rect(Bounds),
    /// Every slot.
    All,
}

impl Session {
    /// The grid, or an error naming the command for a document without one.
    fn grid_for(&self, what: &str) -> Result<Grid, Error> {
        self.doc.grid().ok_or_else(|| {
            Error::state(format!(
                "{what}: the document has no tile grid; give one with set_tile_grid"
            ))
        })
    }

    /// The slot holding (x, y), checked.
    fn slot_for(&self, what: &str, x: i32, y: i32) -> Result<usize, Error> {
        self.grid_for(what)?;
        self.doc.slot_at(x, y).ok_or_else(|| {
            Error::invalid(format!(
                "{what}: ({x}, {y}) is outside the {}x{} canvas",
                self.doc.width(),
                self.doc.height()
            ))
        })
    }

    /// The slots a region covers, in order.
    fn slots_in(&self, what: &str, region: SlotRegion) -> Result<Vec<usize>, Error> {
        let g = self.grid_for(what)?;
        let (cols, rows) = self.doc.slot_counts();
        Ok(match region {
            SlotRegion::At(x, y) => vec![self.slot_for(what, x, y)?],
            SlotRegion::All => (0..(cols * rows) as usize).collect(),
            SlotRegion::Rect(r) => {
                let r = render::clip_region(&self.doc, r)?;
                let (c0, r0) = (r.x as u32 / g.tile_width, r.y as u32 / g.tile_height);
                let c1 = (r.x as u32 + r.width - 1) / g.tile_width;
                let r1 = (r.y as u32 + r.height - 1) / g.tile_height;
                (r0..=r1)
                    .flat_map(|row| (c0..=c1).map(move |c| (row * cols + c) as usize))
                    .collect()
            }
        })
    }

    pub(super) fn set_tile_mode(&mut self, mode: TileMode) -> Outcome {
        self.tile_mode = mode;
        Outcome::text(match mode {
            TileMode::All => "Drawing on a tile changes it everywhere it is used",
            TileMode::Auto => {
                "Drawing on a tile used more than once gives that slot a new tile; a tile used once changes in place"
            }
            TileMode::New => "Drawing on a tile gives that slot a new tile of its own",
        })
    }

    pub fn tile_mode(&self) -> TileMode {
        self.tile_mode
    }

    /// Adds, changes or removes the tile grid. Changing it removes the
    /// tileset and every link (the pixels stay).
    pub(super) fn set_tile_grid(&mut self, size: Option<(u32, u32)>) -> Result<Outcome, Error> {
        let (w, h) = (self.doc.width(), self.doc.height());
        let grid = size.map(|(tw, th)| Grid::new(tw, th, w, h)).transpose()?;
        if grid == self.doc.grid() {
            return Ok(Outcome::text(match grid {
                Some(g) => format!("The tiles are already {}x{}", g.tile_width, g.tile_height),
                None => "The document has no tile grid".into(),
            }));
        }
        let tiles = self.doc.tiles().len();
        let before = self.doc.canvas();
        let after = Canvas {
            grid,
            tiles: Vec::new(),
            slots: vec![Vec::new(); before.layers.len()],
            animations: Vec::new(),
            terrains: Vec::new(),
            mix: None,
            ..before.clone()
        };
        let label = if grid.is_some() {
            "Set tile grid"
        } else {
            "Remove tile grid"
        };
        self.apply(
            label,
            vec![Op::Canvas {
                before: Box::new(before),
                after: Box::new(after),
            }],
        );
        let mut summary = match grid {
            Some(g) => format!(
                "Tiles are now {}x{}: {} across, {} down",
                g.tile_width,
                g.tile_height,
                g.columns(w),
                g.rows(h)
            ),
            None => "Removed the tile grid".into(),
        };
        if tiles > 0 {
            summary.push_str(&format!(
                "; the {tiles} tiles and their links were removed, the pixels stay"
            ));
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Changes the tile size, keeping every tile and link: each tile, and
    /// each slot's pixels, are scaled to the new size or (not `scale`) kept
    /// their size and placed by `anchor`. Linked slots are drawn again from
    /// their new tile; a link turned a quarter, which only square tiles
    /// allow, becomes plain pixels when the new tiles are not square.
    pub(super) fn resize_tiles(
        &mut self,
        width: u32,
        height: u32,
        scale: bool,
        anchor: usize,
    ) -> Result<Outcome, Error> {
        let old = self.grid_for("resize_tiles")?;
        let (cols, rows) = (old.columns(self.doc.width()), old.rows(self.doc.height()));
        let (new_w, new_h) = (cols * width, rows * height);
        if new_w > crate::MAX_SIDE || new_h > crate::MAX_SIDE {
            return Err(Error::invalid(format!(
                "resize_tiles: {cols} × {rows} tiles of {width}x{height} make a {new_w}x{new_h} canvas; the most is {} pixels a side",
                crate::MAX_SIDE
            )));
        }
        let grid = Grid::new(width, height, new_w, new_h)?;
        if grid == old {
            return Ok(Outcome::text(format!(
                "The tiles are already {width}x{height}; nothing changed"
            )));
        }
        let fit = Fit::new(old, grid, scale, anchor);
        let before = self.doc.canvas();
        let tiles: Vec<Tile> = before.tiles.iter().map(|t| fit.apply(t).into()).collect();
        let (ow, oh) = (old.tile_width as usize, old.tile_height as usize);
        let (nw, nh) = (width as usize, height as usize);
        let mut unlinked = 0;
        let mut layers = Vec::with_capacity(before.layers.len());
        let mut all_slots = Vec::with_capacity(before.layers.len());
        for (pixels, slots) in before.layers.iter().zip(&before.slots) {
            let mut out = vec![0; new_w as usize * new_h as usize];
            let mut links = slots.clone();
            for slot in 0..(cols * rows) as usize {
                let (c, r) = (slot % cols as usize, slot / cols as usize);
                let link = slots.get(slot).copied().flatten();
                let block = match link {
                    Some(l) if grid.allows(l.orient) => {
                        oriented(&tiles[l.tile as usize], l.orient, &grid)
                    }
                    _ => {
                        if let Some(l @ Some(_)) = links.get_mut(slot) {
                            *l = None;
                            unlinked += 1;
                        }
                        let mut own = Vec::with_capacity(ow * oh);
                        for y in 0..oh {
                            let from = (r * oh + y) * before.width as usize + c * ow;
                            own.extend_from_slice(&pixels[from..from + ow]);
                        }
                        fit.apply(&own)
                    }
                };
                for y in 0..nh {
                    let to = (r * nh + y) * new_w as usize + c * nw;
                    out[to..to + nw].copy_from_slice(&block[y * nw..(y + 1) * nw]);
                }
            }
            if links.iter().all(Option::is_none) {
                links.clear();
            }
            layers.push(out);
            all_slots.push(links);
        }
        let after = Canvas {
            width: new_w,
            height: new_h,
            layers,
            slots: all_slots,
            grid: Some(grid),
            tiles,
            ..before.clone()
        };
        let mut ops = Vec::new();
        if let Some(selection) = self.doc.selection_shared() {
            ops.push(Op::Selection {
                before: Some(selection),
                after: None,
            });
        }
        ops.push(Op::Canvas {
            before: Box::new(before),
            after: Box::new(after),
        });
        self.apply("Resize tiles", ops);
        // The mirror axes are a guide, not part of undo: put their crossing
        // back in the middle if it no longer lies inside.
        let mut symmetry = self.doc.symmetry();
        if symmetry.centre.is_some() && symmetry.check(new_w, new_h, Some(grid)).is_err() {
            symmetry.centre = None;
            self.doc.set_symmetry(symmetry);
        }
        let how = if scale {
            "scaled".to_owned()
        } else {
            format!(
                "kept their size, anchored {}",
                crate::document::ANCHORS[anchor].replace('_', " ")
            )
        };
        let mut summary = format!(
            "Tiles are now {width}x{height} (were {}x{}): {} tiles {how}; the canvas is {new_w}x{new_h}",
            old.tile_width,
            old.tile_height,
            self.doc.tiles().len()
        );
        if unlinked > 0 {
            summary.push_str(&format!(
                "; {unlinked} slots showed a tile turned a quarter, which tiles that are not square cannot, so they keep their pixels without a link"
            ));
        }
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Links the slot at (x, y) to a tile: an existing one showing the same
    /// pixels in some orientation (with `reuse`), or a new one.
    pub(super) fn add_tile(
        &mut self,
        x: i32,
        y: i32,
        layer: Option<usize>,
        reuse: bool,
    ) -> Result<Outcome, Error> {
        let layer = self.layer_or_current(layer)?;
        let slot = self.slot_for("add_tile", x, y)?;
        if let Some(r) = self.doc.layers()[layer].slot(slot) {
            return Err(Error::state(format!(
                "add_tile: that slot is already tile {}",
                r.tile
            )));
        }
        let (linked, summary) = self.link_slots(layer, &[slot], reuse, true)?;
        debug_assert_eq!(linked, 1);
        let link = self.doc.layers()[layer].slot(slot).expect("just linked");
        Ok(Outcome {
            summary: self.note_transaction(summary),
            data: Some(serde_json::json!({
                "tile": link.tile,
                "turns": link.orient.turns(),
                "mirrored": link.orient.mirrored(),
            })),
            ..Outcome::default()
        })
    }

    /// Links every unlinked slot of a region to a tile, finding repeats in
    /// any orientation.
    pub(super) fn add_tiles(
        &mut self,
        region: SlotRegion,
        layer: Option<usize>,
        empty: bool,
    ) -> Result<Outcome, Error> {
        let layer = self.layer_or_current(layer)?;
        let slots: Vec<usize> = self
            .slots_in("add_tiles", region)?
            .into_iter()
            .filter(|&s| self.doc.layers()[layer].slot(s).is_none())
            .filter(|&s| empty || self.doc.slot_pixels(layer, s).iter().any(|&p| p != 0))
            .collect();
        if slots.is_empty() {
            return Ok(Outcome::text(
                "add_tiles: no unlinked slots with anything drawn",
            ));
        }
        let (_, summary) = self.link_slots(layer, &slots, true, false)?;
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Links `slots` of a layer to matching tiles, adding new tiles for
    /// pictures not in the tileset, as one step. Returns how many were
    /// linked and a summary.
    pub(super) fn link_slots(
        &mut self,
        layer: usize,
        slots: &[usize],
        reuse: bool,
        one: bool,
    ) -> Result<(usize, String), Error> {
        let g = self.grid_for("add_tile")?;
        let mut index = if reuse {
            TileIndex::new(&g, self.doc.tiles().iter().map(|t| &t[..]))
        } else {
            TileIndex::default()
        };
        let mut ops = Vec::new();
        let mut links = Vec::new();
        let (mut fresh, mut turned, mut repeats) = (0usize, 0usize, 0usize);
        let mut count = self.doc.tiles().len();
        for &slot in slots {
            let pixels = self.doc.slot_pixels(layer, slot);
            let link = match index.find(&g, &pixels) {
                Some(r) => {
                    repeats += 1;
                    if r.orient != Orient::IDENTITY {
                        turned += 1;
                    }
                    r
                }
                None => {
                    if count >= MAX_TILES {
                        return Err(Error::invalid(format!(
                            "the tileset is full: {MAX_TILES} tiles"
                        )));
                    }
                    if reuse {
                        index.add(&g, count, &pixels);
                    }
                    ops.push(Op::PushTile(pixels.into()));
                    fresh += 1;
                    count += 1;
                    TileRef::new(count - 1, Orient::IDENTITY)
                }
            };
            links.push(SlotChange {
                layer: layer as u16,
                slot: slot as u32,
                before: self.doc.layers()[layer].slot(slot),
                after: Some(link),
            });
        }
        let linked = links.len();
        ops.push(Op::Slots(links.clone()));
        let label = if one { "Add tile" } else { "Add tiles" };
        self.apply(label, ops);
        let summary = if one {
            let r = links[0].after.expect("linked");
            if fresh == 1 {
                format!("Added tile {} from the slot", r.tile)
            } else {
                format!(
                    "The slot matches tile {} ({}); linked it",
                    r.tile,
                    r.orient.describe()
                )
            }
        } else {
            let mut s = format!("Linked {linked} slots: {fresh} new tiles");
            if repeats > 0 {
                s.push_str(&format!(", {repeats} repeats"));
                if turned > 0 {
                    s.push_str(&format!(" ({turned} turned or mirrored)"));
                }
            }
            s
        };
        Ok((linked, summary))
    }

    /// Puts a tile in the slot at (x, y), turned as asked.
    pub(super) fn place_tile(
        &mut self,
        tile: Option<usize>,
        x: i32,
        y: i32,
        orient: Orient,
        layer: Option<usize>,
    ) -> Result<Outcome, Error> {
        let layer = self.layer_or_current(layer)?;
        let g = self.grid_for("place_tile")?;
        let slot = self.slot_for("place_tile", x, y)?;
        let Some(tile) = tile else {
            return self.clear_slot(layer, slot);
        };
        self.check_tile("place_tile", tile)?;
        if !g.allows(orient) {
            return Err(Error::invalid(format!(
                "place_tile: {}x{} tiles are not square, so they turn only by half turns",
                g.tile_width, g.tile_height
            )));
        }
        let link = TileRef::new(tile, orient);
        let changes = self.slot_redraw(layer, slot, link);
        let changed = changes.len();
        self.apply(
            "Place tile",
            vec![
                Op::Slots(vec![SlotChange {
                    layer: layer as u16,
                    slot: slot as u32,
                    before: self.doc.layers()[layer].slot(slot),
                    after: Some(link),
                }]),
                Op::Pixels(changes),
            ],
        );
        Ok(Outcome::text(self.note_transaction(format!(
            "Placed tile {tile} ({}): {changed} pixels changed",
            orient.describe()
        ))))
    }

    /// Unlinks a slot and clears its pixels to colour 0: the clear stamp.
    fn clear_slot(&mut self, layer: usize, slot: usize) -> Result<Outcome, Error> {
        let b = self.doc.slot_bounds(slot).expect("checked");
        let w = self.doc.width() as usize;
        let pixels = self.doc.layers()[layer].pixels();
        let mut changes = Vec::new();
        for y in b.y..b.y + b.height as i32 {
            for x in b.x..b.x + b.width as i32 {
                let index = y as usize * w + x as usize;
                if pixels[index] != 0 {
                    changes.push(PixelChange {
                        index: index as u32,
                        layer: layer as u16,
                        before: pixels[index],
                        after: 0,
                    });
                }
            }
        }
        let before = self.doc.layers()[layer].slot(slot);
        if before.is_none() && changes.is_empty() {
            return Ok(Outcome::text("place_tile: the slot is already clear"));
        }
        let mut ops = Vec::new();
        if before.is_some() {
            ops.push(Op::Slots(vec![SlotChange {
                layer: layer as u16,
                slot: slot as u32,
                before,
                after: None,
            }]));
        }
        ops.push(Op::Pixels(changes));
        self.apply("Clear slot", ops);
        Ok(Outcome::text(self.note_transaction(
            "Cleared the slot: unlinked, every pixel colour 0".to_owned(),
        )))
    }

    /// Paints the slots under `points` with tiles from `mix` picked at
    /// random by weight, turned and mirrored at random if asked: one step.
    /// The same seed gives the same result.
    pub(super) fn paint_tiles(
        &mut self,
        mix: Option<&str>,
        points: &[(i32, i32)],
        seed: Option<u64>,
        (turn, mirror): (Option<bool>, Option<bool>),
        layer: Option<usize>,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "paint_tiles";
        let layer = self.layer_or_current(layer)?;
        let g = self.grid_for(WHAT)?;
        // Without tiles, the document's saved mix, turned and mirrored as
        // it says unless the call says otherwise.
        let (mix, turn, mirror) = match mix {
            Some(text) => (
                TileMix::parse(text, self.doc.tiles().len())
                    .map_err(|e| Error::invalid(format!("{WHAT}: {e}")))?,
                turn.unwrap_or(false),
                mirror.unwrap_or(false),
            ),
            None => {
                let saved = self.doc.tile_mix().ok_or_else(|| {
                    Error::invalid(format!(
                        "{WHAT}: give tiles, such as \"0:3, 1\", or keep a mix with set_tile_mix"
                    ))
                })?;
                (
                    saved.tiles.clone(),
                    turn.unwrap_or(saved.turn),
                    mirror.unwrap_or(saved.mirror),
                )
            }
        };
        let mut slots: Vec<usize> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for &(x, y) in points {
            if let Some(s) = self.doc.slot_at(x, y)
                && seen.insert(s)
            {
                slots.push(s);
            }
        }
        if slots.is_empty() {
            return Err(Error::invalid(format!(
                "{WHAT}: every point is off the canvas"
            )));
        }
        let orients: Vec<Orient> = Orient::ALL
            .into_iter()
            .filter(|o| (turn || o.turns() == 0) && (mirror || !o.mirrored()) && g.allows(*o))
            .collect();
        let seed = seed.unwrap_or_else(fresh_seed);
        let mut rng = Rng::new(seed);
        let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut turned = 0;
        let mut slot_changes = Vec::new();
        let mut pixels = Vec::new();
        for &s in &slots {
            let tile = mix.pick(&mut rng);
            let orient = orients[rng.below(orients.len() as u64) as usize];
            *counts.entry(tile).or_default() += 1;
            if orient != Orient::IDENTITY {
                turned += 1;
            }
            let link = TileRef::new(tile, orient);
            pixels.extend(self.slot_redraw(layer, s, link));
            slot_changes.push(SlotChange {
                layer: layer as u16,
                slot: s as u32,
                before: self.doc.layers()[layer].slot(s),
                after: Some(link),
            });
        }
        self.apply(
            "Paint tiles",
            vec![Op::Slots(slot_changes), Op::Pixels(pixels)],
        );
        let each: Vec<String> = counts
            .iter()
            .map(|(t, n)| format!("tile {t} ×{n}"))
            .collect();
        let mut summary = format!(
            "Painted {} at random from {} (seed {seed}): {}",
            match slots.len() {
                1 => "1 slot".to_owned(),
                n => format!("{n} slots"),
            },
            mix.text(),
            each.join(", ")
        );
        if turned > 0 {
            summary.push_str(&format!("; {turned} turned or mirrored"));
        }
        Ok(Outcome {
            summary: self.note_transaction(summary),
            data: Some(json!({ "seed": seed })),
            ..Outcome::default()
        })
    }

    /// Keeps the random stamp's mix with the document: tiles
    /// and weights as text, and whether tiles are turned and mirrored at
    /// random. Left out, each keeps its value; `clear` forgets the mix.
    pub(super) fn set_tile_mix(
        &mut self,
        tiles: Option<&str>,
        clear: bool,
        (turn, mirror): (Option<bool>, Option<bool>),
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "set_tile_mix";
        self.grid_for(WHAT)?;
        let before = self.doc.tile_mix().cloned();
        let after = match tiles {
            _ if clear => None,
            Some(text) => Some(RandomMix {
                tiles: TileMix::parse(text, self.doc.tiles().len())
                    .map_err(|e| Error::invalid(format!("{WHAT}: {e}")))?,
                turn: turn.or(before.as_ref().map(|m| m.turn)).unwrap_or(false),
                mirror: mirror
                    .or(before.as_ref().map(|m| m.mirror))
                    .unwrap_or(false),
            }),
            None => {
                let Some(mix) = &before else {
                    return Err(Error::state(format!(
                        "{WHAT}: there is no mix yet; give its tiles, such as \"0:3, 1\""
                    )));
                };
                Some(RandomMix {
                    turn: turn.unwrap_or(mix.turn),
                    mirror: mirror.unwrap_or(mix.mirror),
                    ..mix.clone()
                })
            }
        };
        let summary = match &after {
            None if before.is_none() => return Ok(Outcome::text("There is no tile mix to forget")),
            None => "Forgot the tile mix".to_owned(),
            Some(m) => describe_mix("Tile mix", m),
        };
        if after == before {
            return Ok(Outcome::text(format!("{summary} (unchanged)")));
        }
        self.apply("Set tile mix", vec![Op::Mix(Box::new([before, after]))]);
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    fn check_tile(&self, what: &str, tile: usize) -> Result<(), Error> {
        match self.doc.tiles().len() {
            0 => Err(Error::state(format!("{what}: the tileset is empty"))),
            n if tile >= n => Err(Error::invalid(format!(
                "{what}: there is no tile {tile}; the tileset has tiles 0 to {}",
                n - 1
            ))),
            _ => Ok(()),
        }
    }

    /// The pixel changes that make a slot show `link`.
    pub(super) fn slot_redraw(&self, layer: usize, slot: usize, link: TileRef) -> Vec<PixelChange> {
        let g = self.doc.grid().expect("checked");
        let shown = oriented(&self.doc.tiles()[link.tile as usize], link.orient, &g);
        let b = self.doc.slot_bounds(slot).expect("checked");
        let w = self.doc.width() as usize;
        let pixels = self.doc.layers()[layer].pixels();
        let mut changes = Vec::new();
        for (i, &after) in shown.iter().enumerate() {
            let (sx, sy) = (i % b.width as usize, i / b.width as usize);
            let index = (b.y as usize + sy) * w + b.x as usize + sx;
            if pixels[index] != after {
                changes.push(PixelChange {
                    index: index as u32,
                    layer: layer as u16,
                    before: pixels[index],
                    after,
                });
            }
        }
        changes
    }

    /// Makes slots free pixels again; the pixels stay.
    pub(super) fn unlink_tiles(
        &mut self,
        region: SlotRegion,
        layer: Option<usize>,
    ) -> Result<Outcome, Error> {
        let layer = self.layer_or_current(layer)?;
        let changes: Vec<SlotChange> = self
            .slots_in("unlink_tiles", region)?
            .into_iter()
            .filter_map(|s| {
                let before = self.doc.layers()[layer].slot(s)?;
                Some(SlotChange {
                    layer: layer as u16,
                    slot: s as u32,
                    before: Some(before),
                    after: None,
                })
            })
            .collect();
        let n = changes.len();
        if n == 0 {
            return Ok(Outcome::text("unlink_tiles: no linked slots there"));
        }
        self.apply("Unlink tiles", vec![Op::Slots(changes)]);
        Ok(Outcome::text(self.note_transaction(match n {
            1 => "Unlinked 1 slot; its pixels stay".to_owned(),
            n => format!("Unlinked {n} slots; their pixels stay"),
        })))
    }

    /// Removes a tile: its slots keep their pixels but are no longer
    /// linked, and later tiles move down one.
    pub(super) fn delete_tile(&mut self, tile: usize) -> Result<Outcome, Error> {
        self.grid_for("delete_tile")?;
        self.check_tile("delete_tile", tile)?;
        let used = self.doc.instances(tile).len();
        let mut map: Vec<Option<usize>> = (0..self.doc.tiles().len()).map(Some).collect();
        map[tile] = None;
        for m in map.iter_mut().skip(tile + 1) {
            *m = m.map(|i| i - 1);
        }
        self.retile("Delete tile", &map, &HashMap::new());
        Ok(Outcome::text(self.note_transaction(match used {
            0 => format!("Deleted tile {tile}"),
            n => format!("Deleted tile {tile}; its {n} slots keep their pixels, unlinked"),
        })))
    }

    /// Rebuilds the tileset as one step: tile `i` becomes `map[i]` (or is
    /// dropped, its slots unlinked), and slots of tiles in `relink` move to
    /// another tile with an extra turn.
    fn retile(&mut self, label: &str, map: &[Option<usize>], relink: &HashMap<usize, TileRef>) {
        let old = self.doc.tiles();
        let kept: Vec<(usize, &Tile)> = old
            .iter()
            .enumerate()
            .filter_map(|(i, t)| map[i].map(|n| (n, t)))
            .collect();
        let mut tiles: Vec<Tile> = vec![Tile::from(Vec::new()); kept.len()];
        for (n, t) in kept {
            tiles[n] = t.clone();
        }
        self.retile_to(label, tiles, map, relink);
    }

    /// Rebuilds the tileset as `tiles`, old tile `i` now being `map[i]`
    /// (or gone), with slots and terrain sets following, as one step.
    fn retile_to(
        &mut self,
        label: &str,
        tiles: Vec<Tile>,
        map: &[Option<usize>],
        relink: &HashMap<usize, TileRef>,
    ) {
        let before = self.doc.canvas();
        let mut after = before.clone();
        after.tiles = tiles;
        // Terrain sets follow their tiles. A duplicate merged into an
        // unturned original passes its terrain on if the original has none.
        for set in &mut after.terrains {
            let old = std::mem::take(&mut set.tiles);
            for (&t, wang) in &old {
                let t = t as usize;
                let to = match relink.get(&t) {
                    Some(r) if r.orient == Orient::IDENTITY => map[r.tile as usize],
                    Some(_) => None,
                    None => map[t],
                };
                if let Some(n) = to {
                    set.tiles.entry(n as u16).or_insert(*wang);
                }
            }
        }
        // So does the random stamp's mix.
        after.mix = before.mix.as_ref().and_then(|mix| {
            mix.renumbered(|t| match relink.get(&t) {
                Some(r) => map[r.tile as usize],
                None => map[t],
            })
        });
        for slots in &mut after.slots {
            for s in slots.iter_mut() {
                let Some(r) = *s else { continue };
                let old = r.tile as usize;
                *s = match relink.get(&old) {
                    // The duplicate showed as the original turned by
                    // `to.orient`; this slot showed the duplicate turned by
                    // `r.orient`.
                    Some(to) => {
                        map[to.tile as usize].map(|n| TileRef::new(n, to.orient.then(r.orient)))
                    }
                    None => map[old].map(|n| TileRef::new(n, r.orient)),
                };
            }
            if slots.iter().all(Option::is_none) {
                slots.clear();
            }
        }
        self.apply(
            label,
            vec![Op::Canvas {
                before: Box::new(before),
                after: Box::new(after),
            }],
        );
    }

    /// Adds a blank tile at the end of the tileset.
    pub(super) fn new_tile(&mut self) -> Result<Outcome, Error> {
        let g = self.grid_for("new_tile")?;
        let n = self.doc.tiles().len();
        if n >= MAX_TILES {
            return Err(Error::invalid(format!(
                "new_tile: the tileset is full: {MAX_TILES} tiles"
            )));
        }
        self.apply("New tile", vec![Op::PushTile(vec![0; g.area()].into())]);
        Ok(Outcome {
            summary: self.note_transaction(format!("Added blank tile {n}")),
            data: Some(serde_json::json!({ "tile": n })),
            ..Outcome::default()
        })
    }

    /// Copies a tile to just after it; later tiles move up one.
    pub(super) fn duplicate_tile(&mut self, tile: usize) -> Result<Outcome, Error> {
        self.grid_for("duplicate_tile")?;
        self.check_tile("duplicate_tile", tile)?;
        let n = self.doc.tiles().len();
        if n >= MAX_TILES {
            return Err(Error::invalid(format!(
                "duplicate_tile: the tileset is full: {MAX_TILES} tiles"
            )));
        }
        let mut tiles = self.doc.tiles().to_vec();
        tiles.insert(tile + 1, tiles[tile].clone());
        let map: Vec<Option<usize>> = (0..n)
            .map(|i| Some(if i > tile { i + 1 } else { i }))
            .collect();
        self.retile_to("Duplicate tile", tiles, &map, &HashMap::new());
        Ok(Outcome {
            summary: self.note_transaction(format!("Copied tile {tile} to tile {}", tile + 1)),
            data: Some(serde_json::json!({ "tile": tile + 1 })),
            ..Outcome::default()
        })
    }

    /// Moves a tile to another place in the tileset; what every slot shows
    /// stays the same.
    pub(super) fn move_tile(&mut self, from: usize, to: usize) -> Result<Outcome, Error> {
        self.grid_for("move_tile")?;
        self.check_tile("move_tile", from)?;
        self.check_tile("move_tile", to)?;
        if from == to {
            return Ok(Outcome::text(format!("Tile {from} is already there")));
        }
        let n = self.doc.tiles().len();
        let mut order: Vec<usize> = (0..n).collect();
        let t = order.remove(from);
        order.insert(to, t);
        let mut map = vec![None; n];
        for (new, &old) in order.iter().enumerate() {
            map[old] = Some(new);
        }
        let tiles = order
            .iter()
            .map(|&old| self.doc.tiles()[old].clone())
            .collect();
        self.retile_to("Move tile", tiles, &map, &HashMap::new());
        Ok(Outcome::text(
            self.note_transaction(format!("Moved tile {from} to {to}")),
        ))
    }

    /// Sets pixels of a tile itself; every slot showing it follows.
    pub(super) fn tile_pixels(
        &mut self,
        tile: usize,
        points: &[crate::shapes::Point],
        color: u8,
    ) -> Result<Outcome, Error> {
        let g = self.grid_for("tile_pixels")?;
        self.check_tile("tile_pixels", tile)?;
        self.doc.palette().check_index(color)?;
        let (tw, th) = (g.tile_width as i32, g.tile_height as i32);
        let before = self.doc.tiles()[tile].clone();
        let mut pixels = before.to_vec();
        for &(x, y) in points {
            if (0..tw).contains(&x) && (0..th).contains(&y) {
                pixels[(y * tw + x) as usize] = color;
            }
        }
        let after: Tile = pixels.into();
        if after == before {
            return Ok(Outcome::text("tile_pixels: nothing changed"));
        }
        let set = Op::SetTile {
            tile,
            before,
            after,
        };
        set.apply(&mut self.doc);
        let mut redraw = Vec::new();
        for (l, s, r) in self.doc.instances(tile) {
            redraw.extend(self.slot_redraw(l, s, r));
        }
        set.revert(&mut self.doc);
        let n = self.doc.instances(tile).len();
        self.apply("Draw on tile", vec![set, Op::Pixels(redraw)]);
        Ok(Outcome::text(self.note_transaction(match n {
            0 => format!("Drew on tile {tile}; no slot shows it"),
            1 => format!("Drew on tile {tile}; 1 slot shows it"),
            n => format!("Drew on tile {tile}; {n} slots show it"),
        })))
    }

    /// Links duplicate tiles' slots to the first of them, in the right
    /// orientation, and removes the duplicates.
    pub(super) fn merge_duplicate_tiles(&mut self) -> Result<Outcome, Error> {
        let g = self.grid_for("merge_duplicate_tiles")?;
        let mut index = TileIndex::default();
        let mut relink: HashMap<usize, TileRef> = HashMap::new();
        for (i, t) in self.doc.tiles().iter().enumerate() {
            match index.find(&g, t) {
                Some(r) => {
                    relink.insert(i, r);
                }
                None => index.add(&g, i, t),
            }
        }
        if relink.is_empty() {
            return Ok(Outcome::text("No two tiles are the same"));
        }
        let mut next = 0;
        let map: Vec<Option<usize>> = (0..self.doc.tiles().len())
            .map(|i| {
                (!relink.contains_key(&i)).then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
        let turned = relink
            .values()
            .filter(|r| r.orient != Orient::IDENTITY)
            .count();
        let n = relink.len();
        self.retile("Merge duplicate tiles", &map, &relink);
        let mut summary = format!("Merged {n} duplicate tiles");
        if turned > 0 {
            summary.push_str(&format!(" ({turned} were turned or mirrored copies)"));
        }
        summary.push_str(&format!("; {next} tiles left"));
        Ok(Outcome::text(self.note_transaction(summary)))
    }

    /// Removes tiles no slot uses and no terrain set or the random mix
    /// names.
    pub(super) fn remove_unused_tiles(&mut self) -> Result<Outcome, Error> {
        self.grid_for("remove_unused_tiles")?;
        let mut used = vec![false; self.doc.tiles().len()];
        for layer in self.doc.layers() {
            for r in layer.slots().iter().flatten() {
                used[r.tile as usize] = true;
            }
        }
        for set in self.doc.terrain_sets() {
            for &t in set.tiles.keys() {
                used[t as usize] = true;
            }
        }
        for &(t, _) in self.doc.tile_mix().map_or(&[][..], |m| &m.tiles.0) {
            used[t] = true;
        }
        let unused = used.iter().filter(|u| !**u).count();
        if unused == 0 {
            return Ok(Outcome::text("Every tile is used"));
        }
        let mut next = 0;
        let map: Vec<Option<usize>> = used
            .iter()
            .map(|&u| {
                u.then(|| {
                    next += 1;
                    next - 1
                })
            })
            .collect();
        self.retile("Remove unused tiles", &map, &HashMap::new());
        Ok(Outcome::text(self.note_transaction(format!(
            "Removed {unused} unused tiles; {next} left"
        ))))
    }

    /// Checks every slot against the tileset: slots showing a tile are
    /// linked to it, linked slots that no longer match are unlinked. No
    /// tile is added.
    pub(super) fn relink_tiles(
        &mut self,
        layer: Option<usize>,
        empty: bool,
    ) -> Result<Outcome, Error> {
        let g = self.grid_for("relink_tiles")?;
        let layers: Vec<usize> = match layer {
            Some(l) => vec![self.layer_or_current(Some(l))?],
            None => (0..self.doc.layers().len()).collect(),
        };
        let index = TileIndex::new(&g, self.doc.tiles().iter().map(|t| &t[..]));
        let (cols, rows) = self.doc.slot_counts();
        let mut changes = Vec::new();
        let (mut linked, mut unlinked) = (0, 0);
        for &l in &layers {
            for slot in 0..(cols * rows) as usize {
                let pixels = self.doc.slot_pixels(l, slot);
                let before = self.doc.layers()[l].slot(slot);
                let after = if !empty && pixels.iter().all(|&p| p == 0) && before.is_none() {
                    None
                } else {
                    index.find(&g, &pixels)
                };
                // A slot still showing its own tile keeps its link, even if
                // another tile shows the same picture.
                if before.is_some() && self.doc.slot_matches(l, slot) {
                    continue;
                }
                if before != after {
                    match after {
                        Some(_) => linked += 1,
                        None => unlinked += 1,
                    }
                    changes.push(SlotChange {
                        layer: l as u16,
                        slot: slot as u32,
                        before,
                        after,
                    });
                }
            }
        }
        if changes.is_empty() {
            return Ok(Outcome::text("Every slot already matches the tileset"));
        }
        self.apply("Relink tiles", vec![Op::Slots(changes)]);
        Ok(Outcome::text(self.note_transaction(format!(
            "Linked {linked} slots to the tileset and unlinked {unlinked} that no longer match"
        ))))
    }

    /// Shifts a tile's pixels (or a free slot's) by (dx, dy), wrapping
    /// round, so its edges can be checked for seams.
    pub(super) fn offset_tile(
        &mut self,
        target: OffsetTarget,
        dx: i32,
        dy: i32,
    ) -> Result<Outcome, Error> {
        let g = self.grid_for("offset_tile")?;
        let (tw, th) = (g.tile_width as i32, g.tile_height as i32);
        let shift = |pixels: &[u8], dx: i32, dy: i32| -> Vec<u8> {
            let mut out = vec![0; pixels.len()];
            for y in 0..th {
                for x in 0..tw {
                    let (nx, ny) = ((x + dx).rem_euclid(tw), (y + dy).rem_euclid(th));
                    out[(ny * tw + nx) as usize] = pixels[(y * tw + x) as usize];
                }
            }
            out
        };
        let (tile, shifted) = match target {
            OffsetTarget::Tile(t) => {
                self.check_tile("offset_tile", t)?;
                let before = self.doc.tiles()[t].clone();
                (t, shift(&before, dx, dy))
            }
            OffsetTarget::Slot { x, y, layer } => {
                let layer = self.layer_or_current(layer)?;
                let slot = self.slot_for("offset_tile", x, y)?;
                let shifted = shift(&self.doc.slot_pixels(layer, slot), dx, dy);
                match self.doc.layers()[layer].slot(slot) {
                    Some(r) => (r.tile as usize, unoriented(&shifted, r.orient, &g)),
                    None => {
                        let b = self.doc.slot_bounds(slot).expect("checked");
                        let w = self.doc.width() as usize;
                        let pixels = self.doc.layers()[layer].pixels();
                        let mut changes = Vec::new();
                        for (i, &after) in shifted.iter().enumerate() {
                            let (sx, sy) = (i % tw as usize, i / tw as usize);
                            let index = (b.y as usize + sy) * w + b.x as usize + sx;
                            if pixels[index] != after {
                                changes.push(PixelChange {
                                    index: index as u32,
                                    layer: layer as u16,
                                    before: pixels[index],
                                    after,
                                });
                            }
                        }
                        self.apply("Offset tile", vec![Op::Pixels(changes)]);
                        return Ok(Outcome::text(self.note_transaction(format!(
                            "Shifted the slot's pixels by ({dx}, {dy}), wrapping round"
                        ))));
                    }
                }
            }
        };
        let before = self.doc.tiles()[tile].clone();
        let after: Tile = shifted.into();
        if before == after {
            return Ok(Outcome::text("offset_tile: nothing changed"));
        }
        let set = Op::SetTile {
            tile,
            before,
            after,
        };
        set.apply(&mut self.doc);
        let mut redraw = Vec::new();
        for (l, s, r) in self.doc.instances(tile) {
            redraw.extend(self.slot_redraw(l, s, r));
        }
        set.revert(&mut self.doc);
        let n = self.doc.instances(tile).len();
        self.apply("Offset tile", vec![set, Op::Pixels(redraw)]);
        Ok(Outcome::text(self.note_transaction(format!(
            "Shifted tile {tile} by ({dx}, {dy}), wrapping round; {n} slots show it"
        ))))
    }

    /// Pictures of one tile (repeated `repeat` times each way) or of the
    /// whole tileset.
    pub(super) fn view_tiles(
        &self,
        tile: Option<usize>,
        repeat: u32,
        columns: Option<u32>,
        zoom: Option<u32>,
    ) -> Result<Outcome, Error> {
        let g = self.grid_for("view_tiles")?;
        let (tw, th) = (g.tile_width, g.tile_height);
        let tiles = self.doc.tiles();
        let (pixels, w, h, what) = match tile {
            Some(t) => {
                self.check_tile("view_tiles", t)?;
                let (w, h) = (tw * repeat, th * repeat);
                let mut out = vec![0; (w * h) as usize];
                for y in 0..h {
                    for x in 0..w {
                        out[(y * w + x) as usize] = tiles[t][((y % th) * tw + x % tw) as usize];
                    }
                }
                let what = if repeat > 1 {
                    format!("tile {t} repeated {repeat}x{repeat}")
                } else {
                    format!("tile {t}")
                };
                (out, w, h, what)
            }
            None => {
                if tiles.is_empty() {
                    return Err(Error::state("view_tiles: the tileset is empty"));
                }
                let cols = columns.unwrap_or(8).min(tiles.len() as u32).max(1);
                let rows = (tiles.len() as u32).div_ceil(cols);
                let (w, h) = (cols * tw, rows * th);
                let mut out = vec![0; (w * h) as usize];
                for (i, t) in tiles.iter().enumerate() {
                    let (ox, oy) = (i as u32 % cols * tw, i as u32 / cols * th);
                    for y in 0..th {
                        for x in 0..tw {
                            out[((oy + y) * w + ox + x) as usize] = t[(y * tw + x) as usize];
                        }
                    }
                }
                (
                    out,
                    w,
                    h,
                    format!("the tileset, {} tiles, {cols} across", tiles.len()),
                )
            }
        };
        let doc = Document::from_parts(
            w,
            h,
            self.doc.palette().clone(),
            vec![Layer::from_parts(LayerProps::named("Tiles"), pixels)],
            0,
        )?;
        let zoom = zoom.unwrap_or_else(|| RenderOptions::auto_zoom(w, h, super::AUTO_VIEW_FIT));
        let image = render::render(
            &doc,
            &RenderOptions {
                zoom,
                region: None,
                grid: false,
                backdrop: Backdrop::Checkerboard,
                reference: false,
            },
        )?;
        Ok(Outcome {
            summary: format!(
                "View of {what} at zoom {zoom}: {}x{} image",
                image.width, image.height
            ),
            image: Some(image),
            ..Outcome::default()
        })
    }

    /// The tile facts for `info`.
    pub(super) fn tiles_json(&self) -> serde_json::Value {
        let d = &self.doc;
        let Some(g) = d.grid() else {
            return serde_json::Value::Null;
        };
        let (cols, rows) = d.slot_counts();
        let mut uses = vec![0usize; d.tiles().len()];
        for layer in d.layers() {
            for r in layer.slots().iter().flatten() {
                uses[r.tile as usize] += 1;
            }
        }
        json!({
            "tile_width": g.tile_width,
            "tile_height": g.tile_height,
            "columns": cols,
            "rows": rows,
            "tiles": d.tiles().len(),
            "uses": uses,
            "mode": self.tile_mode.name(),
            "mix": d.tile_mix().map(RandomMix::json),
        })
    }

    /// The slot under (x, y) on a layer, for `pick`.
    pub(super) fn slot_json(&self, layer: usize, x: i32, y: i32) -> Option<serde_json::Value> {
        let slot = self.doc.slot_at(x, y)?;
        let (cols, _) = self.doc.slot_counts();
        let b = self.doc.slot_bounds(slot)?;
        let link = self.doc.layers()[layer].slot(slot);
        Some(json!({
            "slot": slot,
            "column": slot as u32 % cols,
            "row": slot as u32 / cols,
            "x_in_tile": x - b.x,
            "y_in_tile": y - b.y,
            "tile": link.map(|r| r.tile),
            "turns": link.map(|r| r.orient.turns()),
            "mirrored": link.map(|r| r.orient.mirrored()),
        }))
    }

    /// After a step's edits: edits to linked slots reach their tile and
    /// every other slot linked to it (or, by the tile mode, give the slot a
    /// tile of its own). With `unlink_changed`, a linked slot whose pixels
    /// changed is unlinked instead. Makes the changes and returns them.
    pub(super) fn follow_tiles(&mut self, ops: &[Op]) -> Vec<Op> {
        let Some(g) = self.doc.grid() else {
            return Vec::new();
        };
        let w = self.doc.width();
        let (tw, th) = (g.tile_width, g.tile_height);
        // Changed pixels in linked slots, by layer and slot.
        let mut touched: BTreeMap<(usize, usize), Vec<u32>> = BTreeMap::new();
        for op in ops {
            let Op::Pixels(changes) = op else { continue };
            for c in changes {
                let layer = c.layer as usize;
                if layer >= self.doc.layers().len() {
                    continue;
                }
                let slot = g.slot_at(c.index % w, c.index / w, w);
                if self.doc.layers()[layer].slot(slot).is_some() {
                    touched.entry((layer, slot)).or_default().push(c.index);
                }
            }
        }
        touched.retain(|&(l, s), _| !self.doc.slot_matches(l, s));
        if touched.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut slot_changes = Vec::new();
        let mut writes: BTreeMap<(usize, u32), u8> = BTreeMap::new();
        let mut count = self.doc.tiles().len();
        let uses = |doc: &Document, tile: usize| doc.instances(tile).len();
        for ((layer, slot), indices) in touched {
            let r = self.doc.layers()[layer].slot(slot).expect("linked");
            if self.unlink_changed {
                slot_changes.push(SlotChange {
                    layer: layer as u16,
                    slot: slot as u32,
                    before: Some(r),
                    after: None,
                });
                continue;
            }
            let split = match self.tile_mode {
                TileMode::All => false,
                TileMode::New => true,
                TileMode::Auto => uses(&self.doc, r.tile as usize) > 1,
            };
            if split && count < MAX_TILES {
                let pixels = unoriented(&self.doc.slot_pixels(layer, slot), r.orient, &g);
                out.push(Op::PushTile(pixels.into()));
                slot_changes.push(SlotChange {
                    layer: layer as u16,
                    slot: slot as u32,
                    before: Some(r),
                    after: Some(TileRef::new(count, r.orient)),
                });
                count += 1;
                continue;
            }
            let b = self.doc.slot_bounds(slot).expect("tiled");
            let pixels = self.doc.layers()[layer].pixels();
            for i in indices {
                let (lx, ly) = (i % w - b.x as u32, i / w - b.y as u32);
                let (tx, ty) = r.orient.to_tile(lx, ly, tw, th);
                writes.insert((r.tile as usize, ty * tw + tx), pixels[i as usize]);
            }
        }
        for op in &out {
            op.apply(&mut self.doc);
        }
        if !slot_changes.is_empty() {
            let op = Op::Slots(slot_changes);
            op.apply(&mut self.doc);
            out.push(op);
        }
        let tile_changes: Vec<TilePixelChange> = writes
            .iter()
            .filter_map(|(&(tile, index), &after)| {
                let before = self.doc.tiles()[tile][index as usize];
                (before != after).then_some(TilePixelChange {
                    tile: tile as u16,
                    index,
                    before,
                    after,
                })
            })
            .collect();
        if tile_changes.is_empty() {
            return out;
        }
        let op = Op::TilePixels(tile_changes.clone());
        op.apply(&mut self.doc);
        out.push(op);
        // Every slot showing a changed tile follows it.
        let mut by_tile: BTreeMap<usize, Vec<&TilePixelChange>> = BTreeMap::new();
        for c in &tile_changes {
            by_tile.entry(c.tile as usize).or_default().push(c);
        }
        let mut pixels = Vec::new();
        for (tile, changes) in by_tile {
            for (l, s, r) in self.doc.instances(tile) {
                let layer = self.doc.layers()[l].pixels();
                for c in &changes {
                    let index = self
                        .doc
                        .tile_pixel_on_canvas(s, r, c.index % tw, c.index / tw);
                    if layer[index] != c.after {
                        pixels.push(PixelChange {
                            index: index as u32,
                            layer: l as u16,
                            before: layer[index],
                            after: c.after,
                        });
                    }
                }
            }
        }
        if !pixels.is_empty() {
            let op = Op::Pixels(pixels);
            op.apply(&mut self.doc);
            out.push(op);
        }
        out
    }

    /// While drawing by hand on a linked slot: copies the pixels at
    /// `indices` of the live layer to every other slot showing the same
    /// tile, so they follow as the stroke goes. Returns where they changed.
    pub(super) fn mirror_live(&mut self, indices: impl IntoIterator<Item = u32>) -> Vec<Bounds> {
        let Some(g) = self.doc.grid() else {
            return Vec::new();
        };
        if self.tile_mode == TileMode::New || !self.doc.has_links() {
            return Vec::new();
        }
        let Some(live) = self.live.as_mut() else {
            return Vec::new();
        };
        let layer = live.layer;
        let w = self.doc.width();
        let (tw, th) = (g.tile_width, g.tile_height);
        let mut instances: HashMap<usize, Vec<(usize, usize, TileRef)>> = HashMap::new();
        let mut damage = super::Damage::default();
        let mut writes = Vec::new();
        for i in indices {
            let slot = g.slot_at(i % w, i / w, w);
            let Some(r) = self.doc.layers()[layer].slot(slot) else {
                continue;
            };
            let list = instances
                .entry(r.tile as usize)
                .or_insert_with(|| self.doc.instances(r.tile as usize));
            if self.tile_mode == TileMode::Auto && list.len() > 1 {
                continue;
            }
            let b = self.doc.slot_bounds(slot).expect("tiled");
            let (tx, ty) = r
                .orient
                .to_tile(i % w - b.x as u32, i / w - b.y as u32, tw, th);
            let value = self.doc.layers()[layer].pixels()[i as usize];
            for &(l, s, r2) in list.iter() {
                if (l, s) == (layer, slot) {
                    continue;
                }
                writes.push((l, self.doc.tile_pixel_on_canvas(s, r2, tx, ty), value));
            }
        }
        let touched = live.touched_on_layer();
        for (l, index, value) in writes {
            // A pixel the stroke itself has drawn on keeps the stroke's ink.
            if l == layer && touched.contains(&(index as u32)) {
                continue;
            }
            let pixels = self.doc.layer_mut(l).pixels_mut();
            if pixels[index] != value {
                live.mirrored
                    .entry((l as u16, index as u32))
                    .or_insert(pixels[index]);
                pixels[index] = value;
                damage.add(index as i32 % w as i32, index as i32 / w as i32);
            }
        }
        damage.rects()
    }

    /// Whole-layer flips and turns on a tiled layer move and turn its
    /// slots' links with the pixels. Returns the link changes, or `None`
    /// when the turn does not keep slots whole.
    pub(super) fn turned_links(&self, layer: usize, turn: Orient) -> Option<Vec<SlotChange>> {
        let g = self.doc.grid()?;
        let l = &self.doc.layers()[layer];
        if !l.has_links() {
            return Some(Vec::new());
        }
        let (cols, rows) = self.doc.slot_counts();
        if turn.turns() % 2 == 1 && (cols != rows || !g.square()) {
            return None;
        }
        let mut after = vec![None; l.slots().len()];
        for (slot, link) in l.slots().iter().enumerate() {
            let Some(r) = link else { continue };
            let (c, row) = (slot as u32 % cols, slot as u32 / cols);
            let (nc, nr) = turn.to_slot(c, row, cols, rows);
            after[(nr * cols + nc) as usize] =
                Some(TileRef::new(r.tile as usize, r.orient.then(turn)));
        }
        Some(
            (0..after.len())
                .filter(|&s| l.slot(s) != after[s])
                .map(|s| SlotChange {
                    layer: layer as u16,
                    slot: s as u32,
                    before: l.slot(s),
                    after: after[s],
                })
                .collect(),
        )
    }
}

/// What `offset_tile` shifts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffsetTarget {
    Tile(usize),
    Slot {
        x: i32,
        y: i32,
        layer: Option<usize>,
    },
}

impl Live {
    /// The pixels of the live layer this edit has drawn on.
    fn touched_on_layer(&self) -> BTreeSet<u32> {
        match &self.kind {
            super::LiveKind::Stroke { touched, .. } => touched.keys().copied().collect(),
            super::LiveKind::Preview { changed, .. } => changed.iter().map(|&(i, _)| i).collect(),
            _ => BTreeSet::new(),
        }
    }
}

/// A seed from the clock, for painting without one: different each time,
/// and said in the result so it can be repeated.
fn fresh_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    Rng::new(nanos).next_u64() % MAX_SEED
}

/// Seeds are whole numbers up to this, so they fit any JSON reader.
pub(crate) const MAX_SEED: u64 = 1 << 32;

/// How `resize_tiles` turns one tile's pixels into the new size.
struct Fit {
    from: (usize, usize),
    to: (usize, usize),
    scale: bool,
    /// Where the old pixels' corner lands, when not scaling.
    offset: (i64, i64),
}

impl Fit {
    fn new(old: Grid, new: Grid, scale: bool, anchor: usize) -> Self {
        let place = |old: u32, new: u32, at: usize| -> i64 {
            let room = new as i64 - old as i64;
            match at {
                0 => 0,
                1 => room.div_euclid(2),
                _ => room,
            }
        };
        Self {
            from: (old.tile_width as usize, old.tile_height as usize),
            to: (new.tile_width as usize, new.tile_height as usize),
            scale,
            offset: (
                place(old.tile_width, new.tile_width, anchor % 3),
                place(old.tile_height, new.tile_height, anchor / 3),
            ),
        }
    }

    /// `pixels`, `from` in size, at the new size: each new pixel takes the
    /// old pixel under its centre, or the old pixels are placed by the
    /// anchor, colour 0 round them.
    fn apply(&self, pixels: &[u8]) -> Vec<u8> {
        let ((ow, oh), (nw, nh)) = (self.from, self.to);
        let mut out = vec![0; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let source = if self.scale {
                    Some(((2 * x + 1) * ow / (2 * nw), (2 * y + 1) * oh / (2 * nh)))
                } else {
                    let (sx, sy) = (x as i64 - self.offset.0, y as i64 - self.offset.1);
                    ((0..ow as i64).contains(&sx) && (0..oh as i64).contains(&sy))
                        .then_some((sx as usize, sy as usize))
                };
                if let Some((sx, sy)) = source {
                    out[y * nw + x] = pixels[sy * ow + sx];
                }
            }
        }
        out
    }
}

/// A mix in words: "Tile mix: 0:3, 1, turned and mirrored at random".
fn describe_mix(label: &str, mix: &RandomMix) -> String {
    let how = match (mix.turn, mix.mirror) {
        (true, true) => ", turned and mirrored at random",
        (true, false) => ", turned at random",
        (false, true) => ", mirrored at random",
        (false, false) => "",
    };
    format!("{label}: {}{how}", mix.tiles.text())
}
