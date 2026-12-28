//! Animations through the session: naming runs of slots,
//! rearranging frames, saving, and exporting GIFs, frames and sheets;
//! copying and pasting frames and wrapping sheets.

use ochre_core::{Error, Outcome, Session, file};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn err(s: &mut Session, name: &str, args: Value) -> String {
    match run(s, name, args) {
        Ok(o) => panic!("{name} should fail but said: {}", o.summary),
        Err(e) => e.to_string(),
    }
}

/// The first row of the canvas as digits, one per pixel.
fn row(s: &Session) -> String {
    let d = s.document();
    d.pixels()[..d.width() as usize]
        .iter()
        .map(|&p| char::from(b'0' + p))
        .collect()
}

/// An 8x2 canvas of four 2x2 slots in a row; the first `filled` slots
/// hold colours 1, 2, 3...
fn strip(filled: usize) -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 2}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    for k in 0..filled {
        ok(
            &mut s,
            "rect",
            json!({"x": k * 2, "y": 0, "width": 2, "height": 2, "color": k + 1, "filled": true}),
        );
    }
    s
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ochre-animation-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn animations_name_runs_of_slots_and_undo() {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 2}));
    let e = err(
        &mut s,
        "add_animation",
        json!({"name": "walk", "x": 0, "y": 0, "frames": 2}),
    );
    assert!(e.contains("tiled document"), "{e}");

    let mut s = strip(3);
    let out = ok(
        &mut s,
        "add_animation",
        json!({"name": "walk", "x": 2, "y": 1, "frames": 3, "frame_time": 80}),
    );
    assert_eq!(
        out.summary,
        "Added animation \"walk\": 3 frames from column 1, row 0, 80 ms each"
    );
    let e = err(
        &mut s,
        "add_animation",
        json!({"name": "walk", "x": 0, "y": 0, "frames": 1}),
    );
    assert!(e.contains("already an animation"), "{e}");
    let e = err(
        &mut s,
        "add_animation",
        json!({"name": "long", "x": 2, "y": 0, "frames": 4}),
    );
    assert!(e.contains("run past the last slot"), "{e}");

    let info = ok(&mut s, "info", json!({}));
    let a = &info.data.unwrap()["animations"][0];
    assert_eq!(a["name"], "walk");
    assert_eq!(a["column"], 1);
    assert_eq!(a["times"], json!([80, 80, 80]));
    assert_eq!(a["round_ms"], 240);

    let out = ok(
        &mut s,
        "set_animation",
        json!({"name": "walk", "rename": "run", "x": 0, "y": 0, "frames": 4, "frame": 3, "frame_time": 200, "speed": 200, "direction": "ping_pong"}),
    );
    assert_eq!(
        out.summary,
        "Animation \"run\": 4 frames from column 0, row 0, 440 ms in all, speed 200%, ping-pong"
    );
    // Ping-pong plays 0 1 2 3 2 1, each at half its time.
    assert_eq!(out.data.unwrap()["round_ms"], 40 + 40 + 40 + 100 + 40 + 40);
    let e = err(
        &mut s,
        "set_animation",
        json!({"name": "run", "x": 2, "y": 0}),
    );
    assert!(e.contains("run past the last slot"), "{e}");

    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().animations()[0].name, "walk");
    ok(&mut s, "delete_animation", json!({"name": "walk"}));
    assert!(s.document().animations().is_empty());
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));
    assert!(s.document().animations().is_empty());
    assert_eq!(row(&s), "11223300", "animations change no pixels");
}

#[test]
fn frames_move_with_their_pixels_links_and_times() {
    let mut s = strip(3);
    ok(
        &mut s,
        "add_animation",
        json!({"name": "a", "x": 0, "y": 0, "frames": 3}),
    );
    ok(
        &mut s,
        "set_animation",
        json!({"name": "a", "frame": 2, "frame_time": 300}),
    );
    // The first frame shows a tile, so its link moves too.
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));

    ok(
        &mut s,
        "move_frame",
        json!({"name": "a", "from": 2, "to": 0}),
    );
    assert_eq!(row(&s), "33112200");
    assert_eq!(s.document().animations()[0].times, vec![300, 100, 100]);
    let layer = &s.document().layers()[0];
    assert!(layer.slot(0).is_none() && layer.slot(1).is_some());

    ok(&mut s, "insert_frame", json!({"name": "a", "frame": 1}));
    assert_eq!(row(&s), "33001122");
    assert_eq!(s.document().animations()[0].len(), 4);
    // At the last slot there is, the canvas grows a tile to make room, in
    // the same undo step.
    let grew = ok(&mut s, "insert_frame", json!({"name": "a"}));
    assert!(grew.summary.contains("grew to 10x2"), "{}", grew.summary);
    assert_eq!(row(&s), "3300112200");
    assert_eq!(s.document().animations()[0].len(), 5);
    ok(&mut s, "duplicate_frame", json!({"name": "a", "frame": 0}));
    assert_eq!(row(&s), "333300112200");
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));
    assert_eq!(row(&s), "33001122");
    assert_eq!(s.document().width(), 8);

    ok(&mut s, "delete_frame", json!({"name": "a", "frame": 0}));
    assert_eq!(row(&s), "00112200");
    assert_eq!(s.document().animations()[0].times, vec![100, 100, 100]);
    assert!(s.document().layers()[0].slot(1).is_some());

    ok(&mut s, "duplicate_frame", json!({"name": "a", "frame": 1}));
    assert_eq!(row(&s), "00111122");
    let layer = &s.document().layers()[0];
    assert_eq!(layer.slot(1), layer.slot(2), "the copy keeps the link");

    // Each was one undo step.
    for expected in ["00112200", "33001122", "33112200", "11223300"] {
        ok(&mut s, "undo", json!({}));
        assert_eq!(row(&s), expected);
    }
    assert_eq!(s.document().animations()[0].times, vec![100, 100, 300]);
}

#[test]
fn a_frame_is_only_added_into_an_empty_slot() {
    let mut s = strip(4);
    ok(
        &mut s,
        "add_animation",
        json!({"name": "a", "x": 0, "y": 0, "frames": 2}),
    );
    let e = err(&mut s, "insert_frame", json!({"name": "a"}));
    assert!(e.contains("is not empty"), "{e}");
    let e = err(&mut s, "delete_frame", json!({"name": "a", "frame": 5}));
    assert!(e.contains("there is no frame 5"), "{e}");
    ok(&mut s, "delete_frame", json!({"name": "a", "frame": 1}));
    let e = err(&mut s, "delete_frame", json!({"name": "a", "frame": 0}));
    assert!(e.contains("only one frame"), "{e}");
    assert_eq!(row(&s), "11003344");
}

#[test]
fn animations_are_saved_and_follow_the_canvas() {
    let mut s = strip(2);
    ok(
        &mut s,
        "add_animation",
        json!({"name": "a", "x": 2, "y": 0, "frames": 2, "direction": "reverse"}),
    );
    ok(
        &mut s,
        "set_animation",
        json!({"name": "a", "frame": 1, "frame_time": 250, "speed": 50}),
    );
    let doc = file::from_bytes(&file::to_bytes(s.document()).unwrap()).unwrap();
    assert_eq!(doc.animations(), s.document().animations());

    // Two slots more on the left: the animation moves with its frames.
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 12, "height": 2, "anchor": "right"}),
    );
    assert_eq!(s.document().animations()[0].start, 3);
    // Cut so the run no longer fits: it goes.
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 8, "height": 2, "anchor": "left"}),
    );
    assert!(s.document().animations().is_empty());
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().animations()[0].start, 3);
    // A new tile size leaves no slots to name.
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 4, "tile_height": 2}),
    );
    assert!(s.document().animations().is_empty());
}

#[test]
fn animations_export_as_gif_frames_and_a_sheet() {
    let mut s = strip(3);
    ok(
        &mut s,
        "add_animation",
        json!({"name": "walk cycle", "x": 0, "y": 0, "frames": 3, "direction": "ping_pong"}),
    );
    ok(
        &mut s,
        "add_animation",
        json!({"name": "idle", "x": 6, "y": 0, "frames": 1}),
    );
    let dir = scratch("export");

    let gif = dir.join("walk.gif");
    ok(
        &mut s,
        "export_gif",
        json!({"path": gif.to_str().unwrap(), "name": "walk cycle", "scale": 3}),
    );
    let bytes = std::fs::read(&gif).unwrap();
    assert!(bytes.starts_with(b"GIF89a"));
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        6,
        "2 pixels at scale 3"
    );

    let frames = dir.join("frames");
    let out = ok(
        &mut s,
        "export_frames",
        json!({"folder": frames.to_str().unwrap(), "name": "walk cycle"}),
    );
    assert!(
        out.summary
            .contains("walk_cycle-00.png to walk_cycle-02.png"),
        "{}",
        out.summary
    );
    assert!(frames.join("walk_cycle-02.png").exists());

    let sheet = dir.join("sheet.png");
    ok(
        &mut s,
        "export_sheet",
        json!({"path": sheet.to_str().unwrap(), "scale": 2}),
    );
    let picture = ochre_core::file::read_reference(&sheet).unwrap();
    assert_eq!(
        (picture.width, picture.height),
        (12, 8),
        "3 frames across, 2 rows"
    );
    let text = std::fs::read_to_string(dir.join("sheet.json")).unwrap();
    let j: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(j["image"], "sheet.png");
    assert_eq!(j["frame_width"], 4);
    assert_eq!(j["animations"][0]["order"], json!([0, 1, 2, 1]));
    assert_eq!(
        j["animations"][1]["frames"][0],
        json!({"x": 0, "y": 4, "width": 4, "height": 4, "duration": 100})
    );

    let out = ok(
        &mut s,
        "view_animation",
        json!({"name": "walk cycle", "zoom": 4, "gif": true}),
    );
    let image = out.image.as_ref().unwrap();
    assert_eq!((image.width, image.height), (3 * 8 + 2 * 4, 8));
    assert!(out.gif.as_ref().unwrap().starts_with(b"GIF89a"));
    assert_eq!(
        out.to_json()["gif"]["bytes"],
        out.gif.as_ref().unwrap().len()
    );

    let e = err(
        &mut s,
        "export_gif",
        json!({"path": "x.gif", "name": "nope"}),
    );
    assert!(e.contains("there are: walk cycle, idle"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_full_canvas_of_rows_grows_a_row_for_a_frame() {
    // Two rows of two 2x2 slots, the animation filling all four.
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 4, "height": 4, "tile_width": 2, "tile_height": 2, "frames": 4}),
    );
    ok(
        &mut s,
        "rect",
        json!({"x": 2, "y": 2, "width": 2, "height": 2, "color": 5, "filled": true}),
    );
    ok(
        &mut s,
        "duplicate_frame",
        json!({"name": "Animation 1", "frame": 3}),
    );
    let d = s.document();
    assert_eq!(
        (d.width(), d.height()),
        (4, 6),
        "a row taller; slots keep their numbers"
    );
    assert_eq!(
        d.animations()[0].slots().collect::<Vec<_>>(),
        vec![0, 1, 2, 3, 4]
    );
    assert_eq!(d.get(0, 4), Some(5), "the copy is in the new row");
}

#[test]
fn a_new_animated_sprite_has_its_frames_named() {
    let mut s = Session::default();
    let made = ok(
        &mut s,
        "new_document",
        json!({"width": 64, "height": 16, "tile_width": 16, "tile_height": 16, "frames": 4}),
    );
    assert!(
        made.summary.contains("animated sprite of 4 frames"),
        "{}",
        made.summary
    );
    let a = &s.document().animations()[0];
    assert_eq!((a.name.as_str(), a.start, a.len()), ("Animation 1", 0, 4));
    assert_eq!(
        s.history().undo_depth(),
        0,
        "the animation comes with the new document"
    );

    let e = err(
        &mut s,
        "new_document",
        json!({"width": 32, "height": 16, "frames": 2}),
    );
    assert!(e.contains("tile_width"), "{e}");
    let e = err(
        &mut s,
        "new_document",
        json!({"width": 32, "height": 16, "tile_width": 16, "tile_height": 16, "frames": 3}),
    );
    assert!(e.contains("48x16"), "{e}");
}

#[test]
fn a_copied_frame_pastes_over_another_with_its_layers_and_links() {
    let mut s = strip(3);
    ok(&mut s, "add_layer", json!({}));
    // Layer 2 draws a pixel over the first frame only.
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 7}));
    ok(&mut s, "select_layer", json!({"layer": 0}));
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "add_animation",
        json!({"name": "a", "x": 0, "y": 0, "frames": 2}),
    );
    ok(
        &mut s,
        "add_animation",
        json!({"name": "b", "x": 4, "y": 0, "frames": 2}),
    );

    // Nothing copied yet: nothing happens, and it says so.
    let steps = s.history().undo_labels().count();
    let e = err(&mut s, "paste_frame", json!({"name": "b", "frame": 1}));
    assert!(e.contains("nothing to paste"), "{e}");
    assert_eq!(s.history().undo_labels().count(), steps);
    assert_eq!(row(&s), "11223300");

    // Frame 0 of "a" over frame 1 of "b", across animations.
    ok(&mut s, "copy_frame", json!({"name": "a", "frame": 0}));
    let out = ok(&mut s, "paste_frame", json!({"name": "b", "frame": 1}));
    assert!(out.summary.contains("1 tile link kept"), "{}", out.summary);
    assert_eq!(row(&s), "11223311");
    let d = s.document();
    assert_eq!(
        d.layers()[0].slot(3),
        d.layers()[0].slot(0),
        "the link came too"
    );
    assert!(d.layers()[0].slot(3).is_some());
    let top = &d.layers()[1];
    assert_eq!(top.pixels()[8 + 7], 7, "every layer came");
    assert_eq!(s.history().undo_labels().next_back(), Some("Paste frame"));

    // Undo puts the frame back; pasting again where it already shows
    // changes nothing.
    ok(&mut s, "undo", json!({}));
    assert_eq!(row(&s), "11223300");
    assert!(s.document().layers()[0].slot(3).is_none());
    ok(&mut s, "paste_frame", json!({"name": "b", "frame": 1}));
    let again = ok(&mut s, "paste_frame", json!({"name": "b", "frame": 1}));
    assert!(
        again.summary.contains("nothing changed"),
        "{}",
        again.summary
    );
}

#[test]
fn a_pasted_link_goes_free_when_its_tile_changed() {
    let mut s = strip(2);
    ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
    ok(
        &mut s,
        "add_animation",
        json!({"name": "a", "x": 0, "y": 0, "frames": 3}),
    );
    ok(&mut s, "copy_frame", json!({"name": "a", "frame": 0}));
    // Redraw the tile: the copy still shows the old pixels.
    ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 2, "height": 2, "color": 5, "filled": true}),
    );
    let out = ok(&mut s, "paste_frame", json!({"name": "a", "frame": 2}));
    assert!(!out.summary.contains("link"), "{}", out.summary);
    assert_eq!(row(&s), "55221100");
    assert!(s.document().layers()[0].slot(2).is_none());
    // A frame of another size does not paste.
    let mut other = Session::default();
    ok(&mut other, "new_document", json!({"width": 8, "height": 4}));
    ok(
        &mut other,
        "set_tile_grid",
        json!({"tile_width": 4, "tile_height": 4}),
    );
    ok(
        &mut other,
        "add_animation",
        json!({"name": "x", "x": 0, "y": 0, "frames": 2}),
    );
    other.set_frame_clip(s.frame_clip().cloned());
    let e = err(&mut other, "paste_frame", json!({"name": "x", "frame": 0}));
    assert!(e.contains("2x2") && e.contains("4x4"), "{e}");
}

#[test]
fn a_sheet_wraps_each_animation_to_columns() {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 16, "height": 4}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    ok(
        &mut s,
        "add_animation",
        json!({"name": "walk", "x": 0, "y": 0, "frames": 5}),
    );
    ok(
        &mut s,
        "add_animation",
        json!({"name": "idle", "x": 0, "y": 2, "frames": 2}),
    );
    let dir = scratch("columns");
    let sheet = dir.join("sheet.png");
    ok(
        &mut s,
        "export_sheet",
        json!({"path": sheet.to_str().unwrap(), "columns": 3}),
    );
    let picture = ochre_core::file::read_reference(&sheet).unwrap();
    // walk: 3 + 2 frames on two rows; idle: one row.
    assert_eq!((picture.width, picture.height), (6, 6));
    let j: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("sheet.json")).unwrap()).unwrap();
    assert_eq!(j["columns"], 3);
    let place = |a: usize, f: usize| {
        let fr = &j["animations"][a]["frames"][f];
        (fr["x"].as_u64().unwrap(), fr["y"].as_u64().unwrap())
    };
    assert_eq!(place(0, 2), (4, 0));
    assert_eq!(place(0, 3), (0, 2), "the fourth frame wraps");
    assert_eq!(place(1, 0), (0, 4), "the next animation starts a row");
    // More columns than frames: as wide as the longest animation.
    ok(
        &mut s,
        "export_sheet",
        json!({"path": sheet.to_str().unwrap(), "columns": 50}),
    );
    let picture = ochre_core::file::read_reference(&sheet).unwrap();
    assert_eq!((picture.width, picture.height), (10, 4));
    let _ = std::fs::remove_dir_all(&dir);
}
