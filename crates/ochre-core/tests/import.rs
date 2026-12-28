//! Importing pictures, mock-ups and GIFs as tiles.

use ochre_core::render::encode_png;
use ochre_core::{Error, Image, Orient, Outcome, Session, encode_gif};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ochre-import-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const RED: [u8; 4] = [200, 40, 40, 255];
const BLUE: [u8; 4] = [40, 40, 200, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

/// A picture from rows of letters: r red, b blue, . clear.
fn picture(rows: &[&str]) -> Image {
    let rgba = rows
        .iter()
        .flat_map(|r| r.chars())
        .flat_map(|c| match c {
            'r' => RED,
            'b' => BLUE,
            _ => CLEAR,
        })
        .collect();
    Image {
        width: rows[0].len() as u32,
        height: rows.len() as u32,
        rgba,
    }
}

fn write_png(path: &std::path::Path, image: &Image) {
    std::fs::write(path, encode_png(image).unwrap()).unwrap();
}

#[test]
fn a_mock_up_becomes_unique_tiles_with_turned_and_mirrored_links() {
    let dir = scratch("mockup");
    let path = dir.join("level.png");
    // Four 2x2 tiles and a bit: "rb/.." , mirrored "br/..", turned
    // "r./b." (a quarter turn clockwise of "rb/.." is ".r/.b"... any
    // orientation is found), a repeat, and a 1-pixel-wide leftover.
    write_png(&path, &picture(&["rbbrr.rbb", "....b...."]));
    let mut s = Session::default();
    let out = ok(
        &mut s,
        "import_tiles",
        json!({ "path": path.to_str().unwrap(), "tile_width": 2, "tile_height": 2 }),
    );
    assert!(
        out.summary
            .contains("as 10x2 in 2x2 tiles, padded from 9x2"),
        "{}",
        out.summary
    );
    let d = s.document();
    assert_eq!((d.width(), d.height()), (10, 2));
    // "rb/..", "br/.." (its mirror), "r./b." (a turn), "rb/.." again, and
    // "b./.." (new).
    assert_eq!(d.tiles().len(), 2, "{}", out.summary);
    let links: Vec<_> = (0..5).map(|s| d.layers()[0].slot(s).unwrap()).collect();
    assert_eq!(links[0].orient, Orient::IDENTITY);
    assert_eq!(links[3], links[0]);
    assert_eq!(links[1].tile, links[0].tile);
    assert!(links[1].orient.mirrored());
    assert_eq!(links[2].tile, links[0].tile);
    assert_ne!(links[2].orient, Orient::IDENTITY);
    assert_ne!(links[4].tile, links[0].tile);
    assert_eq!(s.history().undo_depth(), 0, "a fresh document");
    assert!(!s.has_unsaved_changes());
    assert_eq!(s.name(), "level.png");
    assert_eq!(d.palette().len(), 3, "clear, red and blue");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn colours_can_be_matched_to_the_current_palette() {
    let dir = scratch("colours");
    let path = dir.join("odd.png");
    let mut odd = picture(&["rb", "rb"]);
    odd.rgba[0] = 201; // not quite the palette's red
    write_png(&path, &odd);
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({ "width": 8, "height": 8, "palette": ["#00000000", "#c82828", "#2828c8"] }),
    );
    let out = ok(
        &mut s,
        "import_tiles",
        json!({ "path": path.to_str().unwrap(), "tile_width": 2, "tile_height": 2, "colors": "current" }),
    );
    assert!(
        out.summary
            .contains("1 colour was not in the palette and took the nearest"),
        "{}",
        out.summary
    );
    assert_eq!(s.document().pixels(), &[1, 2, 1, 2]);

    // Too many colours for a palette of their own.
    let mut many = Image {
        width: 20,
        height: 20,
        rgba: Vec::new(),
    };
    for i in 0..400u32 {
        many.rgba
            .extend_from_slice(&[(i % 256) as u8, (i / 256) as u8, 7, 255]);
    }
    let path = dir.join("many.png");
    write_png(&path, &many);
    let e = run(
        &mut s,
        "import_tiles",
        json!({ "path": path.to_str().unwrap(), "tile_width": 4, "tile_height": 4 }),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("match them to the current palette"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_animated_gif_becomes_the_frames_of_an_animation() {
    let dir = scratch("gif");
    let path = dir.join("blink.gif");
    let frames = [
        picture(&["r.", ".r"]),
        picture(&[".b", "b."]),
        picture(&["rr", "rr"]),
    ];
    let refs: Vec<&Image> = frames.iter().collect();
    std::fs::write(&path, encode_gif(&refs, &[100, 250, 60]).unwrap()).unwrap();
    let mut s = Session::default();
    let out = ok(
        &mut s,
        "import_gif",
        json!({ "path": path.to_str().unwrap() }),
    );
    assert!(
        out.summary
            .contains("3 frames of 2x2 as animation \"blink\", one round 410 ms"),
        "{}",
        out.summary
    );
    let d = s.document();
    assert_eq!((d.width(), d.height()), (6, 2));
    let a = &d.animations()[0];
    assert_eq!((a.start, a.times.clone()), (0, vec![100, 250, 60]));
    let red = d.get(0, 0).unwrap();
    assert_ne!(red, 0);
    assert_eq!(d.get(1, 0), Some(0));
    assert_eq!(&d.pixels()[4..6], &[red, red], "the third frame, row 0");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tileset_picture_adds_only_new_tiles() {
    let dir = scratch("tileset");
    let path = dir.join("tiles.png");
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({ "width": 4, "height": 2, "tile_width": 2, "tile_height": 2, "palette": ["#00000000", "#c82828", "#2828c8"] }),
    );
    ok(&mut s, "pixels", json!({ "points": [[0, 0]], "color": 1 }));
    ok(&mut s, "add_tile", json!({ "x": 0, "y": 0 }));
    // A mirror of the tile there, a blank, and a new one.
    write_png(&path, &picture(&[".r..bb", "....bb"]));
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "import_tileset",
        json!({ "path": path.to_str().unwrap() }),
    );
    assert_eq!(
        out.summary,
        format!(
            "Imported {}: 1 new tiles, now 2 in the tileset; 1 already there (in some orientation); 1 empty skipped; every colour was in the palette",
            path.to_str().unwrap()
        )
    );
    assert_eq!(
        s.document().tiles()[1].iter().copied().collect::<Vec<_>>(),
        vec![2; 4]
    );
    assert_eq!(s.history().undo_depth(), depth + 1);
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().tiles().len(), 1);

    write_png(&path, &picture(&["rbr", "rbr"]));
    let e = run(
        &mut s,
        "import_tileset",
        json!({ "path": path.to_str().unwrap() }),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("not a whole number of 2x2 tiles"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
