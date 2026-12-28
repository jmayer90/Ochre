//! Tiled documents through the session, as the runner and MCP use them.

use ochre_core::{Error, Ink, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// The canvas as rows of digits, slots split by spaces at tile edges: rows
/// of a 3-pixel tile grid read "abc def".
fn picture(s: &Session) -> String {
    let d = s.document();
    let g = d.grid().expect("tiled");
    let w = d.width() as usize;
    d.pixels()
        .chunks(w)
        .enumerate()
        .map(|(y, row)| {
            let mut line = String::new();
            for (x, &p) in row.iter().enumerate() {
                if x > 0 && (x as u32).is_multiple_of(g.tile_width) {
                    line.push(' ');
                }
                line.push(char::from(b'0' + p));
            }
            if (y as u32 + 1).is_multiple_of(g.tile_height) && y + 1 < d.height() as usize {
                line.push_str(" |");
            }
            line
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A 3 by 1 row of 3x3 tiles, with an "L" drawn in the first slot:
/// 100 / 100 / 110.
fn tiled() -> Session {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 9, "height": 3, "tile_width": 3, "tile_height": 3}),
    );
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [0, 1], [0, 2], [1, 2]], "color": 1}),
    );
    s
}

fn tile_of(s: &Session, x: i32, y: i32) -> Option<u16> {
    let d = s.document();
    d.layers()[d.current_layer()]
        .slot(d.slot_at(x, y)?)
        .map(|r| r.tile)
}

#[test]
fn a_tile_placed_turned_and_mirrored_follows_edits_everywhere() {
    let mut s = tiled();
    assert_eq!(
        ok(&mut s, "add_tile", json!({"x": 1, "y": 1})).summary,
        "Added tile 0 from the slot"
    );
    // A quarter turn clockwise, and mirrored.
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 3, "y": 0, "turns": 1}),
    );
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 6, "y": 0, "mirrored": true}),
    );
    assert_eq!(picture(&s), "100 111 001 100 100 001 110 000 011");

    // Drawing on the turned copy changes the tile and every slot.
    // Its bottom-left pixel is the tile's bottom-right, turned.
    ok(&mut s, "pixels", json!({"points": [[3, 2]], "color": 2}));
    assert_eq!(picture(&s), "100 111 001 100 100 001 112 200 211");
    assert_eq!(
        s.document().tiles()[0][8],
        2,
        "the tile's bottom-right pixel"
    );

    // One undo puts back the tile and every slot.
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "100 111 001 100 100 001 110 000 011");
    ok(&mut s, "redo", json!({}));
    assert_eq!(picture(&s), "100 111 001 100 100 001 112 200 211");

    // Tall tiles do not take a quarter turn.
    let mut t = Session::default();
    ok(
        &mut t,
        "new_document",
        json!({"width": 4, "height": 3, "tile_width": 2, "tile_height": 3}),
    );
    ok(&mut t, "add_tile", json!({"x": 0, "y": 0}));
    assert!(
        run(
            &mut t,
            "place_tile",
            json!({"tile": 0, "x": 2, "y": 0, "turns": 1})
        )
        .is_err()
    );
    assert!(
        run(
            &mut t,
            "place_tile",
            json!({"tile": 0, "x": 2, "y": 0, "turns": 2})
        )
        .is_ok()
    );
}

#[test]
fn edit_modes_split_tiles_used_elsewhere() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(&mut s, "place_tile", json!({"tile": 0, "x": 3, "y": 0}));

    ok(&mut s, "set_tile_mode", json!({"mode": "auto"}));
    ok(&mut s, "pixels", json!({"points": [[4, 0]], "color": 3}));
    assert_eq!(picture(&s), "100 130 000 100 100 000 110 110 000");
    assert_eq!(s.document().tiles().len(), 2);
    assert_eq!(tile_of(&s, 4, 0), Some(1));
    // Tile 1 is used once now, so it changes in place.
    ok(&mut s, "pixels", json!({"points": [[5, 0]], "color": 3}));
    assert_eq!(s.document().tiles().len(), 2);
    assert_eq!(s.document().tiles()[1][2], 3);

    ok(&mut s, "set_tile_mode", json!({"mode": "new"}));
    ok(&mut s, "pixels", json!({"points": [[5, 1]], "color": 4}));
    assert_eq!(s.document().tiles().len(), 3);
    assert_eq!(tile_of(&s, 5, 1), Some(2));
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().tiles().len(), 2);
    assert_eq!(tile_of(&s, 5, 1), Some(1));
}

#[test]
fn adding_a_region_finds_turned_and_mirrored_repeats() {
    let mut s = tiled();
    // The L mirrored in slot 1, turned a half turn in slot 2.
    ok(
        &mut s,
        "pixels",
        json!({"points": [[5, 0], [5, 1], [5, 2], [4, 2], [8, 0], [7, 0], [6, 0], [6, 0]], "color": 1}),
    );
    ok(&mut s, "pixels", json!({"points": [[6, 0]], "color": 0}));
    ok(
        &mut s,
        "pixels",
        json!({"points": [[8, 1], [8, 2]], "color": 1}),
    );
    // Slot 2 is now 011 / 001 / 001: the L turned a half turn.
    let out = ok(&mut s, "add_tiles", json!({}));
    assert_eq!(
        out.summary,
        "Linked 3 slots: 1 new tiles, 2 repeats (2 turned or mirrored)"
    );
    assert_eq!(s.document().tiles().len(), 1);
    let d = s.document();
    let layer = &d.layers()[0];
    assert!(layer.slot(1).unwrap().orient.mirrored());
    assert_eq!(layer.slot(2).unwrap().orient.turns(), 2);
    // Drawing in one changes all three, each its own way round.
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 5}));
    assert_eq!(picture(&s), "100 001 011 150 051 051 110 011 001");
    // Empty slots are left alone unless asked.
    let mut e = Session::default();
    ok(
        &mut e,
        "new_document",
        json!({"width": 6, "height": 3, "tile_width": 3, "tile_height": 3}),
    );
    assert!(
        ok(&mut e, "add_tiles", json!({}))
            .summary
            .contains("no unlinked")
    );
    ok(&mut e, "add_tiles", json!({"empty": true}));
    assert_eq!(e.document().tiles().len(), 1);
}

#[test]
fn tidying_merges_removes_deletes_and_relinks() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    // Slot 1 gets a mirrored L drawn by hand, added without reuse.
    ok(
        &mut s,
        "pixels",
        json!({"points": [[5, 0], [5, 1], [5, 2], [4, 2]], "color": 1}),
    );
    ok(&mut s, "add_tile", json!({"x": 3, "y": 0, "reuse": false}));
    assert_eq!(s.document().tiles().len(), 2);
    let out = ok(&mut s, "merge_duplicate_tiles", json!({}));
    assert_eq!(
        out.summary,
        "Merged 1 duplicate tiles (1 were turned or mirrored copies); 1 tiles left"
    );
    assert_eq!(tile_of(&s, 3, 0), Some(0));
    assert!(s.document().layers()[0].slot(1).unwrap().orient.mirrored());
    // Still follows edits after merging.
    ok(&mut s, "pixels", json!({"points": [[2, 0]], "color": 4}));
    assert_eq!(picture(&s), "104 401 000 100 001 000 110 011 000");

    // An unused tile, then remove it.
    ok(&mut s, "pixels", json!({"points": [[7, 1]], "color": 6}));
    ok(&mut s, "add_tile", json!({"x": 7, "y": 1}));
    ok(&mut s, "unlink_tiles", json!({"x": 7, "y": 1}));
    assert_eq!(
        ok(&mut s, "remove_unused_tiles", json!({})).summary,
        "Removed 1 unused tiles; 1 left"
    );
    // Relink finds slot 2 again once it is a tile.
    ok(&mut s, "add_tile", json!({"x": 7, "y": 1}));
    ok(&mut s, "unlink_tiles", json!({}));
    assert_eq!(tile_of(&s, 0, 0), None);
    assert_eq!(
        ok(&mut s, "relink_tiles", json!({})).summary,
        "Linked 3 slots to the tileset and unlinked 0 that no longer match"
    );
    assert_eq!(tile_of(&s, 7, 1), Some(1));

    // Deleting tile 0 leaves its slots' pixels, unlinked, and tile 1
    // becomes tile 0.
    let before = picture(&s);
    ok(&mut s, "delete_tile", json!({"tile": 0}));
    assert_eq!(picture(&s), before);
    assert_eq!(tile_of(&s, 0, 0), None);
    assert_eq!(tile_of(&s, 7, 1), Some(0));
    ok(&mut s, "undo", json!({}));
    assert_eq!(tile_of(&s, 0, 0), Some(0));
    assert_eq!(tile_of(&s, 7, 1), Some(1));
}

#[test]
fn offset_wraps_a_tile_and_its_slots_follow() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 3, "y": 0, "mirrored": true}),
    );
    ok(&mut s, "offset_tile", json!({"tile": 0, "dx": 1, "dy": 0}));
    assert_eq!(picture(&s), "010 010 000 010 010 000 011 110 000");
    // In a mirrored slot, right is the tile's left.
    ok(
        &mut s,
        "offset_tile",
        json!({"x": 3, "y": 0, "dx": 1, "dy": 0}),
    );
    assert_eq!(picture(&s), "100 001 000 100 001 000 110 011 000");
    // A free slot shifts its own pixels.
    ok(&mut s, "pixels", json!({"points": [[6, 0]], "color": 2}));
    ok(
        &mut s,
        "offset_tile",
        json!({"x": 6, "y": 0, "dx": -1, "dy": 1}),
    );
    assert_eq!(picture(&s), "100 001 000 100 001 002 110 011 000");
}

#[test]
fn drawing_can_stay_inside_its_tile() {
    let mut s = tiled();
    ok(
        &mut s,
        "line",
        json!({"x0": 1, "y0": 1, "x1": 7, "y1": 1, "color": 3, "in_tile": true}),
    );
    assert_eq!(picture(&s), "100 000 000 133 000 000 110 000 000");
    ok(
        &mut s,
        "fill",
        json!({"x": 4, "y": 1, "color": 4, "in_tile": true}),
    );
    assert_eq!(picture(&s), "100 444 000 133 444 000 110 444 000");
    // Without a grid it changes nothing about drawing.
    let mut plain = Session::default();
    ok(&mut plain, "new_document", json!({"width": 4, "height": 1}));
    ok(
        &mut plain,
        "line",
        json!({"x0": 0, "y0": 0, "x1": 3, "y1": 0, "color": 1, "in_tile": true}),
    );
    assert_eq!(plain.document().pixels(), &[1, 1, 1, 1]);
}

#[test]
fn strokes_by_hand_show_on_every_slot_as_they_go() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 3, "y": 0, "turns": 2}),
    );
    let before = picture(&s);
    let ink = Ink::color(7);
    s.stroke_begin("Stroke", (1, 0), ink, true).unwrap();
    let rects = s.stroke_to((2, 0));
    // The turned copy follows at once: its bottom row, right to left.
    assert_eq!(picture(&s), "177 011 000 100 001 000 110 771 000");
    assert!(rects.len() >= 2, "both slots are redrawn: {rects:?}");
    s.cancel_live();
    assert_eq!(picture(&s), before);

    s.stroke_begin("Stroke", (1, 0), ink, true).unwrap();
    s.stroke_to((2, 0));
    s.commit_live();
    assert_eq!(picture(&s), "177 011 000 100 001 000 110 771 000");
    assert_eq!(&s.document().tiles()[0][..3], &[1, 7, 7]);
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), before);

    // A stroke over two copies at once keeps them the same.
    s.stroke_begin("Stroke", (0, 1), ink, true).unwrap();
    s.stroke_to((5, 1));
    s.commit_live();
    let d = s.document();
    assert!(d.slot_matches(0, 0) && d.slot_matches(0, 1));
}

#[test]
fn tiles_are_saved_and_checked_when_opened() {
    let dir = std::env::temp_dir().join(format!("ochre-tiles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.ochre");
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 6, "y": 0, "turns": 3, "mirrored": true}),
    );
    ok(&mut s, "pixels", json!({"points": [[4, 1]], "color": 9}));
    ok(&mut s, "add_tile", json!({"x": 4, "y": 1}));
    ok(&mut s, "save", json!({"path": path.display().to_string()}));
    let saved = s.document().clone();

    let mut t = Session::default();
    ok(&mut t, "open", json!({"path": path.display().to_string()}));
    let d = t.document();
    assert_eq!(d.grid(), saved.grid());
    assert_eq!(d.tiles(), saved.tiles());
    assert_eq!(d.layers()[0].slots(), saved.layers()[0].slots());
    assert_eq!(d.pixels(), saved.pixels());
    // Still live after opening.
    ok(&mut t, "pixels", json!({"points": [[2, 2]], "color": 5}));
    assert!(t.document().slot_matches(0, 2));
    assert_ne!(t.document().pixels(), saved.pixels());

    // A document without tiles has no "tiles" in its description.
    let mut plain = Session::default();
    ok(&mut plain, "new_document", json!({"width": 2, "height": 2}));
    let bytes = ochre_core::file::to_bytes(plain.document()).unwrap();
    let reread = ochre_core::file::from_bytes(&bytes).unwrap();
    assert_eq!(reread.grid(), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn reshaping_keeps_links_whole_or_drops_them() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 3, "y": 0, "turns": 1}),
    );
    // A whole-layer flip turns the links with the pixels; the tile stays.
    let tile = s.document().tiles()[0].clone();
    ok(&mut s, "flip", json!({"direction": "horizontal"}));
    assert_eq!(s.document().tiles()[0], tile);
    let d = s.document();
    assert!((0..3).all(|slot| d.slot_matches(0, slot)));
    assert_eq!(tile_of(&s, 0, 0), None);
    assert_eq!(tile_of(&s, 6, 0), Some(0));

    // Resizing goes by whole tiles; the links move with their slots.
    assert!(run(&mut s, "resize_canvas", json!({"width": 10, "height": 3})).is_err());
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 12, "height": 6, "anchor": "bottom_right"}),
    );
    assert_eq!(tile_of(&s, 9, 3), Some(0));
    assert_eq!(tile_of(&s, 6, 3), Some(0));
    assert_eq!(tile_of(&s, 0, 0), None);
    ok(&mut s, "undo", json!({}));
    assert_eq!(tile_of(&s, 6, 0), Some(0));

    // Crop snaps to whole tiles.
    ok(
        &mut s,
        "select_rect",
        json!({"x": 4, "y": 1, "width": 3, "height": 1}),
    );
    ok(&mut s, "crop_to_selection", json!({}));
    assert_eq!((s.document().width(), s.document().height()), (6, 3));
    assert_eq!(tile_of(&s, 3, 0), Some(0));

    // Merging a layer down unlinks the lower slots it changes.
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 8}));
    ok(&mut s, "merge_down", json!({}));
    assert_eq!(tile_of(&s, 1, 1), None);
    assert_eq!(tile_of(&s, 3, 0), Some(0));
    assert_eq!(s.document().tiles()[0], tile);
}

#[test]
fn palette_changes_reach_the_tileset() {
    let mut s = tiled();
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(&mut s, "unlink_tiles", json!({}));
    // Colour 1 is only in the tile now (and the free pixels).
    ok(&mut s, "move_color", json!({"from": 1, "to": 5}));
    assert!(s.document().tiles()[0].contains(&5));
    ok(&mut s, "undo", json!({}));
    assert!(s.document().tiles()[0].contains(&1));
    ok(&mut s, "replace_color", json!({"from": 1, "to": 2}));
    assert!(s.document().tiles()[0].contains(&2));
    // A colour only a tile uses is still in use.
    let usage = s.document().usage();
    assert!(usage[2] >= 4);
}

#[test]
fn the_agent_sees_tiles_and_slots() {
    let mut s = tiled();
    assert!(
        run(&mut s, "view_tiles", json!({})).is_err(),
        "empty tileset"
    );
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    let one = ok(
        &mut s,
        "view_tiles",
        json!({"tile": 0, "repeat": 3, "zoom": 2}),
    );
    let img = one.image.unwrap();
    assert_eq!((img.width, img.height), (18, 18));
    let all = ok(&mut s, "view_tiles", json!({"zoom": 1}));
    assert_eq!(all.image.unwrap().width, 3);
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["tiles"]["tiles"], 1);
    assert_eq!(info["tiles"]["columns"], 3);
    assert_eq!(info["tiles"]["uses"], json!([1]));
    let pick = ok(&mut s, "pick", json!({"x": 1, "y": 2})).data.unwrap();
    assert_eq!(pick["slot"]["tile"], 0);
    assert_eq!(pick["slot"]["x_in_tile"], 1);
    // A plain document reports no tiles and refuses tile commands.
    let mut plain = Session::default();
    let info = ok(&mut plain, "info", json!({})).data.unwrap();
    assert!(info["tiles"].is_null());
    let e = run(&mut plain, "add_tile", json!({"x": 0, "y": 0})).unwrap_err();
    assert!(e.to_string().contains("no tile grid"), "{e}");
    // Adding a grid later; changing it drops the tileset.
    ok(
        &mut plain,
        "set_tile_grid",
        json!({"tile_width": 8, "tile_height": 8}),
    );
    ok(&mut plain, "add_tile", json!({"x": 0, "y": 0}));
    let out = ok(
        &mut plain,
        "set_tile_grid",
        json!({"tile_width": 16, "tile_height": 16}),
    );
    assert!(
        out.summary
            .contains("the 1 tiles and their links were removed"),
        "{}",
        out.summary
    );
    assert!(plain.document().tiles().is_empty());
    ok(&mut plain, "undo", json!({}));
    assert_eq!(plain.document().tiles().len(), 1);
    assert!(
        run(
            &mut plain,
            "set_tile_grid",
            json!({"tile_width": 5, "tile_height": 5})
        )
        .is_err()
    );
}

/// 64x64 in 4x4 tiles (256 slots), two tiles: 0 with one pixel in its top
/// left corner, 1 filled.
fn two_tiles(width: u32, height: u32, tw: u32, th: u32) -> Session {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": width, "height": height}),
    );
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": tw, "tile_height": th}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "rect",
        json!({"x": tw, "y": 0, "width": tw, "height": th, "color": 2, "filled": true}),
    );
    ok(&mut s, "add_tile", json!({"x": tw, "y": 0}));
    s
}

fn links(s: &Session) -> Vec<Option<ochre_core::TileRef>> {
    let d = s.document();
    let (c, r) = d.slot_counts();
    (0..(c * r) as usize)
        .map(|i| d.layers()[0].slot(i))
        .collect()
}

#[test]
fn random_painting_follows_weights_and_repeats_with_a_seed() {
    let mut s = two_tiles(64, 64, 4, 4);
    let every: Vec<[i32; 2]> = (0..16)
        .flat_map(|r| (0..16).map(move |c| [c * 4 + 1, r * 4 + 1]))
        .collect();
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0:3, 1", "points": every, "seed": 99}),
    );
    assert_eq!(s.history().undo_depth(), depth + 1, "one undo step");
    assert!(
        out.summary
            .contains("Painted 256 slots at random from 0:3, 1 (seed 99)"),
        "{}",
        out.summary
    );
    let first = links(&s);
    let zeros = first.iter().filter(|l| l.unwrap().tile == 0).count();
    assert!((160..225).contains(&zeros), "{zeros} of 256, about 192");
    assert!(
        first
            .iter()
            .all(|l| l.unwrap().orient == ochre_core::Orient::IDENTITY)
    );
    // Pixels follow the links.
    let filled = s.document().pixels().iter().filter(|&&p| p == 2).count();
    assert_eq!(filled, (256 - zeros) * 16);
    // The same seed, the same picture.
    ok(&mut s, "undo", json!({}));
    ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0:3, 1", "points": every, "seed": 99}),
    );
    assert_eq!(links(&s), first);
    // Without a seed, the result says the one it used.
    let out = ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "1", "points": [[1, 1]]}),
    );
    let seed = out.data.unwrap()["seed"].as_u64().unwrap();
    assert!(
        out.summary.contains(&format!("(seed {seed})")),
        "{}",
        out.summary
    );
}

#[test]
fn random_turns_and_mirrors_only_when_asked_and_allowed() {
    let mut s = two_tiles(64, 64, 4, 4);
    let every: Vec<[i32; 2]> = (0..16)
        .flat_map(|r| (0..16).map(move |c| [c * 4, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0", "points": every, "seed": 1, "turn": true}),
    );
    let turns: std::collections::BTreeSet<u8> = links(&s)
        .iter()
        .map(|l| l.unwrap().orient.turns())
        .collect();
    assert_eq!(turns.len(), 4, "every quarter turn shows up");
    assert!(links(&s).iter().all(|l| !l.unwrap().orient.mirrored()));
    ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0", "points": every, "seed": 1, "mirror": true}),
    );
    assert!(links(&s).iter().all(|l| l.unwrap().orient.turns() == 0));
    assert!(links(&s).iter().any(|l| l.unwrap().orient.mirrored()));
    // Tiles that are not square turn only by half turns.
    let mut s = two_tiles(64, 64, 8, 4);
    let every: Vec<[i32; 2]> = (0..16)
        .flat_map(|r| (0..8).map(move |c| [c * 8, r * 4]))
        .collect();
    ok(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0, 1", "points": every, "seed": 5, "turn": true}),
    );
    assert!(links(&s).iter().all(|l| l.unwrap().orient.turns() % 2 == 0));
    // Mistakes.
    let e = run(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0, 9", "points": [[0, 0]]}),
    )
    .unwrap_err();
    assert!(
        e.to_string()
            .contains("paint_tiles: there is no tile 9; the tileset has tiles 0 to 1"),
        "{e}"
    );
    let e = run(
        &mut s,
        "paint_tiles",
        json!({"tiles": "0", "points": [[-5, 0]]}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("off the canvas"), "{e}");
}

#[test]
fn tiles_are_kept_made_copied_moved_and_drawn_on() {
    let mut s = tiled();
    // add_tile says which tile the slot became.
    let added = ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    assert_eq!(added.data.as_ref().unwrap()["tile"], 0);
    // A blank tile is kept though no slot shows it.
    let made = ok(&mut s, "new_tile", json!({}));
    assert_eq!(made.data.as_ref().unwrap()["tile"], 1);
    assert_eq!(s.document().tiles().len(), 2);
    assert!(s.document().tiles()[1].iter().all(|&p| p == 0));
    ok(&mut s, "place_tile", json!({"tile": 1, "x": 3, "y": 0}));

    // Drawing on tile 1 itself shows in its slot.
    let drew = ok(
        &mut s,
        "tile_pixels",
        json!({"tile": 1, "points": [[2, 2], [9, 9]], "color": 2}),
    );
    assert!(drew.summary.contains("1 slot shows it"), "{}", drew.summary);
    assert_eq!(picture(&s), "100 000 000 100 000 000 110 002 000");

    // Duplicate tile 0: the copy is tile 1, and the slot showing old tile 1
    // now shows tile 2.
    ok(&mut s, "duplicate_tile", json!({"tile": 0}));
    assert_eq!(s.document().tiles().len(), 3);
    assert_eq!(s.document().tiles()[0], s.document().tiles()[1]);
    assert_eq!((tile_of(&s, 0, 0), tile_of(&s, 3, 0)), (Some(0), Some(2)));

    // Move tile 2 to the front: slots follow, pictures stay.
    ok(&mut s, "move_tile", json!({"from": 2, "to": 0}));
    assert_eq!((tile_of(&s, 0, 0), tile_of(&s, 3, 0)), (Some(1), Some(0)));
    assert_eq!(picture(&s), "100 000 000 100 000 000 110 002 000");

    // The clear stamp: place_tile with no tile unlinks and clears.
    ok(&mut s, "place_tile", json!({"x": 0, "y": 0}));
    assert_eq!(tile_of(&s, 0, 0), None);
    assert_eq!(picture(&s), "000 000 000 000 000 000 000 002 000");
    assert_eq!(s.document().tiles().len(), 3, "tiles stay in the tileset");

    // Each was one undo step.
    for _ in 0..6 {
        ok(&mut s, "undo", json!({}));
    }
    assert_eq!(s.document().tiles().len(), 1);
    assert_eq!(picture(&s), "100 000 000 100 000 000 110 000 000");
}

#[test]
fn tiles_import_from_another_document_in_this_palette() {
    let dir = std::env::temp_dir().join(format!("ochre-tiles-doc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("other.ochre");
    // The other document has red and blue in the other order.
    let mut other = Session::default();
    ok(
        &mut other,
        "new_document",
        json!({"width": 6, "height": 3, "tile_width": 3, "tile_height": 3,
               "palette": ["#00000000", "#0000ffff", "#ff0000ff"]}),
    );
    ok(
        &mut other,
        "pixels",
        json!({"points": [[0, 0]], "color": 2}),
    );
    ok(
        &mut other,
        "pixels",
        json!({"points": [[3, 0], [4, 0]], "color": 1}),
    );
    ok(&mut other, "add_tiles", json!({}));
    ok(
        &mut other,
        "save",
        json!({"path": path.display().to_string()}),
    );

    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 6, "height": 3, "tile_width": 3, "tile_height": 3,
               "palette": ["#00000000", "#ff0000ff", "#0000ffff"]}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    let imported = ok(
        &mut s,
        "import_tileset",
        json!({"path": path.display().to_string()}),
    );
    assert!(
        imported.summary.contains("1 new tiles"),
        "{}",
        imported.summary
    );
    assert!(
        imported.summary.contains("1 already there"),
        "{}",
        imported.summary
    );
    let tiles = s.document().tiles();
    assert_eq!(tiles.len(), 2);
    assert_eq!(
        &tiles[1][..3],
        &[2, 2, 0],
        "blue keeps its colour, as index 2 here"
    );

    // A different tile size is refused.
    let mut small = Session::default();
    ok(
        &mut small,
        "new_document",
        json!({"width": 4, "height": 4, "tile_width": 2, "tile_height": 2}),
    );
    let e = run(
        &mut small,
        "import_tileset",
        json!({"path": path.display().to_string()}),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("3x3 tiles"), "{e}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_random_mix_is_kept_followed_and_saved() {
    let mut s = two_tiles(16, 4, 4, 4);
    // No mix yet: paint_tiles needs tiles.
    let e = run(&mut s, "paint_tiles", json!({"points": [[0, 0]]})).unwrap_err();
    assert!(e.to_string().contains("set_tile_mix"), "{e}");
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "set_tile_mix",
        json!({"tiles": "0:3, 1", "mirror": true}),
    );
    assert_eq!(out.summary, "Tile mix: 0:3, 1, mirrored at random");
    assert_eq!(s.history().undo_depth(), depth + 1, "one undo step");
    // Only the turn changes; the tiles stay.
    ok(&mut s, "set_tile_mix", json!({"turn": true}));
    let mix = s.document().tile_mix().unwrap().clone();
    assert_eq!(
        (mix.tiles.text().as_str(), mix.turn, mix.mirror),
        ("0:3, 1", true, true)
    );
    // info shows it.
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["tiles"]["mix"]["tiles"], "0:3, 1");
    // paint_tiles without tiles paints from it, turned and mirrored as it
    // says unless told otherwise.
    let out = ok(
        &mut s,
        "paint_tiles",
        json!({"points": [[0, 0], [4, 0], [8, 0], [12, 0]], "seed": 5, "turn": false, "mirror": false}),
    );
    assert!(
        out.summary.contains("from 0:3, 1 (seed 5)"),
        "{}",
        out.summary
    );
    assert!(
        links(&s)
            .iter()
            .all(|l| l.unwrap().orient == ochre_core::Orient::IDENTITY)
    );
    // Moving a tile renumbers the mix with it.
    ok(&mut s, "move_tile", json!({"from": 1, "to": 0}));
    assert_eq!(s.document().tile_mix().unwrap().tiles.text(), "1:3, 0");
    // Saved and opened again, it is still there.
    let path = std::env::temp_dir().join(format!("ochre-mix-{}.ochre", std::process::id()));
    ok(&mut s, "save", json!({"path": path.display().to_string()}));
    let mut t = Session::default();
    ok(&mut t, "open", json!({"path": path.display().to_string()}));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(t.document().tile_mix(), s.document().tile_mix());
    // Undo goes back through the changes; "" forgets it.
    ok(&mut s, "set_tile_mix", json!({"clear": true}));
    assert!(s.document().tile_mix().is_none());
    ok(&mut s, "undo", json!({}));
    assert!(s.document().tile_mix().is_some());
    // A tile the mix names is not unused.
    ok(&mut s, "set_tile_mix", json!({"tiles": "0"}));
    ok(&mut s, "delete_tile", json!({"tile": 0}));
    assert!(s.document().tile_mix().is_none(), "its only tile went");
}
