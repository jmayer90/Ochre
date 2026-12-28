//! `.ochre` files: a zip holding `document.json`, one indexed PNG per
//! layer, and a flattened `preview.png`
//! ([ADR-0002](../../../docs/decisions/ADR-0002-document-file-format.md)).
//! The format is described field by field in `docs/file-format.md`.

use std::io::Cursor;
use std::path::Path;

use serde_json::{Value, json};

use crate::animation::{Animation, Direction, MAX_ANIMATIONS, MAX_FRAME_MS, MAX_SPEED, check_name};
use crate::document::{Blend, Group, Layer, LayerProps};
use crate::document::{MAX_REFERENCE_SCALE, MAX_REFERENCE_SIDE, Reference};
use crate::render::Image;
use crate::render::{self, Backdrop, RenderOptions};
use crate::symmetry::Symmetry;
use crate::terrain::{self, MAX_TERRAIN_SETS, MAX_TERRAINS, TerrainKind, TerrainSet};
use crate::tiles::{Grid, MAX_TILES, RandomMix, Tile, TileMix, TileRef};
use crate::zip::{ZipArchive, ZipWriter};
use crate::{Document, Error, MAX_COLORS, MAX_SIDE, Palette, Rgba};

/// The newest format version this Ochre reads. It writes this version
/// only when a document needs it (version 2 added groups of layers), and
/// version 1 otherwise, so older Ochres still open what they can.
pub const FORMAT_VERSION: u64 = 2;

const DOCUMENT_JSON: &str = "document.json";
const PREVIEW_PNG: &str = "preview.png";
const REFERENCE_PNG: &str = "reference.png";
const TILESET_PNG: &str = "tileset.png";
/// The most tiles in a row of the tileset picture.
const TILESET_COLUMNS: usize = 16;

/// Saves a document, replacing any file at `path` only once the new file is
/// completely written. Returns the file's size in bytes.
pub fn save(doc: &Document, path: &Path) -> Result<usize, Error> {
    let bytes = to_bytes(doc)?;
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = Path::new(&temp);
    let io = |what: &str, e: std::io::Error| {
        Error::Io(format!("could not {what} {}: {e}", path.display()))
    };
    std::fs::write(temp, &bytes).map_err(|e| io("write", e))?;
    if let Err(e) = std::fs::rename(temp, path) {
        let _ = std::fs::remove_file(temp);
        return Err(io("replace", e));
    }
    Ok(bytes.len())
}

/// Opens an `.ochre` file.
pub fn open(path: &Path) -> Result<Document, Error> {
    let bytes = std::fs::read(path)
        .map_err(|e| Error::Io(format!("could not read {}: {e}", path.display())))?;
    from_bytes(&bytes).map_err(|e| match e {
        Error::Invalid(m) => Error::Invalid(format!("{}: {m}", path.display())),
        other => other,
    })
}

/// A new one-layer document from a PNG file; its colours become the
/// palette.
pub fn import_png(path: &Path) -> Result<Document, Error> {
    let bytes = std::fs::read(path)
        .map_err(|e| Error::Io(format!("could not read {}: {e}", path.display())))?;
    import_png_bytes(&bytes).map_err(|e| Error::Invalid(format!("{} {e}", path.display())))
}

/// A PNG of any kind as 8-bit RGBA, refused if a side is over `max_side`
/// (`what` names what it would become, for the message).
pub(crate) fn decode_rgba(bytes: &[u8], max_side: u32, what: &str) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("is not a readable PNG ({e})"))?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 || width > max_side || height > max_side {
        return Err(format!(
            "is {width}x{height}; {what} is 1 to {max_side} pixels on each side"
        ));
    }
    let size = reader.output_buffer_size().ok_or("is too large to read")?;
    let mut data = vec![0; size];
    let frame = reader
        .next_frame(&mut data)
        .map_err(|e| format!("could not be read ({e})"))?;
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("could not be expanded to colours".into()),
    };
    let line = frame.line_size;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height as usize {
        let row = &data[y * line..y * line + width as usize * channels];
        for px in row.chunks_exact(channels) {
            rgba.extend_from_slice(&match channels {
                1 => [px[0], px[0], px[0], 255],
                2 => [px[0], px[0], px[0], px[1]],
                3 => [px[0], px[1], px[2], 255],
                _ => [px[0], px[1], px[2], px[3]],
            });
        }
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

/// A reference picture from a PNG file.
pub fn read_reference(path: &Path) -> Result<Image, Error> {
    let bytes = std::fs::read(path)
        .map_err(|e| Error::Io(format!("could not read {}: {e}", path.display())))?;
    decode_rgba(&bytes, MAX_REFERENCE_SIDE, "a reference picture")
        .map_err(|e| Error::Invalid(format!("{} {e}", path.display())))
}

/// A new one-layer document from the bytes of a PNG.
///
/// Fully transparent pixels all become colour 0, which is transparent;
/// other colours follow in the order they first appear, reading row by
/// row. Colour 0 is kept transparent even when nothing in the picture is,
/// so the eraser works, unless the picture has exactly 256 opaque colours.
/// A picture with more colours than a palette holds is refused.
pub fn import_png_bytes(bytes: &[u8]) -> Result<Document, String> {
    let image = decode_rgba(bytes, MAX_SIDE, "a canvas")?;
    let (palette, mut pixels) = own_palette(&[&image.rgba])?;
    let props = LayerProps::named("Layer 1");
    Document::from_parts(
        image.width,
        image.height,
        palette,
        vec![Layer::from_parts(props, pixels.remove(0))],
        0,
    )
    .map_err(|e| e.to_string())
}

/// A palette made from the colours of some RGBA pictures, and each
/// picture's pixels as indices into it.
///
/// Fully transparent pixels all become colour 0, which is transparent;
/// other colours follow in the order they first appear, reading row by
/// row and picture by picture. Colour 0 is kept transparent even when
/// nothing is, so the eraser works, unless there are exactly 256 opaque
/// colours. More colours than a palette holds are refused.
pub(crate) fn own_palette(pictures: &[&[u8]]) -> Result<(Palette, Vec<Vec<u8>>), String> {
    let mut seen: std::collections::HashMap<[u8; 4], u16> = std::collections::HashMap::new();
    let mut colors: Vec<Rgba> = Vec::new();
    let mut clear = false;
    let mut found: Vec<Vec<u16>> = Vec::with_capacity(pictures.len());
    for rgba in pictures {
        let mut these = Vec::with_capacity(rgba.len() / 4);
        for &c in rgba.as_chunks::<4>().0 {
            if c[3] == 0 {
                clear = true;
                these.push(u16::MAX);
                continue;
            }
            let next = colors.len() as u16;
            let i = *seen.entry(c).or_insert(next);
            if i == next {
                if colors.len() == MAX_COLORS {
                    return Err(format!(
                        "has more than {MAX_COLORS} colours; Ochre's palette holds at most {MAX_COLORS}, so reduce its colours first, or match them to the current palette"
                    ));
                }
                colors.push(Rgba::new(c[0], c[1], c[2], c[3]));
            }
            these.push(i);
        }
        found.push(these);
    }
    let shift = u16::from(clear || colors.len() < MAX_COLORS);
    if colors.len() + shift as usize > MAX_COLORS {
        return Err(format!(
            "has {MAX_COLORS} colours and transparent pixels; Ochre's palette holds at most {MAX_COLORS} in all"
        ));
    }
    if shift == 1 {
        colors.insert(0, Rgba::TRANSPARENT);
    }
    let pixels = found
        .into_iter()
        .map(|these| {
            these
                .into_iter()
                .map(|i| if i == u16::MAX { 0 } else { (i + shift) as u8 })
                .collect()
        })
        .collect();
    let palette = Palette::new(colors).map_err(|e| e.to_string())?;
    Ok((palette, pixels))
}

/// Pictures' pixels as indices of the nearest colours in `palette`, and
/// how many different colours had no exact match.
pub(crate) fn matched_to(palette: &Palette, pictures: &[&[u8]]) -> (Vec<Vec<u8>>, usize) {
    let mut cache: std::collections::HashMap<[u8; 4], (u8, bool)> =
        std::collections::HashMap::new();
    let pixels = pictures
        .iter()
        .map(|rgba| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .map(|&c| {
                    // Every fully transparent pixel is the same colour.
                    let c = if c[3] == 0 { [0; 4] } else { c };
                    cache.entry(c).or_insert_with(|| palette.nearest(c)).0
                })
                .collect()
        })
        .collect();
    let changed = cache.values().filter(|(_, exact)| !exact).count();
    (pixels, changed)
}

/// A document as the bytes of an `.ochre` file.
pub fn to_bytes(doc: &Document) -> Result<Vec<u8>, Error> {
    let layers: Vec<Value> = doc
        .layers()
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut layer = json!({
                "name": l.props.name,
                "visible": l.props.visible,
                "opacity": l.props.opacity,
                "blend": l.props.blend.name(),
                "image": layer_entry(i),
            });
            if let Some(g) = l.props.group {
                layer["group"] = g.into();
            }
            if l.has_links() {
                layer["slots"] = l
                    .slots()
                    .iter()
                    .map(|s| s.map_or(-1, TileRef::code))
                    .collect();
            }
            layer
        })
        .collect();
    let description = json!({
        "format": "ochre",
        "version": if doc.groups().is_empty() { 1 } else { FORMAT_VERSION },
        "width": doc.width(),
        "height": doc.height(),
        "palette": doc.palette().to_hex_list(),
        "ramps": doc
            .palette()
            .ramps()
            .iter()
            .map(|r| json!([r.start, r.end]))
            .collect::<Vec<_>>(),
        "layers": layers,
        "current_layer": doc.current_layer(),
    });
    let mut description = description;
    if !doc.groups().is_empty() {
        description["groups"] = doc
            .groups()
            .iter()
            .map(|g| {
                json!({
                    "name": g.name,
                    "visible": g.visible,
                    "opacity": g.opacity,
                    "open": g.open,
                })
            })
            .collect();
    }
    if let Some(r) = doc.reference() {
        description["reference"] = json!({
            "image": REFERENCE_PNG,
            "x": r.x,
            "y": r.y,
            "scale": r.scale,
            "opacity": r.opacity,
            "above": r.above,
            "visible": r.visible,
        });
    }
    let symmetry = doc.symmetry();
    if symmetry != Symmetry::default() {
        let mut entry = json!({
            "left_right": symmetry.left_right,
            "top_bottom": symmetry.top_bottom,
            "diagonal": symmetry.diagonal,
            "antidiagonal": symmetry.antidiagonal,
            "per_tile": symmetry.per_tile,
        });
        if let Some((x, y)) = symmetry.centre {
            entry["x"] = json!(x as f64 / 2.0);
            entry["y"] = json!(y as f64 / 2.0);
        }
        description["symmetry"] = entry;
    }
    let tileset = doc.grid().map(|g| tileset_picture(doc, &g));
    if let Some(g) = doc.grid() {
        description["tiles"] = json!({
            "tile_width": g.tile_width,
            "tile_height": g.tile_height,
            "count": doc.tiles().len(),
        });
        if let Some(Some((_, _, columns))) = &tileset {
            description["tiles"]["image"] = json!(TILESET_PNG);
            description["tiles"]["columns"] = json!(columns);
        }
        if !doc.animations().is_empty() {
            let columns = g.columns(doc.width()) as usize;
            description["animations"] = doc
                .animations()
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "column": a.start % columns,
                        "row": a.start / columns,
                        "times": a.times,
                        "speed": a.speed,
                        "direction": a.direction.name(),
                    })
                })
                .collect();
        }
        if !doc.terrain_sets().is_empty() {
            description["terrains"] = doc
                .terrain_sets()
                .iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "kind": t.kind.name(),
                        "terrains": t.terrains,
                        "tiles": t.tiles.iter().map(|(tile, w)| json!({
                            "tile": tile,
                            "wang": w,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
        }
        if let Some(mix) = doc.tile_mix() {
            description["tile_mix"] = mix.json();
        }
    }
    let mut zip = ZipWriter::new();
    let json = serde_json::to_string_pretty(&description).expect("JSON values always print");
    zip.add(DOCUMENT_JSON, json.as_bytes())?;
    for (i, layer) in doc.layers().iter().enumerate() {
        let png = encode_indexed(doc.width(), doc.height(), doc.palette(), layer.pixels())?;
        zip.add(&layer_entry(i), &png)?;
    }
    zip.add(PREVIEW_PNG, &preview_png(doc)?)?;
    if let Some(r) = doc.reference() {
        zip.add(REFERENCE_PNG, &render::encode_png(&r.image)?)?;
    }
    if let Some(Some((pixels, (w, h), _))) = tileset {
        zip.add(TILESET_PNG, &encode_indexed(w, h, doc.palette(), &pixels)?)?;
    }
    zip.finish()
}

/// The tileset in rows of up to 16 tiles: its pixels, size and columns.
/// `None` when it is empty.
#[allow(clippy::type_complexity)]
fn tileset_picture(doc: &Document, g: &Grid) -> Option<(Vec<u8>, (u32, u32), usize)> {
    let tiles = doc.tiles();
    if tiles.is_empty() {
        return None;
    }
    let columns = tiles.len().min(TILESET_COLUMNS);
    let rows = tiles.len().div_ceil(columns);
    let (tw, th) = (g.tile_width as usize, g.tile_height as usize);
    let (w, h) = (columns * tw, rows * th);
    let mut pixels = vec![0; w * h];
    for (i, t) in tiles.iter().enumerate() {
        let (ox, oy) = (i % columns * tw, i / columns * th);
        for y in 0..th {
            pixels[(oy + y) * w + ox..(oy + y) * w + ox + tw]
                .copy_from_slice(&t[y * tw..(y + 1) * tw]);
        }
    }
    Some((pixels, (w as u32, h as u32), columns))
}

/// The grid, tileset and slot links of a saved document. A slot that no
/// longer shows its tile (its layer picture changed outside Ochre) is
/// unlinked; the pixels are what counts.
fn read_tiles(zip: &ZipArchive, d: &Value, doc: &mut Document) -> Result<(), Error> {
    let t = &d["tiles"];
    if !t.is_object() {
        return Ok(());
    }
    let side = |k: &str| {
        t[k].as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| damaged(&format!("\"tiles\" has no {k}")))
    };
    let grid = Grid::new(
        side("tile_width")?,
        side("tile_height")?,
        doc.width(),
        doc.height(),
    )
    .map_err(|e| damaged(&e.to_string()))?;
    let count = t["count"].as_u64().unwrap_or(0) as usize;
    if count > MAX_TILES {
        return Err(damaged(&format!(
            "it has {count} tiles; at most {MAX_TILES}"
        )));
    }
    let mut tiles: Vec<Tile> = Vec::with_capacity(count);
    if count > 0 {
        let entry = t["image"].as_str().unwrap_or(TILESET_PNG);
        let columns = t["columns"].as_u64().unwrap_or(TILESET_COLUMNS as u64) as usize;
        if columns == 0 {
            return Err(damaged("the tileset has 0 columns"));
        }
        let rows = count.div_ceil(columns);
        let (tw, th) = (grid.tile_width as usize, grid.tile_height as usize);
        let png = zip
            .read(entry)?
            .ok_or_else(|| damaged(&format!("the tileset picture {entry} is missing")))?;
        let (w, h) = ((columns * tw) as u32, (rows * th) as u32);
        let pixels = decode_indexed(&png, w, h)
            .map_err(|m| damaged(&format!("the tileset picture {entry} {m}")))?;
        if let Some(&bad) = pixels.iter().find(|&&p| p as usize >= doc.palette().len()) {
            return Err(damaged(&format!(
                "the tileset uses colour {bad}, past the palette"
            )));
        }
        for i in 0..count {
            let (ox, oy) = (i % columns * tw, i / columns * th);
            let mut tile = Vec::with_capacity(tw * th);
            for y in 0..th {
                let from = (oy + y) * w as usize + ox;
                tile.extend_from_slice(&pixels[from..from + tw]);
            }
            tiles.push(tile.into());
        }
    }
    let (cols, rows) = (grid.columns(doc.width()), grid.rows(doc.height()));
    let mut canvas = doc.canvas();
    canvas.grid = Some(grid);
    canvas.tiles = tiles;
    for (i, l) in d["layers"].as_array().into_iter().flatten().enumerate() {
        let Some(codes) = l["slots"].as_array() else {
            continue;
        };
        if codes.len() != (cols * rows) as usize {
            return Err(damaged(&format!(
                "layer {i} has {} slots, but a {cols}x{rows} grid needs {}",
                codes.len(),
                cols * rows
            )));
        }
        let slots: Vec<Option<TileRef>> = codes
            .iter()
            .map(|c| {
                let code = c.as_i64().unwrap_or(-1);
                TileRef::from_code(code)
                    .filter(|r| (r.tile as usize) < count && grid.allows(r.orient))
            })
            .collect();
        if let Some(layer) = canvas.slots.get_mut(i) {
            *layer = slots;
        }
    }
    doc.set_canvas(&canvas);
    // Links whose pixels changed outside Ochre are dropped.
    for l in 0..doc.layers().len() {
        for s in 0..(cols * rows) as usize {
            if !doc.slot_matches(l, s) {
                doc.set_slot(l, s, None);
            }
        }
    }
    Ok(())
}

/// Reads the bytes of an `.ochre` file.
pub fn from_bytes(bytes: &[u8]) -> Result<Document, Error> {
    let zip = ZipArchive::parse(bytes)?;
    let json = zip
        .read(DOCUMENT_JSON)?
        .ok_or_else(|| not_ochre("it has no document.json"))?;
    let d: Value = serde_json::from_slice(&json)
        .map_err(|e| not_ochre(&format!("document.json is not valid JSON ({e})")))?;
    if d["format"] != "ochre" {
        return Err(not_ochre(
            "document.json does not say \"format\": \"ochre\"",
        ));
    }
    let version = d["version"]
        .as_u64()
        .ok_or_else(|| damaged("\"version\" is missing"))?;
    if version > FORMAT_VERSION {
        return Err(Error::invalid(format!(
            "this file was made by a newer Ochre (format {version}); this Ochre reads up to \
             format {FORMAT_VERSION}"
        )));
    }
    let width = number(&d, "width")?;
    let height = number(&d, "height")?;
    let colors = d["palette"]
        .as_array()
        .ok_or_else(|| damaged("\"palette\" is missing"))?
        .iter()
        .map(|c| {
            c.as_str()
                .ok_or_else(|| damaged("a palette colour is not text"))
                .and_then(Rgba::parse_hex)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut palette = Palette::new(colors)?;
    // Ramps that do not fit the palette are left out rather than refused.
    for r in d["ramps"].as_array().into_iter().flatten() {
        let end = |k: usize| r[k].as_u64().and_then(|v| u8::try_from(v).ok());
        if let (Some(start), Some(end)) = (end(0), end(1))
            && start < end
            && palette
                .ramps()
                .iter()
                .all(|o| o.end < start || o.start > end)
        {
            let _ = palette.set_ramp(start, end, true);
        }
    }

    let groups: Vec<Group> = d["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .take(crate::document::MAX_LAYERS)
        .map(|g| Group {
            name: g["name"].as_str().unwrap_or("Group").to_owned(),
            visible: g["visible"].as_bool().unwrap_or(true),
            opacity: g["opacity"].as_u64().map_or(255, |o| o.min(255) as u8),
            open: g["open"].as_bool().unwrap_or(true),
            view: Default::default(),
        })
        .collect();
    let mut layers = Vec::new();
    for (i, l) in d["layers"]
        .as_array()
        .ok_or_else(|| damaged("\"layers\" is missing"))?
        .iter()
        .enumerate()
    {
        let entry = l["image"]
            .as_str()
            .ok_or_else(|| damaged(&format!("layer {i} names no image")))?;
        let png = zip
            .read(entry)?
            .ok_or_else(|| damaged(&format!("layer {i}'s image {entry} is missing")))?;
        let pixels = decode_indexed(&png, width, height)
            .map_err(|m| damaged(&format!("layer {i}'s image {entry} {m}")))?;
        let props = LayerProps {
            name: l["name"].as_str().unwrap_or("Layer").to_owned(),
            visible: l["visible"].as_bool().unwrap_or(true),
            opacity: l["opacity"].as_u64().map_or(Ok(255), |o| {
                u8::try_from(o).map_err(|_| damaged("an opacity is over 255"))
            })?,
            // A blend mode this Ochre does not know shows as normal.
            blend: l["blend"]
                .as_str()
                .and_then(Blend::from_name)
                .unwrap_or_default(),
            // A group the file does not list is left out.
            group: l["group"]
                .as_u64()
                .filter(|&g| (g as usize) < groups.len())
                .map(|g| g as u16),
        };
        layers.push(Layer::from_parts(props, pixels));
    }
    let current = d["current_layer"].as_u64().unwrap_or(0) as usize;
    let mut doc = Document::from_parts(width, height, palette, layers, current)?;
    doc.load_groups(groups);
    doc.set_reference(read_reference_entry(&zip, &d["reference"])?);
    read_tiles(&zip, &d, &mut doc)?;
    doc.set_symmetry(read_symmetry(&d["symmetry"]));
    let animations = read_animations(&d["animations"], &doc);
    doc.set_animations(animations);
    let terrains = read_terrains(&d["terrains"], &doc);
    doc.set_terrain_sets(terrains);
    doc.set_tile_mix(read_tile_mix(&d["tile_mix"], &doc));
    Ok(doc)
}

/// The saved random mix. Like terrain sets, a mix that does not
/// fit the tileset is left out rather than called damage.
fn read_tile_mix(v: &Value, doc: &Document) -> Option<RandomMix> {
    doc.grid()?;
    let tiles = TileMix::parse(v["tiles"].as_str()?, doc.tiles().len()).ok()?;
    Some(RandomMix {
        tiles,
        turn: v["turn"].as_bool().unwrap_or(false),
        mirror: v["mirror"].as_bool().unwrap_or(false),
    })
}

/// The saved terrain sets. Like animations, anything odd is left out
/// rather than called damage: a set with a bad name or kind, a tile the
/// tileset lacks, a terrain number the set lacks.
fn read_terrains(v: &Value, doc: &Document) -> Vec<TerrainSet> {
    if doc.grid().is_none() {
        return Vec::new();
    }
    let mut out: Vec<TerrainSet> = Vec::new();
    for t in v.as_array().into_iter().flatten().take(MAX_TERRAIN_SETS) {
        let (Some(name), Some(kind)) = (
            t["name"].as_str(),
            t["kind"].as_str().and_then(TerrainKind::from_name),
        ) else {
            continue;
        };
        let names: Option<Vec<String>> = t["terrains"]
            .as_array()
            .map(|n| n.iter().map(|n| n.as_str().map(str::to_owned)).collect())
            .unwrap_or(None);
        let Some(names) = names.filter(|n| (1..=MAX_TERRAINS).contains(&n.len())) else {
            continue;
        };
        if terrain::check_name("", name).is_err()
            || names.iter().any(|n| terrain::check_name("", n).is_err())
            || out.iter().any(|o| o.name == name)
        {
            continue;
        }
        let mut tiles = std::collections::BTreeMap::new();
        for entry in t["tiles"].as_array().into_iter().flatten() {
            let Some(tile) = entry["tile"]
                .as_u64()
                .filter(|&n| (n as usize) < doc.tiles().len())
            else {
                continue;
            };
            let wang: Option<Vec<u8>> = entry["wang"]
                .as_array()
                .map(|w| {
                    w.iter()
                        .enumerate()
                        .map(|(i, v)| {
                            v.as_u64()
                                .filter(|&v| v as usize <= names.len())
                                .map(|v| if kind.uses(i) { v as u8 } else { 0 })
                        })
                        .collect()
                })
                .unwrap_or(None);
            if let Some(w) = wang.and_then(|w| <[u8; 9]>::try_from(w).ok()) {
                tiles.insert(tile as u16, w);
            }
        }
        out.push(TerrainSet {
            name: name.to_owned(),
            kind,
            terrains: names,
            tiles,
        });
    }
    out
}

/// The saved animations. One that does not fit the canvas, repeats a name
/// or has odd numbers is left out rather than called damage, since the
/// pixels are all still there.
fn read_animations(v: &Value, doc: &Document) -> Vec<Animation> {
    let Some(g) = doc.grid() else {
        return Vec::new();
    };
    let (columns, rows) = (g.columns(doc.width()) as u64, g.rows(doc.height()) as u64);
    let mut out: Vec<Animation> = Vec::new();
    for a in v.as_array().into_iter().flatten().take(MAX_ANIMATIONS) {
        let Some(name) = a["name"].as_str() else {
            continue;
        };
        let (Some(column), Some(row)) = (a["column"].as_u64(), a["row"].as_u64()) else {
            continue;
        };
        let times: Option<Vec<u32>> = a["times"]
            .as_array()
            .map(|t| {
                t.iter()
                    .map(|n| n.as_u64().filter(|n| (1..=MAX_FRAME_MS as u64).contains(n)))
                    .map(|n| n.map(|n| n as u32))
                    .collect()
            })
            .unwrap_or(None);
        let Some(times) = times.filter(|t| !t.is_empty()) else {
            continue;
        };
        let start = row * columns + column;
        if column >= columns
            || start + times.len() as u64 > columns * rows
            || check_name(name).is_err()
            || out.iter().any(|o| o.name == name)
        {
            continue;
        }
        out.push(Animation {
            name: name.to_owned(),
            start: start as usize,
            times,
            speed: a["speed"]
                .as_u64()
                .filter(|s| (1..=MAX_SPEED as u64).contains(s))
                .unwrap_or(100) as u32,
            direction: a["direction"]
                .as_str()
                .and_then(Direction::from_name)
                .unwrap_or_default(),
        });
    }
    out
}

/// The saved symmetry; anything odd is left out rather than called damage,
/// since it changes no pixels. A centre that does not suit the canvas is
/// ignored when drawing.
fn read_symmetry(v: &Value) -> Symmetry {
    let flag = |name: &str| v[name].as_bool().unwrap_or(false);
    let halves = |name: &str| {
        v[name]
            .as_f64()
            .map(|n| n * 2.0)
            .filter(|n| n.fract() == 0.0 && (0.0..=2.0 * MAX_SIDE as f64).contains(n))
            .map(|n| n as i32)
    };
    Symmetry {
        left_right: flag("left_right"),
        top_bottom: flag("top_bottom"),
        diagonal: flag("diagonal"),
        antidiagonal: flag("antidiagonal"),
        centre: halves("x").zip(halves("y")),
        per_tile: flag("per_tile"),
    }
}

/// The saved reference picture, if any. Odd numbers fall back to the
/// defaults; a missing or unreadable picture is damage.
fn read_reference_entry(zip: &ZipArchive, r: &Value) -> Result<Option<Reference>, Error> {
    if !r.is_object() {
        return Ok(None);
    }
    let entry = r["image"].as_str().unwrap_or(REFERENCE_PNG);
    let png = zip
        .read(entry)?
        .ok_or_else(|| damaged(&format!("the reference picture {entry} is missing")))?;
    let image = decode_rgba(&png, MAX_REFERENCE_SIDE, "a reference picture")
        .map_err(|m| damaged(&format!("the reference picture {entry} {m}")))?;
    let mut reference = Reference::new(image);
    let int = |k: &str| r[k].as_i64().and_then(|v| i32::try_from(v).ok());
    reference.x = int("x").unwrap_or(0);
    reference.y = int("y").unwrap_or(0);
    reference.scale = r["scale"]
        .as_u64()
        .map_or(100, |s| s.clamp(1, MAX_REFERENCE_SCALE as u64) as u32);
    reference.opacity = r["opacity"].as_u64().map_or(128, |o| o.min(255) as u8);
    reference.above = r["above"].as_bool().unwrap_or(false);
    reference.visible = r["visible"].as_bool().unwrap_or(true);
    Ok(Some(reference))
}

/// The visible layers flattened into one picture. When the flattened
/// picture is still made only of palette colours (every visible layer fully
/// opaque, every colour solid or fully transparent) it is an indexed PNG,
/// a quarter of the data of a full-colour one; otherwise RGBA.
fn preview_png(doc: &Document) -> Result<Vec<u8>, Error> {
    // The preview shows the document as saved, whatever is soloed or muted.
    let doc = &*doc.without_view();
    if let Some(flat) = flatten_indexed(doc) {
        return encode_indexed(doc.width(), doc.height(), doc.palette(), &flat);
    }
    let preview = render::render(
        doc,
        &RenderOptions {
            zoom: 1,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        },
    )?;
    render::encode_png(&preview)
}

/// The topmost visible, non-transparent index at each pixel, if the
/// flattened picture can be written in palette indices at all.
fn flatten_indexed(doc: &Document) -> Option<Vec<u8>> {
    let colors = doc.palette().colors();
    if colors.iter().any(|c| c.a != 0 && c.a != 255) {
        return None;
    }
    let shown: Vec<usize> = (0..doc.layers().len())
        .filter(|&i| doc.layer_visible(i) && doc.layer_opacity(i) > 0)
        .collect();
    if shown
        .iter()
        .any(|&i| doc.layer_opacity(i) != 255 || doc.layers()[i].props.blend != Blend::Normal)
    {
        return None;
    }
    let visible: Vec<&Layer> = shown.iter().map(|&i| &doc.layers()[i]).collect();
    let transparent = colors.iter().position(|c| c.a == 0);
    let (bottom, rest) = match visible.split_first() {
        Some(split) => split,
        // Nothing visible: an empty picture, if there is a transparent colour.
        None => return transparent.map(|t| vec![t as u8; doc.pixels().len()]),
    };
    let mut flat = bottom.pixels().to_vec();
    for layer in rest {
        for (f, &p) in flat.iter_mut().zip(layer.pixels()) {
            if colors[p as usize].a != 0 {
                *f = p;
            }
        }
    }
    Some(flat)
}

fn layer_entry(index: usize) -> String {
    format!("layers/{index}.png")
}

fn not_ochre(reason: &str) -> Error {
    Error::invalid(format!("not an Ochre document: {reason}"))
}

fn damaged(reason: &str) -> Error {
    Error::invalid(format!("the document is damaged: {reason}"))
}

fn number(d: &Value, key: &str) -> Result<u32, Error> {
    d[key]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| damaged(&format!("\"{key}\" is missing")))
}

/// An 8-bit indexed PNG carrying the palette, so image viewers show the
/// layer in its real colours.
fn encode_indexed(
    width: u32,
    height: u32,
    palette: &Palette,
    pixels: &[u8],
) -> Result<Vec<u8>, Error> {
    let rgb: Vec<u8> = palette
        .colors()
        .iter()
        .flat_map(|c| [c.r, c.g, c.b])
        .collect();
    let mut alpha: Vec<u8> = palette.colors().iter().map(|c| c.a).collect();
    while alpha.last() == Some(&255) {
        alpha.pop();
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(rgb);
    if !alpha.is_empty() {
        encoder.set_trns(alpha);
    }
    encoder.set_compression(png::Compression::Fast);
    let fail = |e: png::EncodingError| Error::Io(format!("could not encode a layer: {e}"));
    let mut writer = encoder.write_header().map_err(fail)?;
    writer.write_image_data(pixels).map_err(fail)?;
    writer.finish().map_err(fail)?;
    Ok(out)
}

/// The raw palette indices of an 8-bit indexed PNG of the given size.
fn decode_indexed(png_bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("is not a readable PNG ({e})"))?;
    let info = reader.info();
    if (info.width, info.height) != (width, height) {
        return Err(format!(
            "is {}x{}, but the document is {width}x{height}",
            info.width, info.height
        ));
    }
    if info.color_type != png::ColorType::Indexed || info.bit_depth != png::BitDepth::Eight {
        return Err("is not an 8-bit indexed-colour PNG".into());
    }
    let size = reader.output_buffer_size().ok_or("is too large to read")?;
    let mut pixels = vec![0; size];
    let frame = reader
        .next_frame(&mut pixels)
        .map_err(|e| format!("could not be read ({e})"))?;
    pixels.truncate(frame.buffer_size());
    if pixels.len() != width as usize * height as usize {
        return Err("has the wrong amount of pixel data".into());
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn sample() -> Document {
        let mut s = Session::default();
        let run = |s: &mut Session, name: &str, args: Value| {
            s.run(name, args.as_object().unwrap()).unwrap();
        };
        run(
            &mut s,
            "new_document",
            json!({"width": 7, "height": 5, "palette": ["#00000000", "#ff0000", "#00ff0080", "#0000ff"]}),
        );
        run(
            &mut s,
            "rect",
            json!({"x": 0, "y": 0, "width": 7, "height": 5, "color": 1}),
        );
        run(&mut s, "add_layer", json!({"name": "Top"}));
        run(
            &mut s,
            "ellipse",
            json!({"x": 1, "y": 1, "width": 5, "height": 3, "color": 2, "filled": true}),
        );
        run(
            &mut s,
            "set_layer",
            json!({"opacity": 200, "visible": false}),
        );
        run(&mut s, "add_layer", json!({}));
        run(&mut s, "pixels", json!({"points": [[3, 2]], "color": 3}));
        run(&mut s, "select_layer", json!({"layer": 1}));
        s.document().clone()
    }

    #[test]
    fn round_trips_exactly() {
        let doc = sample();
        let back = from_bytes(&to_bytes(&doc).unwrap()).unwrap();
        assert_eq!(back, doc);
    }

    #[test]
    fn same_document_same_bytes() {
        assert_eq!(to_bytes(&sample()).unwrap(), to_bytes(&sample()).unwrap());
    }

    #[test]
    fn inside_is_open_json_and_pngs() {
        let bytes = to_bytes(&sample()).unwrap();
        let zip = ZipArchive::parse(&bytes).unwrap();
        assert_eq!(
            zip.names().collect::<Vec<_>>(),
            [
                "document.json",
                "layers/0.png",
                "layers/1.png",
                "layers/2.png",
                "preview.png"
            ]
        );
        let d: Value =
            serde_json::from_slice(&zip.read("document.json").unwrap().unwrap()).unwrap();
        assert_eq!(d["version"], json!(1));
        assert_eq!(
            d["layers"][1],
            json!({"name": "Top", "visible": false, "opacity": 200, "blend": "normal", "image": "layers/1.png"})
        );
        assert_eq!(d["current_layer"], json!(1));
    }

    #[test]
    fn newer_and_foreign_files_are_refused_clearly() {
        let mut zip = ZipWriter::new();
        zip.add("document.json", br#"{"format": "ochre", "version": 99}"#)
            .unwrap();
        let err = from_bytes(&zip.finish().unwrap()).unwrap_err().to_string();
        assert!(err.contains("newer Ochre (format 99)"), "{err}");

        let mut zip = ZipWriter::new();
        zip.add("readme.txt", b"hi").unwrap();
        let err = from_bytes(&zip.finish().unwrap()).unwrap_err().to_string();
        assert!(err.contains("not an Ochre document"), "{err}");

        let err = from_bytes(b"\x89PNG not a zip").unwrap_err().to_string();
        assert!(err.contains("not a readable zip"), "{err}");
    }

    #[test]
    fn damaged_layers_are_explained() {
        let doc = sample();
        let zip_bytes = to_bytes(&doc).unwrap();
        let zip = ZipArchive::parse(&zip_bytes).unwrap();
        let json = zip.read("document.json").unwrap().unwrap();
        // A document that claims a different size than its layer images.
        let wrong_size = String::from_utf8(json.clone())
            .unwrap()
            .replace("\"width\": 7", "\"width\": 8");
        let mut w = ZipWriter::new();
        w.add("document.json", wrong_size.as_bytes()).unwrap();
        for i in 0..3 {
            let name = format!("layers/{i}.png");
            w.add(&name, &zip.read(&name).unwrap().unwrap()).unwrap();
        }
        let err = from_bytes(&w.finish().unwrap()).unwrap_err().to_string();
        assert!(err.contains("is 7x5, but the document is 8x5"), "{err}");

        // A missing layer image.
        let mut w = ZipWriter::new();
        w.add("document.json", &json).unwrap();
        let err = from_bytes(&w.finish().unwrap()).unwrap_err().to_string();
        assert!(
            err.contains("layer 0's image layers/0.png is missing"),
            "{err}"
        );
    }

    #[test]
    fn ramps_are_saved_and_bad_ones_left_out() {
        let mut doc = sample();
        doc.palette_mut().set_ramp(1, 2, true).unwrap();
        let bytes = to_bytes(&doc).unwrap();
        let back = from_bytes(&bytes).unwrap();
        assert_eq!(back.palette().ramps(), doc.palette().ramps());

        let zip = ZipArchive::parse(&bytes).unwrap();
        let json = String::from_utf8(zip.read("document.json").unwrap().unwrap()).unwrap();
        let ramps = json.find("\"ramps\"").unwrap();
        let line_end = ramps
            + json[ramps..]
                .find(
                    "],
  \"",
                )
                .unwrap()
            + 2;
        for (to, expect) in [("", 0), ("\"ramps\": [[2, 9], [3, 1], [1, 3], [2, 3]],", 1)] {
            let mut edited = json.clone();
            edited.replace_range(ramps..line_end, to);
            let mut w = ZipWriter::new();
            w.add("document.json", edited.as_bytes()).unwrap();
            for i in 0..3 {
                let name = format!("layers/{i}.png");
                w.add(&name, &zip.read(&name).unwrap().unwrap()).unwrap();
            }
            let back = from_bytes(&w.finish().unwrap()).unwrap_or_else(|e| panic!("{e}: {edited}"));
            assert_eq!(back.palette().ramps().len(), expect, "{edited}");
        }
    }

    #[test]
    fn blend_modes_are_saved_and_view_settings_are_not() {
        let mut doc = sample();
        doc.layer_mut(0).props.blend = Blend::Multiply;
        doc.layer_mut(2).view.solo = true;
        doc.layer_mut(1).view.mute = true;
        let bytes = to_bytes(&doc).unwrap();
        let back = from_bytes(&bytes).unwrap();
        assert_eq!(back.layers()[0].props.blend, Blend::Multiply);
        assert_eq!(&*doc.without_view(), &back, "solo and mute are not saved");

        // Without "blend", or with one this Ochre does not know: normal.
        let zip = ZipArchive::parse(&bytes).unwrap();
        let json = String::from_utf8(zip.read("document.json").unwrap().unwrap()).unwrap();
        for (from, to) in [
            ("\"blend\": \"multiply\",", ""),
            ("\"blend\": \"multiply\"", "\"blend\": \"overlay\""),
        ] {
            assert!(json.contains(from), "{json}");
            let mut w = ZipWriter::new();
            w.add("document.json", json.replace(from, to).as_bytes())
                .unwrap();
            for i in 0..3 {
                let name = format!("layers/{i}.png");
                w.add(&name, &zip.read(&name).unwrap().unwrap()).unwrap();
            }
            let back = from_bytes(&w.finish().unwrap()).unwrap();
            assert_eq!(back.layers()[0].props.blend, Blend::Normal);
        }
    }

    #[test]
    fn preview_matches_the_rendered_picture() {
        use crate::render::{Backdrop, RenderOptions};
        let opts = RenderOptions {
            zoom: 1,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        };
        let decode_rgba = |png_bytes: &[u8]| {
            let mut d = png::Decoder::new(Cursor::new(png_bytes));
            d.set_transformations(png::Transformations::EXPAND);
            let mut r = d.read_info().unwrap();
            let mut buf = vec![0; r.output_buffer_size().unwrap()];
            let f = r.next_frame(&mut buf).unwrap();
            buf.truncate(f.buffer_size());
            buf
        };
        // Indexed preview: opaque layers, solid or clear colours.
        let mut s = Session::default();
        let go = |s: &mut Session, name: &str, args: Value| {
            s.run(name, args.as_object().unwrap()).unwrap();
        };
        go(&mut s, "new_document", json!({"width": 6, "height": 4}));
        go(
            &mut s,
            "rect",
            json!({"x": 0, "y": 0, "width": 6, "height": 4, "color": 5, "filled": true}),
        );
        go(&mut s, "add_layer", json!({}));
        go(
            &mut s,
            "ellipse",
            json!({"x": 1, "y": 0, "width": 4, "height": 4, "color": 6, "filled": true}),
        );
        go(&mut s, "add_layer", json!({}));
        go(
            &mut s,
            "line",
            json!({"x0": 0, "y0": 3, "x1": 5, "y1": 0, "color": 1}),
        );
        go(&mut s, "set_layer", json!({"layer": 1, "visible": false}));
        let doc = s.document().clone();
        assert!(flatten_indexed(&doc).is_some());
        let preview = preview_png(&doc).unwrap();
        assert_eq!(
            decode_rgba(&preview),
            render::render(&doc, &opts).unwrap().rgba
        );
        // Full-colour preview once opacity blends colours.
        go(
            &mut s,
            "set_layer",
            json!({"layer": 1, "visible": true, "opacity": 100}),
        );
        let doc = s.document().clone();
        assert!(flatten_indexed(&doc).is_none());
        let preview = preview_png(&doc).unwrap();
        assert_eq!(
            decode_rgba(&preview),
            render::render(&doc, &opts).unwrap().rgba
        );
    }

    #[test]
    fn layer_pngs_carry_the_palette() {
        let doc = sample();
        let png = encode_indexed(
            doc.width(),
            doc.height(),
            doc.palette(),
            doc.layers()[0].pixels(),
        )
        .unwrap();
        let decoder = png::Decoder::new(Cursor::new(&png[..]));
        let reader = decoder.read_info().unwrap();
        let info = reader.info();
        assert_eq!(info.palette.as_deref().unwrap()[3..6], [255, 0, 0]);
        assert_eq!(info.trns.as_deref().unwrap(), [0, 255, 128]);
    }
}
