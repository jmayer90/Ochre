//! Exports for Tiled and the tileset picture.

use ochre_core::{Error, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// A folder of the test's own, deleted with everything in it at the end,
/// also when the test fails.
struct Scratch(std::path::PathBuf);

impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("ochre-tiled-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

/// The width and height a PNG file says it has.
fn png_size(path: &std::path::Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[1..4], b"PNG", "{} is a PNG", path.display());
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (word(16), word(20))
}

/// The CSV rows of the `n`th layer's data in a TMX map.
fn layer_rows(tmx: &str, n: usize) -> Vec<Vec<u32>> {
    let data = tmx.split(r#"<data encoding="csv">"#).nth(n + 1).unwrap();
    let data = &data[..data.find("</data>").unwrap()];
    data.lines()
        .map(|l| l.trim().trim_end_matches(','))
        .filter(|l| !l.is_empty())
        .map(|l| l.split(',').map(|v| v.parse().unwrap()).collect())
        .collect()
}

/// An 8x4 document in 2x2 tiles (4 by 2 slots): tile 0 in slot 0, tile 0
/// turned a quarter in slot 1, tile 1 in slot 2, tile 0 again in slot 3,
/// and pixels without a tile in slot 4. A second, hidden, half-faded layer.
fn level() -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 4}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 2, "y": 0, "turns": 1}),
    );
    ok(&mut s, "pixels", json!({"points": [[5, 1]], "color": 2}));
    ok(&mut s, "add_tile", json!({"x": 4, "y": 0}));
    ok(&mut s, "place_tile", json!({"tile": 0, "x": 6, "y": 0}));
    ok(&mut s, "pixels", json!({"points": [[1, 3]], "color": 2}));
    ok(
        &mut s,
        "add_animation",
        json!({"name": "glint", "x": 4, "y": 0, "frames": 2, "frame_time": 150}),
    );
    ok(
        &mut s,
        "add_animation",
        json!({"name": "spin", "x": 0, "y": 0, "frames": 2}),
    );
    ok(&mut s, "add_layer", json!({"name": "Shade & \"glow\""}));
    ok(
        &mut s,
        "set_layer",
        json!({"opacity": 128, "visible": false}),
    );
    s
}

#[test]
fn the_map_and_tileset_read_back_with_flips_layers_and_animations() {
    let dir = scratch("map");
    let mut s = level();
    let target = dir.join("level.tmx");
    let out = ok(
        &mut s,
        "export_tiled",
        json!({"path": target.to_str().unwrap()}),
    );
    let data = out.data.unwrap();
    assert_eq!(data["loose_slots"], 1, "{}", out.summary);
    assert!(out.summary.contains("1 animated"), "{}", out.summary);
    assert!(
        out.summary.contains("spin"),
        "turned frames are skipped: {}",
        out.summary
    );

    let tmx = std::fs::read_to_string(&target).unwrap();
    assert!(
        tmx.contains(r#"width="4" height="2" tilewidth="2" tileheight="2""#),
        "{tmx}"
    );
    assert!(
        tmx.contains(r#"<tileset firstgid="1" source="level.tsx"/>"#),
        "{tmx}"
    );
    // gid = tile + 1; a quarter turn clockwise is the diagonal and
    // horizontal flips.
    let quarter = 1 | 0x8000_0000 | 0x2000_0000;
    assert_eq!(
        layer_rows(&tmx, 0),
        vec![vec![1, quarter, 2, 1], vec![0, 0, 0, 0]]
    );
    assert_eq!(layer_rows(&tmx, 1), vec![vec![0; 4], vec![0; 4]]);
    assert!(
        tmx.contains(r#"name="Shade &amp; &quot;glow&quot;" width="4" height="2" visible="0" opacity="0.502""#),
        "{tmx}"
    );

    let tsx = std::fs::read_to_string(dir.join("level.tsx")).unwrap();
    assert!(
        tsx.contains(r#"tilewidth="2" tileheight="2" tilecount="2" columns="2""#),
        "{tsx}"
    );
    assert!(
        tsx.contains(r#"<image source="level-tileset.png" width="4" height="2"/>"#),
        "{tsx}"
    );
    assert!(tsx.contains(r#"<tile id="1">"#), "{tsx}");
    assert!(
        tsx.contains(r#"<property name="animation" value="glint"/>"#),
        "{tsx}"
    );
    let frames: Vec<&str> = tsx
        .lines()
        .filter(|l| l.contains("<frame "))
        .map(str::trim)
        .collect();
    assert_eq!(
        frames,
        [
            r#"<frame tileid="1" duration="150"/>"#,
            r#"<frame tileid="0" duration="150"/>"#
        ]
    );
    assert_eq!(png_size(&dir.join("level-tileset.png")), (4, 2));
}

#[test]
fn a_tsx_path_writes_the_tileset_alone() {
    let dir = scratch("tsx");
    let mut s = level();
    let out = ok(
        &mut s,
        "export_tiled",
        json!({"path": dir.join("set.tsx").to_str().unwrap()}),
    );
    assert!(dir.join("set.tsx").exists() && dir.join("set-tileset.png").exists());
    assert!(!dir.join("set.tmx").exists(), "{}", out.summary);
    assert_eq!(out.data.unwrap()["loose_slots"], 0);
}

#[test]
fn the_tileset_picture_takes_columns_and_scale() {
    let dir = scratch("picture");
    let mut s = level();
    let path = dir.join("tiles.png");
    ok(
        &mut s,
        "export_tileset",
        json!({"path": path.to_str().unwrap(), "columns": 1, "scale": 3}),
    );
    assert_eq!(png_size(&path), (6, 12));
    ok(
        &mut s,
        "export_tileset",
        json!({"path": path.to_str().unwrap()}),
    );
    assert_eq!(png_size(&path), (4, 2), "16 columns, fewer tiles");
}

#[test]
fn without_a_grid_or_tiles_it_says_what_to_do() {
    let dir = scratch("none");
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 8}));
    let path = dir.join("x.tmx");
    let err = run(
        &mut s,
        "export_tiled",
        json!({"path": path.to_str().unwrap()}),
    )
    .unwrap_err();
    assert!(err.to_string().contains("set_tile_grid"), "{err}");
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    let err = run(
        &mut s,
        "export_tileset",
        json!({"path": path.to_str().unwrap()}),
    )
    .unwrap_err();
    assert!(err.to_string().contains("add_tile"), "{err}");
    assert!(!path.exists());
}

#[test]
fn a_tileset_picture_too_big_to_write_is_refused() {
    let dir = scratch("too-big");
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 1024, "height": 1024}),
    );
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 256, "tile_height": 256}),
    );
    for i in 0..16 {
        let (x, y) = (i % 4 * 256, i / 4 * 256);
        ok(
            &mut s,
            "pixels",
            json!({"points": [[x + i, y]], "color": 1}),
        );
        ok(&mut s, "add_tile", json!({"x": x, "y": y}));
    }
    // 262144 by 16384 pixels: its bytes do not fit in 32 bits.
    let path = dir.join("tiles.png");
    let err = run(
        &mut s,
        "export_tileset",
        json!({"path": path.to_str().unwrap(), "scale": 64}),
    )
    .unwrap_err();
    assert!(err.to_string().contains("smaller scale"), "{err}");
    assert!(!path.exists());
}
