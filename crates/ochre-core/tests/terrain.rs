//! Terrain sets: generating, painting, saving, undoing, and Tiled's Wang
//! sets.

use ochre_core::{Error, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ochre-terrain-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The pixels of the 2x2 quarters a corner mask names (top left 1, top
/// right 2, bottom right 4, bottom left 8) in the 4x4 slot at column `c`
/// of row 0.
fn corner_points(c: i32, mask: u8) -> Vec<[i32; 2]> {
    let mut out = Vec::new();
    for (bit, (x0, y0)) in [(1, (0, 0)), (2, (2, 0)), (4, (2, 2)), (8, (0, 2))] {
        if mask & bit != 0 {
            for y in y0..y0 + 2 {
                for x in x0..x0 + 2 {
                    out.push([c * 4 + x, y]);
                }
            }
        }
    }
    out
}

/// 24x32 in 4x4 tiles (6 by 8 slots), the six dual-grid pieces in row 0
/// drawn in colour 1 where the terrain is.
fn dual_grid_pieces() -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 24, "height": 32}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    for (c, mask) in [0u8, 4, 12, 5, 14, 15].into_iter().enumerate() {
        let points = corner_points(c as i32, mask);
        if !points.is_empty() {
            ok(&mut s, "pixels", json!({"points": points, "color": 1}));
        }
    }
    s
}

fn colour_at(s: &Session, x: u32, y: u32) -> u8 {
    s.document().pixels()[(y * s.document().width() + x) as usize]
}

#[test]
fn the_dual_grid_is_generated_laid_out_and_painted_with() {
    let mut s = dual_grid_pieces();
    let out = ok(
        &mut s,
        "generate_terrain",
        json!({"name": "grass", "layout": "dual_grid", "x": 0, "y": 0, "background": "dirt", "place_x": 0, "place_y": 4}),
    );
    assert!(out.summary.contains("16 tiles, 16 new"), "{}", out.summary);
    assert!(
        out.summary.contains("terrains 1 dirt, 2 grass"),
        "{}",
        out.summary
    );
    assert_eq!(s.document().tiles().len(), 16);
    let set = &s.document().terrain_sets()[0];
    assert_eq!(set.tiles.len(), 16);
    // Laid out in corner order: the slot at column 1, row 1 is mask 1, the
    // top left quarter.
    assert_eq!(colour_at(&s, 4, 4), 1);
    assert_eq!(colour_at(&s, 6, 4), 0);

    // Dirt over the empty rows 5 to 7, then grass at the corner between
    // columns 1 and 2, rows 5 and 6 (pixel 8, 24): its four quarters.
    let dirt: Vec<[i32; 2]> = (0..=6)
        .flat_map(|c| (5..=8).map(move |r| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "grass", "terrain": 1, "points": dirt}),
    );
    let lit = |s: &Session| {
        (20..32)
            .flat_map(|y| (0..24).map(move |x| (x, y)))
            .filter(|&(x, y)| colour_at(s, x, y) == 1)
            .collect::<Vec<_>>()
    };
    assert!(lit(&s).is_empty(), "all dirt");
    let out = ok(
        &mut s,
        "paint_terrain",
        json!({"set": "grass", "terrain": 2, "points": [[9, 23]]}),
    );
    assert!(
        out.summary.contains("at 1 corner: 4 slots changed"),
        "{}",
        out.summary
    );
    let grass = lit(&s);
    assert_eq!(grass.len(), 16);
    assert!(
        grass
            .iter()
            .all(|&(x, y)| (6..10).contains(&x) && (22..26).contains(&y))
    );
    // One undo step takes it back.
    ok(&mut s, "undo", json!({}));
    assert!(lit(&s).is_empty());
}

#[test]
fn six_tiles_with_turns_paint_like_sixteen() {
    let mut s = dual_grid_pieces();
    // Mark the six pieces as tiles by hand and give them corners.
    for c in 0..6 {
        ok(
            &mut s,
            "add_tile",
            json!({"x": c * 4, "y": 0, "reuse": false}),
        );
    }
    ok(
        &mut s,
        "add_terrain_set",
        json!({"name": "g", "kind": "corner", "terrains": "dirt, grass"}),
    );
    let corners = |mask: u8| {
        let v = |bit: u8| if mask & bit != 0 { 2 } else { 1 };
        json!({"top_left": v(1), "top_right": v(2), "bottom_right": v(4), "bottom_left": v(8)})
    };
    for (tile, mask) in [0u8, 4, 12, 5, 14, 15].into_iter().enumerate() {
        let mut args = corners(mask);
        args["set"] = json!("g");
        args["tile"] = json!(tile);
        ok(&mut s, "set_terrain_tile", args);
    }
    let dirt: Vec<[i32; 2]> = (0..=6)
        .flat_map(|c| (2..=8).map(move |r| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "g", "terrain": 1, "points": dirt}),
    );
    // A 2x2 block of grass corners: the slots round it need every turn.
    let out = ok(
        &mut s,
        "paint_terrain",
        json!({"set": "g", "terrain": 2, "points": [[8, 16], [12, 16], [8, 20], [12, 20]]}),
    );
    assert!(!out.summary.contains("roughly"), "{}", out.summary);
    let turned = s.document().layers()[0]
        .slots()
        .iter()
        .flatten()
        .filter(|r| r.orient != ochre_core::Orient::IDENTITY)
        .count();
    assert!(turned >= 4, "{turned} turned slots");
    // The grass is a solid 8x8 square of quarters, corners to corners.
    for y in 14..22 {
        for x in 6..14 {
            assert_eq!(colour_at(&s, x, y), 1, "({x}, {y})");
        }
    }
    assert_eq!(colour_at(&s, 5, 14), 0);
}

/// 32x32 in 4x4 tiles (8 by 8 slots), six blob pieces in row 0, each filled with its own
/// colour (the background with 0).
fn blob_pieces() -> Session {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 32, "height": 32, "preset": "starter"}),
    );
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    for c in 1..6 {
        ok(
            &mut s,
            "rect",
            json!({"x": c * 4, "y": 0, "width": 4, "height": 4, "color": c, "filled": true}),
        );
    }
    s
}

#[test]
fn the_blob_paints_islands_strips_and_insides() {
    let mut s = blob_pieces();
    let out = ok(
        &mut s,
        "generate_terrain",
        json!({"name": "water", "layout": "blob", "x": 0, "y": 0, "background": "sand"}),
    );
    assert!(out.summary.contains("48 tiles"), "{}", out.summary);
    let sand: Vec<[i32; 2]> = (0..8)
        .flat_map(|c| (1..8).map(move |r| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "water", "terrain": 1, "points": sand}),
    );
    // One slot of water: an island, made of the island piece (colour 1).
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "water", "terrain": 2, "points": [[9, 9]]}),
    );
    assert_eq!(colour_at(&s, 8, 8), 1);
    assert_eq!(colour_at(&s, 11, 11), 1);
    assert_eq!(colour_at(&s, 12, 8), 0, "sand beside it");
    // A 3x3 pool: the middle is inside (colour 5), the edges' middles
    // strips, the corners island quarters on their outer corner.
    let pool: Vec<[i32; 2]> = (2..5)
        .flat_map(|c| (2..5).map(move |r| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "water", "terrain": 2, "points": pool}),
    );
    assert_eq!(colour_at(&s, 13, 13), 5, "inside");
    assert_eq!(
        colour_at(&s, 8, 8),
        1,
        "top left corner of the pool: island quarter"
    );
    assert_eq!(colour_at(&s, 11, 11), 5, "its inner quarter is inside");
    assert_eq!(colour_at(&s, 13, 8), 2, "top edge: the left-right strip");
    assert_eq!(colour_at(&s, 8, 13), 3, "left edge: the up-down strip");
    // Every slot of the pool fits exactly, and its tiles say water.
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["terrains"][0]["terrains"], json!(["sand", "water"]));
}

#[test]
fn terrain_sets_save_undo_and_follow_the_tileset() {
    let dir = scratch("save");
    let mut s = dual_grid_pieces();
    ok(
        &mut s,
        "generate_terrain",
        json!({"name": "grass", "layout": "dual_grid", "x": 0, "y": 0}),
    );
    let sets = s.document().terrain_sets().to_vec();
    // Saved and opened again.
    let path = dir.join("t.ochre");
    ok(&mut s, "save", json!({"path": path.to_str().unwrap()}));
    let mut t = Session::default();
    ok(&mut t, "open", json!({"path": path.to_str().unwrap()}));
    assert_eq!(t.document().terrain_sets(), &sets[..]);
    // Unused by any slot, but the set keeps them.
    let out = ok(&mut t, "remove_unused_tiles", json!({}));
    assert_eq!(out.summary, "Every tile is used");
    // Deleting a tile renumbers the set's tiles.
    ok(&mut t, "delete_tile", json!({"tile": 0}));
    let set = &t.document().terrain_sets()[0];
    assert_eq!(set.tiles.len(), 15);
    assert_eq!(set.tiles[&0], sets[0].tiles[&1]);
    // Undo the generation: no set, no tiles.
    ok(&mut s, "undo", json!({}));
    assert!(s.document().terrain_sets().is_empty());
    assert!(s.document().tiles().is_empty());
    // A new tile size drops terrain sets with the tileset.
    ok(
        &mut t,
        "set_tile_grid",
        json!({"tile_width": 8, "tile_height": 8}),
    );
    assert!(t.document().terrain_sets().is_empty());
}

#[test]
fn mistakes_are_explained() {
    let mut s = dual_grid_pieces();
    let err =
        |s: &mut Session, name: &str, args: Value| run(s, name, args).unwrap_err().to_string();
    ok(
        &mut s,
        "add_terrain_set",
        json!({"name": "g", "kind": "corner", "terrains": "dirt, grass"}),
    );
    let e = err(
        &mut s,
        "add_terrain_set",
        json!({"name": "g", "kind": "edge", "terrains": "a"}),
    );
    assert!(e.contains("already a terrain set \"g\""), "{e}");
    let e = err(
        &mut s,
        "add_terrain_set",
        json!({"name": "h", "kind": "edge", "terrains": "a, a"}),
    );
    assert!(e.contains("named twice"), "{e}");
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    let e = err(
        &mut s,
        "set_terrain_tile",
        json!({"set": "g", "tile": 0, "top": 1}),
    );
    assert!(e.contains("a corner set has no terrain at the top"), "{e}");
    let e = err(
        &mut s,
        "set_terrain_tile",
        json!({"set": "g", "tile": 0, "top_left": 3}),
    );
    assert!(
        e.contains("terrains 1 dirt, 2 grass; there is no terrain 3"),
        "{e}"
    );
    let e = err(
        &mut s,
        "paint_terrain",
        json!({"set": "g", "terrain": 1, "points": [[0, 0]]}),
    );
    assert!(e.contains("has no tiles yet"), "{e}");
    let e = err(
        &mut s,
        "paint_terrain",
        json!({"set": "x", "terrain": 1, "points": [[0, 0]]}),
    );
    assert!(e.contains("there are: g"), "{e}");
    let e = err(
        &mut s,
        "generate_terrain",
        json!({"name": "b", "layout": "dual_grid", "x": 0, "y": 0, "place_x": 0, "place_y": 0}),
    );
    assert!(e.contains("is not empty"), "{e}");
    // Clearing every place takes the tile out of the set.
    ok(
        &mut s,
        "set_terrain_tile",
        json!({"set": "g", "tile": 0, "top_left": 2}),
    );
    let out = ok(
        &mut s,
        "set_terrain_tile",
        json!({"set": "g", "tile": 0, "top_left": 0}),
    );
    assert!(out.summary.contains("left the set"), "{}", out.summary);
}

#[test]
fn tiled_gets_wang_sets() {
    let dir = scratch("tiled");
    let mut s = blob_pieces();
    ok(
        &mut s,
        "generate_terrain",
        json!({"name": "water", "layout": "blob", "x": 0, "y": 0, "background": "sand", "place_x": 0, "place_y": 4}),
    );
    let out = ok(
        &mut s,
        "export_tiled",
        json!({"path": dir.join("m.tmx").to_str().unwrap()}),
    );
    assert!(out.summary.contains("1 terrain set"), "{}", out.summary);
    assert!(
        out.summary.contains("1 terrain tile left out"),
        "{}",
        out.summary
    );
    let tsx = std::fs::read_to_string(dir.join("m.tsx")).unwrap();
    assert!(
        tsx.contains(
            r#"<transformations hflip="1" vflip="1" rotate="1" preferuntransformed="1"/>"#
        ),
        "{tsx}"
    );
    assert!(
        tsx.contains(r#"<wangset name="water" type="mixed" tile="-1">"#),
        "{tsx}"
    );
    assert!(
        tsx.contains(r##"<wangcolor name="sand" color="#ff0000""##),
        "{tsx}"
    );
    assert!(
        tsx.contains(r##"<wangcolor name="water" color="#00ff00""##),
        "{tsx}"
    );
    let wang_tiles = tsx.lines().filter(|l| l.contains("<wangtile ")).count();
    assert_eq!(
        wang_tiles, 47,
        "the island is left out beside the background"
    );
    assert!(tsx.contains(r#"wangid="1,1,1,1,1,1,1,1""#));
    assert!(tsx.contains(r#"wangid="2,2,2,2,2,2,2,2""#));
}

#[test]
fn more_terrains_are_generated_a_pair_at_a_time() {
    // Grass (colour 1) over dirt in row 0, water (colour 2) over dirt in
    // row 1.
    let mut s = dual_grid_pieces();
    for (c, mask) in [0u8, 4, 12, 5, 14, 15].into_iter().enumerate() {
        let points: Vec<[i32; 2]> = corner_points(c as i32, mask)
            .into_iter()
            .map(|[x, y]| [x, y + 4])
            .collect();
        if !points.is_empty() {
            ok(&mut s, "pixels", json!({"points": points, "color": 2}));
        }
    }
    ok(
        &mut s,
        "generate_terrain",
        json!({"name": "ground", "layout": "dual_grid", "x": 0, "y": 0, "terrain": "grass", "background": "dirt"}),
    );
    // Without a terrain name, extend cannot guess one; a blob cannot join
    // a corner set.
    let e = run(
        &mut s,
        "generate_terrain",
        json!({"name": "ground", "layout": "dual_grid", "x": 0, "y": 4, "extend": true}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("with terrain"), "{e}");
    let e = run(
        &mut s,
        "generate_terrain",
        json!({"name": "ground", "layout": "blob", "x": 0, "y": 4, "terrain": "water", "extend": true}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("is a corner set"), "{e}");
    // The background defaults to the set's terrain 1, dirt.
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "generate_terrain",
        json!({"name": "ground", "layout": "dual_grid", "x": 0, "y": 4, "terrain": "water", "extend": true}),
    );
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert!(
        out.summary
            .contains("Added to terrain set \"ground\" (dual grid, corners): 16 tiles, 15 new"),
        "{}",
        out.summary
    );
    assert!(
        out.summary.contains("1 came out the same as another"),
        "{}",
        out.summary
    );
    assert!(
        out.summary.contains("terrains 1 dirt, 2 grass, 3 water"),
        "{}",
        out.summary
    );
    assert_eq!(s.document().terrain_sets().len(), 1);
    assert_eq!(s.document().terrain_sets()[0].tiles.len(), 31);

    // Dirt over rows 3 to 7, then water at one corner and grass at
    // another: each draws its own pixels, and every tile fits exactly.
    let dirt: Vec<[i32; 2]> = (0..=6)
        .flat_map(|c| (3..=8).map(move |r| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_terrain",
        json!({"set": "ground", "terrain": 1, "points": dirt}),
    );
    let out = ok(
        &mut s,
        "paint_terrain",
        json!({"set": "ground", "terrain": 3, "points": [[8, 16]]}),
    );
    assert!(out.summary.contains("4 slots changed"), "{}", out.summary);
    assert!(!out.summary.contains("roughly"), "{}", out.summary);
    let out = ok(
        &mut s,
        "paint_terrain",
        json!({"set": "ground", "terrain": 2, "points": [[16, 24]]}),
    );
    assert!(!out.summary.contains("roughly"), "{}", out.summary);
    assert_eq!(colour_at(&s, 7, 15), 2, "water at its corner");
    assert_eq!(colour_at(&s, 15, 23), 1, "grass at its corner");
    // Undo takes the second pair out again.
    for _ in 0..4 {
        ok(&mut s, "undo", json!({}));
    }
    assert_eq!(s.document().terrain_sets()[0].terrains, ["dirt", "grass"]);
}

#[test]
fn a_blob_pair_needs_its_background_first() {
    let mut s = blob_pieces();
    ok(
        &mut s,
        "generate_terrain",
        json!({"name": "pond", "layout": "blob", "x": 0, "y": 0, "terrain": "water", "background": "sand"}),
    );
    // Grass, new, would be terrain 3: as a background under water (2) its
    // borders would never fit.
    let e = run(
        &mut s,
        "generate_terrain",
        json!({"name": "pond", "layout": "blob", "x": 0, "y": 0, "terrain": "water", "background": "grass", "extend": true}),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("with water as the background"),
        "{e}"
    );
    assert_eq!(s.document().terrain_sets()[0].terrains, ["sand", "water"]);
    // The other way round joins: grass islands in water.
    let out = ok(
        &mut s,
        "generate_terrain",
        json!({"name": "pond", "layout": "blob", "x": 0, "y": 0, "terrain": "grass", "background": "water", "extend": true}),
    );
    assert!(
        out.summary.contains("terrains 1 sand, 2 water, 3 grass"),
        "{}",
        out.summary
    );
}
