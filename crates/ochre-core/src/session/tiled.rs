//! Exports for Tiled: the tileset as a `.tsx` with its picture,
//! and the layers' slots as a `.tmx` map, each slot's orientation written
//! as Tiled's flip flags. Animations whose frames are all linked slots
//! become Tiled tile animations, and terrain sets Tiled Wang sets.
//! Also the tileset alone as a PNG.
//!
//! The reference is Tiled's own documentation of its TMX and TSX formats:
//! global tile IDs count from the tileset's `firstgid`, 0 is no tile, and
//! the top three bits flip a tile horizontally (bit 31), vertically (bit
//! 30) and across its diagonal (bit 29), the diagonal applied first.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::json;

use super::{Outcome, Session};
use crate::render::{self, Image};
use crate::tiles::{Grid, Orient};
use crate::{Document, Error, Rgba};

/// Tiled's flip flags.
const FLIP_H: u32 = 0x8000_0000;
const FLIP_V: u32 = 0x4000_0000;
const FLIP_D: u32 = 0x2000_0000;
/// Tiles per row of the tileset picture.
const COLUMNS: u32 = 16;
/// The colours Tiled shows terrains in, one per terrain of a set.
const TERRAIN_COLORS: [&str; 16] = [
    "#ff0000", "#00ff00", "#0000ff", "#ff7700", "#00e9ff", "#ff00d8", "#ffff00", "#a000ff",
    "#00ff78", "#ffa8a8", "#b4a3ff", "#ff0078", "#7bff00", "#004cff", "#c08000", "#808080",
];

/// Where Tiled shows pixel (x, y) of a `w` by `h` tile with `flags`: the
/// diagonal flip (swapping x and y) first, then horizontal, then vertical.
fn tiled_place(flags: u32, x: u32, y: u32, w: u32, h: u32) -> (u32, u32) {
    let (mut x, mut y, mut w, mut h) = (x, y, w, h);
    if flags & FLIP_D != 0 {
        (x, y) = (y, x);
        (w, h) = (h, w);
    }
    if flags & FLIP_H != 0 {
        x = w - 1 - x;
    }
    if flags & FLIP_V != 0 {
        y = h - 1 - y;
    }
    (x, y)
}

/// The flip flags that show a tile as `orient` does.
pub(crate) fn tiled_flags(orient: Orient) -> u32 {
    const N: u32 = 3;
    (0..8u32)
        .map(|f| f << 29)
        .find(|&flags| {
            (0..N * N).all(|i| {
                let (x, y) = (i % N, i / N);
                tiled_place(flags, x, y, N, N) == orient.to_slot(x, y, N, N)
            })
        })
        .expect("every orientation is some flip")
}

/// Text made safe inside an XML attribute.
fn xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// The most pixels a tileset picture may have: a gigabyte in memory.
const MAX_TILESET_PIXELS: u64 = 1 << 28;

/// The tileset as an RGBA picture, `columns` tiles across, scaled.
fn tileset_image(
    what: &str,
    doc: &Document,
    g: &Grid,
    columns: u32,
    scale: u32,
) -> Result<Image, Error> {
    let tiles = doc.tiles();
    let columns = columns.min(tiles.len() as u32).max(1);
    let rows = (tiles.len() as u32).div_ceil(columns).max(1);
    let (tw, th) = (g.tile_width, g.tile_height);
    let (w, h) = (columns * tw * scale, rows * th * scale);
    if u64::from(w) * u64::from(h) > MAX_TILESET_PIXELS {
        let fix = if scale > 1 {
            "use a smaller scale"
        } else {
            "the tileset has too many tiles for one picture"
        };
        return Err(Error::invalid(format!(
            "{what}: the picture would be {w}x{h} pixels, too big to write; {fix}"
        )));
    }
    let colors = doc.palette().colors();
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for (i, tile) in tiles.iter().enumerate() {
        let (ox, oy) = (i as u32 % columns * tw, i as u32 / columns * th);
        for y in 0..th * scale {
            for x in 0..tw * scale {
                let p = tile[((y / scale) * tw + x / scale) as usize];
                let c = colors.get(p as usize).copied().unwrap_or(Rgba::TRANSPARENT);
                let at = (((oy * scale + y) * w + ox * scale + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
            }
        }
    }
    Ok(Image {
        width: w,
        height: h,
        rgba,
    })
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    std::fs::write(path, bytes)
        .map_err(|e| Error::Io(format!("could not write {}: {e}", path.display())))
}

/// Just the file name of `path`, for links between files written together
/// into one folder.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Session {
    fn tileset_for(&self, what: &str) -> Result<Grid, Error> {
        let g = self.doc.grid().ok_or_else(|| {
            Error::state(format!(
                "{what}: the document has no tile grid; give one with set_tile_grid"
            ))
        })?;
        if self.doc.tiles().is_empty() {
            return Err(Error::state(format!(
                "{what}: the tileset is empty; add tiles with add_tile or add_tiles"
            )));
        }
        Ok(g)
    }

    pub(super) fn export_tileset(
        &self,
        path: &str,
        columns: Option<u32>,
        scale: u32,
    ) -> Result<Outcome, Error> {
        const WHAT: &str = "export_tileset";
        let g = self.tileset_for(WHAT)?;
        let image = tileset_image(WHAT, &self.doc, &g, columns.unwrap_or(COLUMNS), scale)?;
        let bytes = render::encode_png(&image)?;
        write(Path::new(path), &bytes)?;
        Ok(Outcome {
            summary: format!(
                "Exported the tileset, {} tiles, as a {}x{} picture at scale {scale} to {path}",
                self.doc.tiles().len(),
                image.width,
                image.height
            ),
            data: Some(json!({ "path": path, "bytes": bytes.len() })),
            ..Outcome::default()
        })
    }

    /// The tileset as `.tsx` (with its picture beside it), and unless
    /// `path` names a `.tsx`, the map as `.tmx` too.
    pub(super) fn export_tiled(&self, path: &str) -> Result<Outcome, Error> {
        const WHAT: &str = "export_tiled";
        let g = self.tileset_for(WHAT)?;
        let target = Path::new(path);
        let only_tileset = target
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tsx"));
        let tsx = target.with_extension("tsx");
        let stem = target
            .file_stem()
            .map_or("tileset".into(), |s| s.to_string_lossy().into_owned());
        let picture = target.with_file_name(format!("{stem}-tileset.png"));
        let doc = &self.doc;
        let tiles = doc.tiles();
        let columns = COLUMNS.min(tiles.len() as u32);
        let image = tileset_image(WHAT, doc, &g, columns, 1)?;
        let (tw, th) = (g.tile_width, g.tile_height);

        // Animations whose frames are all linked, unturned, on one layer.
        let mut animated = Vec::new();
        let mut skipped = Vec::new();
        for a in doc.animations() {
            let found = doc.layers().iter().find_map(|l| {
                let refs: Option<Vec<_>> = a.slots().map(|s| l.slot(s)).collect();
                refs.filter(|r| r.iter().all(|t| t.orient == Orient::IDENTITY))
            });
            match found {
                Some(refs) => animated.push((a, refs)),
                None => skipped.push(a.name.as_str()),
            }
        }
        let mut tsx_text = String::new();
        let _ = writeln!(tsx_text, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
        let _ = writeln!(
            tsx_text,
            r#"<tileset version="1.10" tiledversion="1.10.2" name="{}" tilewidth="{tw}" tileheight="{th}" tilecount="{}" columns="{columns}">"#,
            xml(&stem),
            tiles.len()
        );
        let _ = writeln!(
            tsx_text,
            r#" <image source="{}" width="{}" height="{}"/>"#,
            xml(&file_name(&picture)),
            image.width,
            image.height
        );
        // Tiled's own terrain brush may turn and mirror tiles as Ochre's
        // does, preferring them as drawn.
        if !doc.terrain_sets().is_empty() {
            let rotate = if g.square() { r#" rotate="1""# } else { "" };
            let _ = writeln!(
                tsx_text,
                r#" <transformations hflip="1" vflip="1"{rotate} preferuntransformed="1"/>"#
            );
        }
        // One animation per tile in Tiled: the first animation on a tile
        // wins.
        let mut used = std::collections::HashSet::new();
        let mut wrote = 0;
        for (a, refs) in &animated {
            let first = refs[0].tile;
            if !used.insert(first) {
                skipped.push(a.name.as_str());
                continue;
            }
            let _ = writeln!(tsx_text, r#" <tile id="{first}">"#);
            let _ = writeln!(tsx_text, "  <properties>");
            let _ = writeln!(
                tsx_text,
                r#"   <property name="animation" value="{}"/>"#,
                xml(&a.name)
            );
            let _ = writeln!(tsx_text, "  </properties>");
            let _ = writeln!(tsx_text, "  <animation>");
            // Tiled plays forward only: write the frames in play order.
            for i in a.order() {
                let _ = writeln!(
                    tsx_text,
                    r#"   <frame tileid="{}" duration="{}"/>"#,
                    refs[i].tile,
                    a.duration(i)
                );
            }
            let _ = writeln!(tsx_text, "  </animation>");
            let _ = writeln!(tsx_text, " </tile>");
            wrote += 1;
        }
        // Terrain sets as Wang sets. Tiled has no centre, so a tile that
        // differs from an earlier one only there (a blob's lone island,
        // beside its background) is left out: Tiled could not tell them
        // apart and would mix them.
        let mut left_out = 0;
        if !doc.terrain_sets().is_empty() {
            let _ = writeln!(tsx_text, " <wangsets>");
            for set in doc.terrain_sets() {
                let _ = writeln!(
                    tsx_text,
                    r#"  <wangset name="{}" type="{}" tile="-1">"#,
                    xml(&set.name),
                    set.kind.name()
                );
                for (i, t) in set.terrains.iter().enumerate() {
                    let _ = writeln!(
                        tsx_text,
                        r#"   <wangcolor name="{}" color="{}" tile="-1" probability="1"/>"#,
                        xml(t),
                        TERRAIN_COLORS[i % TERRAIN_COLORS.len()]
                    );
                }
                let mut seen = std::collections::HashSet::new();
                for (tile, wang) in &set.tiles {
                    let eight = &wang[..8];
                    if eight.iter().all(|&v| v == 0) || !seen.insert(eight.to_vec()) {
                        left_out += 1;
                        continue;
                    }
                    let ids: Vec<String> = eight.iter().map(u8::to_string).collect();
                    let _ = writeln!(
                        tsx_text,
                        r#"   <wangtile tileid="{tile}" wangid="{}"/>"#,
                        ids.join(",")
                    );
                }
                let _ = writeln!(tsx_text, "  </wangset>");
            }
            let _ = writeln!(tsx_text, " </wangsets>");
        }
        let _ = writeln!(tsx_text, "</tileset>");

        write(&picture, &render::encode_png(&image)?)?;
        write(&tsx, tsx_text.as_bytes())?;
        let mut written = vec![tsx.display().to_string(), picture.display().to_string()];

        let mut loose = 0;
        if !only_tileset {
            let (cols, rows) = doc.slot_counts();
            let layers = doc.layers();
            let mut tmx = String::new();
            let _ = writeln!(tmx, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
            let _ = writeln!(
                tmx,
                r#"<map version="1.10" tiledversion="1.10.2" orientation="orthogonal" renderorder="right-down" width="{cols}" height="{rows}" tilewidth="{tw}" tileheight="{th}" infinite="0" nextlayerid="{}" nextobjectid="1">"#,
                layers.len() + 1
            );
            let _ = writeln!(
                tmx,
                r#" <tileset firstgid="1" source="{}"/>"#,
                xml(&file_name(&tsx))
            );
            for (i, layer) in layers.iter().enumerate() {
                let mut attrs = format!(
                    r#"id="{}" name="{}" width="{cols}" height="{rows}""#,
                    i + 1,
                    xml(&layer.props.name)
                );
                if !doc.layer_visible(i) {
                    attrs.push_str(r#" visible="0""#);
                }
                let opacity = doc.layer_opacity(i);
                if opacity < 255 {
                    let _ = write!(attrs, r#" opacity="{:.3}""#, opacity as f32 / 255.0);
                }
                let _ = writeln!(tmx, " <layer {attrs}>");
                let _ = writeln!(tmx, r#"  <data encoding="csv">"#);
                for r in 0..rows as usize {
                    let row: Vec<String> = (0..cols as usize)
                        .map(|c| {
                            let s = r * cols as usize + c;
                            match layer.slot(s) {
                                Some(t) => {
                                    ((t.tile as u32 + 1) | tiled_flags(t.orient)).to_string()
                                }
                                None => {
                                    if doc.slot_pixels(i, s).iter().any(|&p| p != 0) {
                                        loose += 1;
                                    }
                                    "0".into()
                                }
                            }
                        })
                        .collect();
                    let comma = if r + 1 < rows as usize { "," } else { "" };
                    let _ = writeln!(tmx, "{}{comma}", row.join(","));
                }
                let _ = writeln!(tmx, "  </data>");
                let _ = writeln!(tmx, " </layer>");
            }
            let _ = writeln!(tmx, "</map>");
            let tmx_path = target.with_extension("tmx");
            write(&tmx_path, tmx.as_bytes())?;
            written.insert(0, tmx_path.display().to_string());
        }

        let mut summary = format!(
            "Exported for Tiled: {} ({} tiles",
            written.join(", "),
            tiles.len()
        );
        if wrote > 0 {
            let _ = write!(summary, ", {wrote} animated");
        }
        match doc.terrain_sets().len() {
            0 => {}
            1 => summary.push_str(", 1 terrain set"),
            n => {
                let _ = write!(summary, ", {n} terrain sets");
            }
        }
        summary.push(')');
        if loose > 0 {
            let _ = write!(
                summary,
                "; {loose} slots have pixels but no tile and are empty in the map (add them with add_tiles)"
            );
        }
        if left_out > 0 {
            let (n, differ) = match left_out {
                1 => ("1 terrain tile".to_owned(), "it differs"),
                n => (format!("{n} terrain tiles"), "they differ"),
            };
            let _ = write!(
                summary,
                "; {n} left out of Tiled's terrain sets: {differ} from another only in the centre, which Tiled has no place for"
            );
        }
        if !skipped.is_empty() {
            let _ = write!(
                summary,
                "; not written as Tiled animations (frames must all be unturned tiles on one layer, one animation per first tile): {}",
                skipped.join(", ")
            );
        }
        Ok(Outcome {
            summary,
            data: Some(json!({ "paths": written, "loose_slots": loose })),
            ..Outcome::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientations_become_tiled_flips() {
        assert_eq!(tiled_flags(Orient::IDENTITY), 0);
        assert_eq!(tiled_flags(Orient::new(0, true)), FLIP_H);
        assert_eq!(tiled_flags(Orient::new(2, false)), FLIP_H | FLIP_V);
        // A quarter turn clockwise is Tiled's diagonal and horizontal flip.
        assert_eq!(tiled_flags(Orient::new(1, false)), FLIP_D | FLIP_H);
        assert_eq!(tiled_flags(Orient::new(3, false)), FLIP_D | FLIP_V);
        let all: std::collections::HashSet<u32> = (0..8)
            .map(|i| tiled_flags(Orient::from_index(i).unwrap()))
            .collect();
        assert_eq!(all.len(), 8, "each orientation its own flags");
    }

    #[test]
    fn names_are_escaped() {
        assert_eq!(xml(r#"a<b & "c"'"#), "a&lt;b &amp; &quot;c&quot;&apos;");
    }
}
