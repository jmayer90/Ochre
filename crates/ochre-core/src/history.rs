//! Undo and redo, with transactions that group many edits into one step.
//!
//! A step is an ordered list of operations. Undo reverts them last to
//! first, so any mix of drawing, palette and layer changes in one
//! transaction comes back exactly.

use std::sync::Arc;

use crate::animation::Animation;
use crate::document::{Canvas, Group, Layer, LayerProps, Reference};
use crate::selection::Mask;
use crate::terrain::TerrainSet;
use crate::tiles::{Tile, TileRef};
use crate::{Document, Error, Palette};

/// One pixel's index before and after an edit, on one layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PixelChange {
    pub index: u32,
    pub layer: u16,
    pub before: u8,
    pub after: u8,
}

/// One pixel of a tile, before and after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TilePixelChange {
    pub tile: u16,
    pub index: u32,
    pub before: u8,
    pub after: u8,
}

/// A slot's link on a layer, before and after.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SlotChange {
    pub layer: u16,
    pub slot: u32,
    pub before: Option<TileRef>,
    pub after: Option<TileRef>,
}

/// One reversible change to a document.
#[derive(Clone, Debug)]
pub(crate) enum Op {
    /// Pixels changed, in the order they changed.
    Pixels(Vec<PixelChange>),
    Palette {
        before: Palette,
        after: Palette,
    },
    InsertLayer {
        index: usize,
        layer: Layer,
    },
    RemoveLayer {
        index: usize,
        layer: Layer,
    },
    MoveLayer {
        from: usize,
        to: usize,
    },
    LayerProps {
        index: usize,
        before: LayerProps,
        after: LayerProps,
    },
    /// The canvas resized: its size and every layer's pixels.
    Canvas {
        before: Box<Canvas>,
        after: Box<Canvas>,
    },
    /// The selection changed.
    Selection {
        before: Option<Arc<Mask>>,
        after: Option<Arc<Mask>>,
    },
    /// The current layer, which follows structural changes.
    Select {
        before: usize,
        after: usize,
    },
    /// Every pixel on every layer renumbered through `forward`; `back`
    /// undoes it. Used when palette colours move, so the picture stays.
    Renumber {
        forward: Box<[u8; 256]>,
        back: Box<[u8; 256]>,
    },
    /// The reference picture changed: before, then after.
    Reference(Box<[Option<Reference>; 2]>),
    /// Tile pixels changed, in order.
    TilePixels(Vec<TilePixelChange>),
    /// Slots linked, relinked or unlinked, in order.
    Slots(Vec<SlotChange>),
    /// A tile added at the end of the tileset.
    PushTile(Tile),
    /// A tile's pixels replaced: before, then after.
    SetTile {
        tile: usize,
        before: Tile,
        after: Tile,
    },
    /// The animations changed: before, then after.
    Animations(Box<[Vec<Animation>; 2]>),
    /// The terrain sets changed: before, then after.
    Terrains(Box<[Vec<TerrainSet>; 2]>),
    /// The random stamp's mix, before and after.
    Mix(Box<[Option<crate::tiles::RandomMix>; 2]>),
    /// The groups of layers, before and after.
    Groups(Box<[Vec<Group>; 2]>),
}

impl Op {
    pub fn apply(&self, doc: &mut Document) {
        match self {
            Op::Pixels(changes) => {
                for c in changes {
                    doc.layer_mut(c.layer as usize).pixels_mut()[c.index as usize] = c.after;
                }
            }
            Op::Palette { after, .. } => doc.set_palette(after.clone()),
            Op::InsertLayer { index, layer } => doc.insert_layer(*index, layer.clone()),
            Op::RemoveLayer { index, .. } => {
                doc.remove_layer(*index);
            }
            Op::MoveLayer { from, to } => doc.move_layer(*from, *to),
            Op::LayerProps { index, after, .. } => doc.layer_mut(*index).props = after.clone(),
            Op::Canvas { after, .. } => doc.set_canvas(after),
            Op::Selection { after, .. } => doc.set_selection(after.clone()),
            Op::Select { after, .. } => doc.set_current(*after),
            Op::Renumber { forward, .. } => doc.renumber(forward),
            Op::Reference(r) => doc.set_reference(r[1].clone()),
            Op::TilePixels(changes) => {
                for c in changes {
                    doc.set_tile_pixel(c.tile as usize, c.index as usize, c.after);
                }
            }
            Op::Slots(changes) => {
                for c in changes {
                    doc.set_slot(c.layer as usize, c.slot as usize, c.after);
                }
            }
            Op::PushTile(tile) => doc.push_tile(tile.clone()),
            Op::SetTile { tile, after, .. } => doc.set_tile(*tile, after.clone()),
            Op::Animations(a) => doc.set_animations(a[1].clone()),
            Op::Terrains(t) => doc.set_terrain_sets(t[1].clone()),
            Op::Mix(m) => doc.set_tile_mix(m[1].clone()),
            Op::Groups(g) => doc.set_groups(g[1].clone()),
        }
    }

    pub(crate) fn revert(&self, doc: &mut Document) {
        match self {
            Op::Pixels(changes) => {
                for c in changes.iter().rev() {
                    doc.layer_mut(c.layer as usize).pixels_mut()[c.index as usize] = c.before;
                }
            }
            Op::Palette { before, .. } => doc.set_palette(before.clone()),
            Op::InsertLayer { index, .. } => {
                doc.remove_layer(*index);
            }
            Op::RemoveLayer { index, layer } => doc.insert_layer(*index, layer.clone()),
            Op::MoveLayer { from, to } => doc.move_layer(*to, *from),
            Op::LayerProps { index, before, .. } => {
                doc.layer_mut(*index).props = before.clone();
            }
            Op::Canvas { before, .. } => doc.set_canvas(before),
            Op::Selection { before, .. } => doc.set_selection(before.clone()),
            Op::Select { before, .. } => doc.set_current(*before),
            Op::Renumber { back, .. } => doc.renumber(back),
            Op::Reference(r) => doc.set_reference(r[0].clone()),
            Op::TilePixels(changes) => {
                for c in changes.iter().rev() {
                    doc.set_tile_pixel(c.tile as usize, c.index as usize, c.before);
                }
            }
            Op::Slots(changes) => {
                for c in changes.iter().rev() {
                    doc.set_slot(c.layer as usize, c.slot as usize, c.before);
                }
            }
            Op::PushTile(_) => doc.pop_tile(),
            Op::SetTile { tile, before, .. } => doc.set_tile(*tile, before.clone()),
            Op::Animations(a) => doc.set_animations(a[0].clone()),
            Op::Terrains(t) => doc.set_terrain_sets(t[0].clone()),
            Op::Mix(m) => doc.set_tile_mix(m[0].clone()),
            Op::Groups(g) => doc.set_groups(g[0].clone()),
        }
    }
}

/// One undo step.
#[derive(Clone, Debug, Default)]
pub(crate) struct Step {
    pub label: String,
    pub ops: Vec<Op>,
}

impl Step {
    pub fn new(label: &str, ops: Vec<Op>) -> Self {
        Self {
            label: label.to_owned(),
            ops: ops
                .into_iter()
                .filter(|op| !matches!(op, Op::Pixels(c) if c.is_empty()))
                .collect(),
        }
    }

    fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// The undo and redo stacks, and the transaction being built, if any.
#[derive(Debug, Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    open: Option<Step>,
    commands_in_open: usize,
}

impl History {
    pub fn can_undo(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }

    pub fn can_redo(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }

    pub fn undo_depth(&self) -> usize {
        self.undo.len()
    }

    pub fn redo_depth(&self) -> usize {
        self.redo.len()
    }

    /// The undo steps' names, oldest first.
    pub fn undo_labels(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.undo.iter().map(|s| s.label.as_str())
    }

    /// The redo steps' names, the next one first.
    pub fn redo_labels(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.redo.iter().rev().map(|s| s.label.as_str())
    }

    pub fn open_transaction(&self) -> Option<&str> {
        self.open.as_ref().map(|s| s.label.as_str())
    }

    /// Records a step whose operations are already applied. Returns whether
    /// anything was recorded.
    pub(crate) fn record(&mut self, step: Step) -> bool {
        if step.is_empty() {
            return false;
        }
        self.redo.clear();
        match &mut self.open {
            Some(open) => {
                open.ops.extend(step.ops);
                self.commands_in_open += 1;
            }
            None => self.undo.push(step),
        }
        true
    }

    pub(crate) fn begin(&mut self, label: &str) -> Result<(), Error> {
        if let Some(open) = &self.open {
            return Err(Error::state(format!(
                "transaction \"{}\" is already open; end it first",
                open.label
            )));
        }
        self.open = Some(Step::new(label, Vec::new()));
        self.commands_in_open = 0;
        Ok(())
    }

    /// Closes the open transaction. Returns its label, the number of edits
    /// in it, and whether it became an undo step (an empty one does not).
    pub(crate) fn end(&mut self) -> Result<(String, usize, bool), Error> {
        let step = self
            .open
            .take()
            .ok_or_else(|| Error::state("no transaction is open"))?;
        let label = step.label.clone();
        let kept = !step.is_empty();
        if kept {
            self.undo.push(step);
        }
        Ok((label, self.commands_in_open, kept))
    }

    pub(crate) fn undo(&mut self, doc: &mut Document) -> Result<String, Error> {
        self.refuse_during_transaction("undo")?;
        let step = self
            .undo
            .pop()
            .ok_or_else(|| Error::state("there is nothing to undo"))?;
        for op in step.ops.iter().rev() {
            op.revert(doc);
        }
        let label = step.label.clone();
        self.redo.push(step);
        Ok(label)
    }

    pub(crate) fn redo(&mut self, doc: &mut Document) -> Result<String, Error> {
        self.refuse_during_transaction("redo")?;
        let step = self
            .redo
            .pop()
            .ok_or_else(|| Error::state("there is nothing to redo"))?;
        for op in &step.ops {
            op.apply(doc);
        }
        let label = step.label.clone();
        self.undo.push(step);
        Ok(label)
    }

    fn refuse_during_transaction(&self, what: &str) -> Result<(), Error> {
        match &self.open {
            Some(open) => Err(Error::state(format!(
                "cannot {what} while transaction \"{}\" is open; end it first",
                open.label
            ))),
            None => Ok(()),
        }
    }
}
