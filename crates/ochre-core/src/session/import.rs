//! Importing pictures as tiles: a picture or mock-up as a tiled
//! document with every different tile found once and repeats, turned and
//! mirrored copies linked to it; an animated GIF as the frames of a new
//! animation; and a tileset picture into the current tileset.

use std::path::Path;

use super::{Outcome, Session};
use crate::animation::{self, Animation};
use crate::document::{Layer, LayerProps};
use crate::file;
use crate::history::{History, Op};
use crate::render::Image;
use crate::tiles::{Grid, MAX_TILES, TileIndex};
use crate::{Document, Error, MAX_SIDE, Palette};

/// Where an import's colours come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Colors {
    /// The picture's own colours become the palette.
    #[default]
    Own,
    /// Each colour becomes the nearest of the current palette.
    Current,
}

impl Colors {
    pub const NAMES: &'static [&'static str] = &["own", "current"];

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "own" => Some(Self::Own),
            "current" => Some(Self::Current),
            _ => None,
        }
    }
}

fn read(path: &str) -> Result<Vec<u8>, Error> {
    std::fs::read(path).map_err(|e| Error::Io(format!("could not read {path}: {e}")))
}

/// The pictures' pixels as indices, with the palette they index and a note
/// on any colours that had to change.
fn index(
    what: &str,
    path: &str,
    pictures: &[&[u8]],
    colors: Colors,
    current: &Palette,
) -> Result<(Palette, Vec<Vec<u8>>, String), Error> {
    match colors {
        Colors::Own => {
            let (palette, pixels) = file::own_palette(pictures)
                .map_err(|e| Error::invalid(format!("{what}: {path} {e}")))?;
            Ok((palette, pixels, String::new()))
        }
        Colors::Current => {
            let (pixels, changed) = file::matched_to(current, pictures);
            let note = match changed {
                0 => "; every colour was in the palette".to_owned(),
                1 => "; 1 colour was not in the palette and took the nearest".to_owned(),
                n => format!("; {n} colours were not in the palette and took the nearest"),
            };
            Ok((current.clone(), pixels, note))
        }
    }
}

impl Session {
    /// Replaces the document with `doc`, as opening a file does.
    fn start_over(&mut self, doc: Document, path: &str) {
        self.doc = doc;
        self.history = History::default();
        self.path = None;
        self.untitled = Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());
        self.unsaved = false;
    }

    fn no_transaction(&self, what: &str) -> Result<(), Error> {
        match self.history.open_transaction() {
            Some(name) => Err(Error::state(format!(
                "{what}: cannot replace the document while transaction \"{name}\" is open"
            ))),
            None => Ok(()),
        }
    }

    /// A picture as a new tiled document: padded with colour 0 to a whole
    /// number of tiles, then every slot with anything in it linked to the
    /// tileset, each different picture becoming one tile.
    pub(super) fn import_tiles(
        &mut self,
        path: &str,
        (tw, th): (u32, u32),
        colors: Colors,
        empty: bool,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "import_tiles";
        self.no_transaction(WHAT)?;
        let image = file::decode_rgba(&read(path)?, MAX_SIDE, "a canvas")
            .map_err(|e| Error::invalid(format!("{WHAT}: {path} {e}")))?;
        let (width, height) = (
            image.width.div_ceil(tw) * tw,
            image.height.div_ceil(th) * th,
        );
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(Error::invalid(format!(
                "{WHAT}: {path} would be {width}x{height} in whole tiles; a canvas is at most {MAX_SIDE} a side"
            )));
        }
        let padded = pad(&image, width, height);
        let (palette, mut pixels, note) =
            index(WHAT, path, &[&padded.rgba], colors, self.doc.palette())?;
        let grid = Grid::new(tw, th, width, height)?;
        let layer = Layer::from_parts(LayerProps::named("Layer 1"), pixels.remove(0));
        let mut doc = Document::from_parts(width, height, palette, vec![layer], 0)?;
        let mut canvas = doc.canvas();
        canvas.grid = Some(grid);
        doc.set_canvas(&canvas);
        self.start_over(doc, path);

        let slots: Vec<usize> = (0..(grid.columns(width) * grid.rows(height)) as usize)
            .filter(|&s| empty || self.doc.slot_pixels(0, s).iter().any(|&p| p != 0))
            .collect();
        let linked = if slots.is_empty() {
            "no slot has anything in it".to_owned()
        } else {
            self.link_slots(0, &slots, true, false)?.1
        };
        // The links are part of the picture as imported, not a step to undo.
        self.history = History::default();
        self.unsaved = false;
        let padded_note = if (width, height) != (image.width, image.height) {
            format!(
                ", padded from {}x{} with colour 0",
                image.width, image.height
            )
        } else {
            String::new()
        };
        Ok(Outcome::text(format!(
            "Imported {path} as {width}x{height} in {tw}x{th} tiles{padded_note}: {linked}; {} colours{note}; undo history cleared",
            self.doc.palette().len()
        )))
    }

    /// An animated GIF as a new document: its frames side by side in
    /// slots the GIF's size, wrapping onto more rows if need be, named as
    /// one animation with the GIF's frame times.
    pub(super) fn import_gif(
        &mut self,
        path: &str,
        name: Option<&str>,
        colors: Colors,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "import_gif";
        self.no_transaction(WHAT)?;
        let (frames, times) = animation::decode_gif(&read(path)?, crate::tiles::MAX_TILE_SIDE)
            .map_err(|e| Error::invalid(format!("{WHAT}: {path} {e}")))?;
        let (fw, fh) = (frames[0].width, frames[0].height);
        let n = frames.len() as u32;
        let across = n.min((MAX_SIDE / fw).max(1));
        let down = n.div_ceil(across);
        let (width, height) = (across * fw, down * fh);
        if height > MAX_SIDE {
            return Err(Error::invalid(format!(
                "{WHAT}: {path} has {n} frames of {fw}x{fh}, too many for one canvas"
            )));
        }
        let pictures: Vec<&[u8]> = frames.iter().map(|f| &f.rgba[..]).collect();
        let (palette, pixels, note) = index(WHAT, path, &pictures, colors, self.doc.palette())?;
        let mut layer = vec![0u8; (width * height) as usize];
        for (k, frame) in pixels.iter().enumerate() {
            let (ox, oy) = ((k as u32 % across) * fw, (k as u32 / across) * fh);
            for y in 0..fh {
                let dst = ((oy + y) * width + ox) as usize;
                let src = (y * fw) as usize;
                layer[dst..dst + fw as usize].copy_from_slice(&frame[src..src + fw as usize]);
            }
        }
        let mut doc = Document::from_parts(
            width,
            height,
            palette,
            vec![Layer::from_parts(LayerProps::named("Layer 1"), layer)],
            0,
        )?;
        let grid = Grid::new(fw, fh, width, height)?;
        let mut canvas = doc.canvas();
        canvas.grid = Some(grid);
        let stem = Path::new(path)
            .file_stem()
            .map_or("Animation".into(), |s| s.to_string_lossy().into_owned());
        let name = name.map_or(stem, str::to_owned);
        animation::check_name(&name)?;
        canvas.animations = vec![Animation {
            times,
            ..Animation::new(&name, 0, frames.len(), 0)
        }];
        doc.set_canvas(&canvas);
        self.start_over(doc, path);
        let a = &self.doc.animations()[0];
        Ok(Outcome::text(format!(
            "Imported {path}: {n} frames of {fw}x{fh} as animation \"{name}\", one round {} ms; {} colours{note}; undo history cleared",
            a.round_ms(),
            self.doc.palette().len()
        )))
    }

    /// A picture of tiles added to the current tileset: cut into tiles of
    /// the grid's size, colours taken to the nearest of the palette; tiles
    /// of only colour 0 are skipped, and with `reuse` so are tiles the
    /// tileset already has in any orientation. One undo step.
    pub(super) fn import_tileset(&mut self, path: &str, reuse: bool) -> Result<Outcome, Error> {
        const WHAT: &str = "import_tileset";
        let g = self.doc.grid().ok_or_else(|| {
            Error::state(format!(
                "{WHAT}: the document has no tile grid; give one with set_tile_grid"
            ))
        })?;
        let (tw, th) = (g.tile_width, g.tile_height);
        let image = if path.to_ascii_lowercase().ends_with(".ochre") {
            document_tiles(WHAT, path, g)?
        } else {
            file::decode_rgba(&read(path)?, MAX_SIDE, "a tileset picture")
                .map_err(|e| Error::invalid(format!("{WHAT}: {path} {e}")))?
        };
        if !image.width.is_multiple_of(tw) || !image.height.is_multiple_of(th) {
            return Err(Error::invalid(format!(
                "{WHAT}: {path} is {}x{}, not a whole number of {tw}x{th} tiles",
                image.width, image.height
            )));
        }
        let (pixels, note) = {
            let (_, mut p, note) = index(
                WHAT,
                path,
                &[&image.rgba],
                Colors::Current,
                self.doc.palette(),
            )?;
            (p.remove(0), note)
        };
        let mut index = if reuse {
            TileIndex::new(&g, self.doc.tiles().iter().map(|t| &t[..]))
        } else {
            TileIndex::default()
        };
        let (across, down) = (image.width / tw, image.height / th);
        let mut ops = Vec::new();
        let (mut blank, mut known) = (0, 0);
        let mut count = self.doc.tiles().len();
        for row in 0..down {
            for col in 0..across {
                let mut tile = Vec::with_capacity((tw * th) as usize);
                for y in 0..th {
                    let at = ((row * th + y) * image.width + col * tw) as usize;
                    tile.extend_from_slice(&pixels[at..at + tw as usize]);
                }
                if tile.iter().all(|&p| p == 0) {
                    blank += 1;
                    continue;
                }
                if index.find(&g, &tile).is_some() {
                    known += 1;
                    continue;
                }
                if count >= MAX_TILES {
                    return Err(Error::invalid(format!(
                        "{WHAT}: the tileset would pass {MAX_TILES} tiles"
                    )));
                }
                if reuse {
                    index.add(&g, count, &tile);
                }
                ops.push(Op::PushTile(tile.into()));
                count += 1;
            }
        }
        let added = ops.len();
        if added > 0 {
            self.apply("Import tileset", ops);
        }
        let mut summary = format!("Imported {path}: {added} new tiles, now {count} in the tileset");
        if known > 0 {
            summary.push_str(&format!("; {known} already there (in some orientation)"));
        }
        if blank > 0 {
            summary.push_str(&format!("; {blank} empty skipped"));
        }
        summary.push_str(&note);
        Ok(Outcome::text(self.note_transaction(summary)))
    }
}

/// Another document's tileset as one picture, its tiles side by side in
/// that document's colours, for `import_tileset`.
fn document_tiles(what: &str, path: &str, g: Grid) -> Result<Image, Error> {
    let other = file::open(Path::new(path))
        .map_err(|e| Error::invalid(format!("{what}: could not open {path}: {e}")))?;
    let Some(og) = other.grid() else {
        return Err(Error::invalid(format!(
            "{what}: {path} has no tiles (it is not cut into a tile grid)"
        )));
    };
    let (tw, th) = (g.tile_width, g.tile_height);
    if (og.tile_width, og.tile_height) != (tw, th) {
        return Err(Error::invalid(format!(
            "{what}: {path} has {}x{} tiles, and this document {tw}x{th}",
            og.tile_width, og.tile_height
        )));
    }
    let tiles = other.tiles();
    if tiles.is_empty() {
        return Err(Error::invalid(format!(
            "{what}: {path} has no tiles in its tileset"
        )));
    }
    let width = tw * tiles.len() as u32;
    let mut rgba = vec![0u8; (width * th * 4) as usize];
    for (n, tile) in tiles.iter().enumerate() {
        for (i, &p) in tile.iter().enumerate() {
            let (x, y) = (n as u32 * tw + i as u32 % tw, i as u32 / tw);
            let c = other.palette().get(p).unwrap_or(crate::Rgba::TRANSPARENT);
            let at = ((y * width + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }
    Ok(Image {
        width,
        height: th,
        rgba,
    })
}

/// `image` on a `width` by `height` picture, transparent where it is not.
fn pad(image: &Image, width: u32, height: u32) -> Image {
    if (width, height) == (image.width, image.height) {
        return image.clone();
    }
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    let line = (image.width * 4) as usize;
    for y in 0..image.height as usize {
        let dst = y * (width * 4) as usize;
        rgba[dst..dst + line].copy_from_slice(&image.rgba[y * line..(y + 1) * line]);
    }
    Image {
        width,
        height,
        rgba,
    }
}
