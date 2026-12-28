//! Resizing tiles: every tile, link, animation and terrain set
//! kept, the pixels scaled or kept their size, as one undo step.

use ochre_core::{Error, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn err(s: &mut Session, name: &str, args: Value) -> String {
    match run(s, name, args) {
        Ok(_) => panic!("{name} should have failed"),
        Err(e) => e.to_string(),
    }
}

/// The canvas as rows of digits.
fn picture(s: &Session) -> Vec<String> {
    let d = s.document();
    d.pixels()
        .chunks(d.width() as usize)
        .map(|r| r.iter().map(|&v| char::from(b'0' + v)).collect())
        .collect()
}

/// Three 2 × 2 slots: tile 0 (1 2 / 3 4), the same tile turned a quarter
/// clockwise, and plain pixels with a 5 in the corner. An animation runs
/// over all three and a terrain set names the tile.
fn three_slots() -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 6, "height": 2}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    for (x, y, c) in [(0, 0, 1), (1, 0, 2), (0, 1, 3), (1, 1, 4)] {
        ok(&mut s, "pixels", json!({"points": [[x, y]], "color": c}));
    }
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "place_tile",
        json!({"tile": 0, "x": 2, "y": 0, "turns": 1}),
    );
    ok(&mut s, "pixels", json!({"points": [[4, 0]], "color": 5}));
    ok(
        &mut s,
        "add_animation",
        json!({"name": "spin", "x": 0, "y": 0, "frames": 3}),
    );
    ok(
        &mut s,
        "add_terrain_set",
        json!({"name": "g", "kind": "corner", "terrains": "dirt, grass"}),
    );
    assert_eq!(picture(&s), ["123150", "344200"]);
    s
}

#[test]
fn keeping_the_pixels_pads_every_tile_and_link_in_one_undo_step() {
    let mut s = three_slots();
    ok(&mut s, "select_all", json!({}));
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 4, "tile_height": 4, "anchor": "top_left"}),
    );
    assert_eq!(
        out.summary,
        "Tiles are now 4x4 (were 2x2): 1 tiles kept their size, anchored top left; the canvas is 12x4"
    );
    // The turned slot shows the new tile turned, so its corner is the
    // tile's corner turned: top right.
    assert_eq!(
        picture(&s),
        [
            "120000315000",
            "340000420000",
            "000000000000",
            "000000000000"
        ]
    );
    let d = s.document();
    let g = d.grid().expect("still tiled");
    assert_eq!((g.tile_width, g.tile_height), (4, 4));
    assert_eq!(d.tiles().len(), 1);
    assert_eq!(
        &*d.tiles()[0],
        &[1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(d.layers()[0].slot(0).is_some());
    assert_eq!(d.layers()[0].slot(1).map(|r| r.orient.turns()), Some(1));
    assert!(d.layers()[0].slot(2).is_none());
    assert!((0..3).all(|slot| d.slot_matches(0, slot)));
    assert_eq!(d.animations().len(), 1);
    assert_eq!(d.animations()[0].times.len(), 3);
    assert_eq!(d.terrain_sets().len(), 1);
    assert!(d.selection().is_none(), "the selection no longer fits");
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert_eq!(s.history().undo_labels().next_back(), Some("Resize tiles"));

    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), ["123150", "344200"]);
    let g = s.document().grid().expect("tiled");
    assert_eq!((g.tile_width, g.tile_height), (2, 2));
    assert!(s.document().selection().is_some());
    ok(&mut s, "redo", json!({}));
    assert_eq!(s.document().width(), 12);
}

#[test]
fn centred_by_default_and_shrinking_cuts_off() {
    let mut s = three_slots();
    ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    assert_eq!(
        picture(&s),
        [
            "000000000000",
            "012003100500",
            "034004200000",
            "000000000000"
        ]
    );
    ok(&mut s, "undo", json!({}));
    // Centred, an odd difference goes right and below growing, so one
    // fewer column and row is cut from the left and top shrinking.
    ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 1, "tile_height": 1}),
    );
    assert_eq!(picture(&s), ["440"]);
}

#[test]
fn scaling_stretches_and_unlinks_quarter_turns_on_tiles_not_square() {
    let mut s = three_slots();
    let out = ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 4, "tile_height": 2, "content": "scale"}),
    );
    assert!(
        out.summary
            .contains("1 slots showed a tile turned a quarter"),
        "{}",
        out.summary
    );
    assert_eq!(picture(&s), ["112233115500", "334444220000"]);
    let d = s.document();
    assert!(d.layers()[0].slot(0).is_some());
    assert!(
        d.layers()[0].slot(1).is_none(),
        "a quarter turn needs a square"
    );
    assert_eq!(&*d.tiles()[0], &[1, 1, 2, 2, 3, 3, 4, 4]);
    ok(&mut s, "undo", json!({}));
    assert_eq!(
        s.document().layers()[0].slot(1).map(|r| r.orient.turns()),
        Some(1)
    );

    // Square to square keeps the turn, and a smaller scale drops pixels.
    ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 4, "tile_height": 4, "content": "scale"}),
    );
    assert!((0..3).all(|slot| s.document().slot_matches(0, slot)));
    assert_eq!(picture(&s)[0], "112233115500");
    assert_eq!(picture(&s)[3], "334444220000");
}

#[test]
fn resize_tiles_refuses_what_it_cannot_do() {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 16, "height": 8}));
    let e = err(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    assert!(e.contains("no tile grid"), "{e}");

    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 1, "tile_height": 1}),
    );
    let e = err(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 512, "tile_height": 4}),
    );
    assert!(e.contains("the most is 4096"), "{e}");

    let mut s = three_slots();
    let out = ok(
        &mut s,
        "resize_tiles",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    assert!(out.summary.contains("nothing changed"), "{}", out.summary);
}
