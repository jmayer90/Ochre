//! Commands run through a session the way the runner and MCP run them: by
//! name, with JSON arguments.

use ochre_core::session::FloatSource;
use ochre_core::{Blend, Bounds, Error, Ink, LayerProps, Outcome, Session, TipShape};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// The canvas as rows of digits (indices 0 to 9), for comparing pictures.
fn picture(s: &Session) -> String {
    let d = s.document();
    d.pixels()
        .chunks(d.width() as usize)
        .map(|row| row.iter().map(|i| char::from(b'0' + i)).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

fn small(w: u32, h: u32) -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": w, "height": h}));
    s
}

#[test]
fn draw_then_undo_and_redo() {
    let mut s = small(4, 3);
    let out = ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 4, "height": 3, "color": 1}),
    );
    assert_eq!(out.summary, "Rectangle: 10 pixels changed");
    assert_eq!(picture(&s), "1111 1001 1111");

    ok(&mut s, "fill", json!({"x": 1, "y": 1, "color": 6}));
    assert_eq!(picture(&s), "1111 1661 1111");

    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid fill");
    assert_eq!(picture(&s), "1111 1001 1111");
    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid rectangle");
    assert_eq!(picture(&s), "0000 0000 0000");
    assert!(run(&mut s, "undo", json!({})).is_err());

    ok(&mut s, "redo", json!({}));
    ok(&mut s, "redo", json!({}));
    assert_eq!(picture(&s), "1111 1661 1111");
    assert!(run(&mut s, "redo", json!({})).is_err());
}

#[test]
fn history_lists_steps_and_jumps_several_at_once() {
    let mut s = small(4, 1);
    for x in 0..4 {
        ok(
            &mut s,
            "pixels",
            json!({"points": [[x, 0]], "color": x + 1}),
        );
    }
    ok(&mut s, "undo", json!({}));
    let h = ok(&mut s, "history", json!({})).data.unwrap();
    assert_eq!(h["undo"], json!(["Pixels", "Pixels", "Pixels"]));
    assert_eq!(h["redo"], json!(["Pixels"]));

    let out = ok(&mut s, "undo", json!({"steps": 2}));
    assert_eq!(out.summary, "Undid 2 steps, back to before pixels");
    assert_eq!(picture(&s), "1000");
    // Asking for more than there are stops at the start.
    ok(&mut s, "undo", json!({"steps": 10}));
    assert_eq!(picture(&s), "0000");
    assert!(run(&mut s, "undo", json!({"steps": 2})).is_err());
    let out = ok(&mut s, "redo", json!({"steps": 3}));
    assert_eq!(out.summary, "Redid 3 steps, up to pixels");
    assert_eq!(picture(&s), "1230");
    assert_eq!(s.history().undo_labels().len(), 3);
    assert_eq!(s.history().redo_labels().next(), Some("Pixels"));
}

#[test]
fn a_recovered_document_is_unsaved_and_keeps_its_path() {
    let mut s = small(2, 1);
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 3}));
    let doc = s.document().clone();
    let r = Session::recovered(doc, Some("art/lantern.ochre".into()), None);
    assert!(r.has_unsaved_changes());
    assert_eq!(r.name(), "lantern.ochre");
    assert_eq!(picture(&r), "03");
    let r = Session::recovered(s.document().clone(), None, Some("sky.png".into()));
    assert_eq!(r.file_name(), "sky.ochre");
}

#[test]
fn a_new_edit_clears_redo() {
    let mut s = small(2, 1);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 2}));
    assert!(run(&mut s, "redo", json!({})).is_err());
    assert_eq!(picture(&s), "02");
}

#[test]
fn edits_report_what_changed() {
    let mut s = small(4, 4);
    let out = ok(
        &mut s,
        "line",
        json!({"x0": -2, "y0": 1, "x1": 2, "y1": 1, "color": 1}),
    );
    let c = out.change.unwrap();
    assert_eq!((c.changed, c.outside), (3, 2));
    let b = c.bounds.unwrap();
    assert_eq!((b.x, b.y, b.width, b.height), (0, 1, 3, 1));
    assert_eq!(out.summary, "Line: 3 pixels changed, 2 outside the canvas");

    let json = out.to_json();
    assert_eq!(json["ok"], json!(true));
    assert_eq!(
        json["bounds"],
        json!({"x": 0, "y": 1, "width": 3, "height": 1})
    );
}

#[test]
fn an_edit_that_changes_nothing_adds_no_undo_step() {
    let mut s = small(2, 2);
    let out = ok(&mut s, "fill", json!({"x": 0, "y": 0, "color": 0}));
    assert_eq!(out.summary, "Fill: nothing changed");
    assert_eq!(s.history().undo_depth(), 0);
}

#[test]
fn off_palette_colours_are_refused() {
    let mut s = small(2, 2);
    let err = run(&mut s, "pixels", json!({"points": [[0, 0]], "color": 16})).unwrap_err();
    assert_eq!(
        err.to_string(),
        "colour 16 is not in the palette, which has colours 0 to 15"
    );
    assert_eq!(picture(&s), "00 00");
}

#[test]
fn transaction_is_one_undo_step() {
    let mut s = small(3, 1);
    ok(&mut s, "begin_transaction", json!({"name": "Dots"}));
    let out = ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    assert_eq!(
        out.summary,
        "Pixels: 1 pixel changed (in transaction \"Dots\")"
    );
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 2}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 3}));
    ok(&mut s, "set_color", json!({"index": 3, "hex": "#123456"}));
    assert!(
        run(&mut s, "undo", json!({})).is_err(),
        "undo is refused mid-transaction"
    );
    assert!(run(&mut s, "begin_transaction", json!({"name": "Again"})).is_err());
    let out = ok(&mut s, "end_transaction", json!({}));
    assert_eq!(
        out.summary,
        "Transaction \"Dots\" ended: 4 edits, one undo step"
    );
    assert_eq!(picture(&s), "320");
    assert_eq!(s.history().undo_depth(), 1);

    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid dots");
    assert_eq!(picture(&s), "000");
    assert_eq!(s.document().palette().colors()[3].to_hex(), "#808080");
    ok(&mut s, "redo", json!({}));
    assert_eq!(picture(&s), "320");
    assert_eq!(s.document().palette().colors()[3].to_hex(), "#123456");
}

#[test]
fn empty_transaction_adds_no_undo_step() {
    let mut s = small(1, 1);
    ok(&mut s, "begin_transaction", json!({"name": "Nothing"}));
    let out = ok(&mut s, "end_transaction", json!({}));
    assert!(out.summary.contains("no undo step"));
    assert!(run(&mut s, "end_transaction", json!({})).is_err());
    assert_eq!(s.history().undo_depth(), 0);
}

#[test]
fn contiguous_and_global_fill() {
    let mut s = small(5, 3);
    // A wall down the middle splits the canvas in two.
    ok(
        &mut s,
        "line",
        json!({"x0": 2, "y0": 0, "x1": 2, "y1": 2, "color": 1}),
    );
    ok(&mut s, "fill", json!({"x": 0, "y": 0, "color": 6}));
    assert_eq!(picture(&s), "66100 66100 66100");
    ok(
        &mut s,
        "fill",
        json!({"x": 4, "y": 2, "color": 6, "contiguous": false}),
    );
    assert_eq!(picture(&s), "66166 66166 66166");
    assert!(run(&mut s, "fill", json!({"x": 5, "y": 0, "color": 1})).is_err());
}

#[test]
fn fill_follows_side_neighbours_only() {
    let mut s = small(3, 3);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[1, 0], [0, 1], [2, 1], [1, 2]], "color": 1}),
    );
    ok(&mut s, "fill", json!({"x": 0, "y": 0, "color": 2}));
    assert_eq!(picture(&s), "210 101 010");
}

#[test]
fn palette_changes_are_checked_and_undoable() {
    let mut s = small(2, 1);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 5}));
    let err = run(
        &mut s,
        "set_palette",
        json!({"colors": ["#000000", "#ffffff"]}),
    )
    .unwrap_err();
    assert!(err.to_string().contains("uses colour 5"), "{err}");
    ok(
        &mut s,
        "set_palette",
        json!({"colors": ["#00000000", "#111111", "#222222", "#333333", "#444444", "#555555"]}),
    );
    assert_eq!(s.document().palette().len(), 6);
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().palette().len(), 16);
}

#[test]
fn info_and_read_pixels() {
    let mut s = small(3, 2);
    ok(&mut s, "pixels", json!({"points": [[2, 1]], "color": 7}));
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["width"], json!(3));
    assert_eq!(info["palette"][0], json!("#00000000"));
    assert_eq!(info["undo"], json!({"next": "Pixels", "depth": 1}));
    assert_eq!(info["transaction"], Value::Null);

    let read = ok(&mut s, "read_pixels", json!({})).data.unwrap();
    assert_eq!(read["rows"], json!([[0, 0, 0], [0, 0, 7]]));
    let read = ok(
        &mut s,
        "read_pixels",
        json!({"x": 1, "y": 1, "width": 2, "height": 1}),
    )
    .data
    .unwrap();
    assert_eq!(read["rows"], json!([[0, 7]]));
    assert!(
        run(
            &mut s,
            "read_pixels",
            json!({"x": 2, "y": 1, "width": 2, "height": 1})
        )
        .is_err()
    );
}

#[test]
fn view_returns_an_image() {
    let mut s = small(16, 16);
    let out = ok(&mut s, "view", json!({}));
    let img = out.image.unwrap();
    assert_eq!((img.width, img.height), (256, 256));
    let out = ok(
        &mut s,
        "view",
        json!({"zoom": 4, "x": 0, "y": 0, "width": 4, "height": 2, "grid": true}),
    );
    let img = out.image.unwrap();
    assert_eq!((img.width, img.height), (16, 8));
}

#[test]
fn export_writes_a_png() {
    let mut s = small(4, 4);
    ok(
        &mut s,
        "ellipse",
        json!({"x": 0, "y": 0, "width": 4, "height": 4, "color": 6, "filled": true}),
    );
    let dir = std::env::temp_dir().join(format!("ochre-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("circle.png");
    let out = ok(
        &mut s,
        "export_png",
        json!({"path": path.to_str().unwrap(), "scale": 2}),
    );
    assert!(
        out.summary.starts_with("Exported 8x8 at scale 2"),
        "{}",
        out.summary
    );
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn new_document_is_refused_mid_transaction() {
    let mut s = small(2, 2);
    ok(&mut s, "begin_transaction", json!({"name": "T"}));
    assert!(run(&mut s, "new_document", json!({"width": 4, "height": 4})).is_err());
}

#[test]
fn edits_can_return_a_view() {
    let mut s = small(8, 8);
    let out = ok(
        &mut s,
        "line",
        json!({"x0": 0, "y0": 0, "x1": 7, "y1": 7, "color": 1, "view": true}),
    );
    assert_eq!(out.change.unwrap().changed, 8);
    let img = out.image.as_ref().unwrap();
    assert_eq!((img.width, img.height), (128, 128));
    assert_eq!(out.to_json()["image"], json!({"width": 128, "height": 128}));
    let out = ok(&mut s, "undo", json!({"view": false}));
    assert!(out.image.is_none());
    assert!(
        run(
            &mut s,
            "fill",
            json!({"x": 0, "y": 0, "color": 1, "view": 1})
        )
        .is_err()
    );
    // Only commands that change the canvas take it.
    assert!(run(&mut s, "info", json!({"view": true})).is_err());
}

// ----- Layers -----

/// Every layer as rows of digits, bottom first: "L0: 12 34 | L1: ...".
fn layers(s: &Session) -> String {
    let d = s.document();
    d.layers()
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let rows: Vec<String> = l
                .pixels()
                .chunks(d.width() as usize)
                .map(|r| r.iter().map(|i| char::from(b'0' + i)).collect())
                .collect();
            format!("L{i}: {}", rows.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn drawing_goes_to_the_current_layer() {
    let mut s = small(3, 1);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    let out = ok(&mut s, "add_layer", json!({}));
    assert_eq!(out.summary, "Added layer 1 \"Layer 2\", now current");
    ok(&mut s, "pixels", json!({"points": [[2, 0]], "color": 2}));
    assert_eq!(layers(&s), "L0: 100 | L1: 002");
    ok(&mut s, "select_layer", json!({"layer": 0}));
    ok(&mut s, "fill", json!({"x": 1, "y": 0, "color": 3}));
    assert_eq!(layers(&s), "L0: 133 | L1: 002");
    let read = ok(&mut s, "read_pixels", json!({})).data.unwrap();
    assert_eq!(read["rows"], json!([[1, 3, 3]]));
    // Undo takes back the fill, then the pixel on layer 1, then the layer.
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));
    assert_eq!(layers(&s), "L0: 100 | L1: 000");
    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid add layer");
    assert_eq!(layers(&s), "L0: 100");
    assert_eq!(s.document().current_layer(), 0);
}

#[test]
fn selecting_a_layer_is_not_an_undo_step() {
    let mut s = small(1, 1);
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "select_layer", json!({"layer": 0}));
    assert_eq!(s.history().undo_depth(), 1);
    assert!(run(&mut s, "select_layer", json!({"layer": 2})).is_err());
}

#[test]
fn delete_and_undo_restore_layer_and_selection() {
    let mut s = small(2, 1);
    ok(&mut s, "add_layer", json!({"name": "Middle"}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 4}));
    ok(&mut s, "add_layer", json!({"name": "Top"}));
    ok(&mut s, "select_layer", json!({"layer": 1}));
    let out = ok(&mut s, "delete_layer", json!({}));
    assert_eq!(
        out.summary,
        "Deleted layer 1 \"Middle\"; layer 0 \"Layer 1\" is current"
    );
    assert_eq!(s.document().layers().len(), 2);
    ok(&mut s, "undo", json!({}));
    assert_eq!(layers(&s), "L0: 00 | L1: 40 | L2: 00");
    assert_eq!(s.document().current_layer(), 1);
    assert_eq!(s.document().layers()[1].props.name, "Middle");

    // Deleting the top layer while it is current leaves the one below current.
    ok(&mut s, "delete_layer", json!({"layer": 2}));
    assert_eq!(s.document().current_layer(), 1);
    ok(&mut s, "delete_layer", json!({}));
    assert!(
        run(&mut s, "delete_layer", json!({})).is_err(),
        "the last layer stays"
    );
}

#[test]
fn merge_down_keeps_lower_pixels_under_transparent_ones() {
    let mut s = small(3, 1);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0]], "color": 1}),
    );
    ok(&mut s, "add_layer", json!({"name": "Ink"}));
    ok(
        &mut s,
        "pixels",
        json!({"points": [[1, 0], [2, 0]], "color": 2}),
    );
    assert!(run(&mut s, "merge_down", json!({"layer": 0})).is_err());
    let out = ok(&mut s, "merge_down", json!({}));
    assert_eq!(
        out.summary,
        "Merged \"Ink\" down into \"Layer 1\": 2 pixels changed"
    );
    assert_eq!(layers(&s), "L0: 122");
    assert_eq!(s.document().current_layer(), 0);
    ok(&mut s, "undo", json!({}));
    assert_eq!(layers(&s), "L0: 110 | L1: 022");
    assert_eq!(s.document().current_layer(), 1);
}

#[test]
fn move_layer_keeps_the_current_layer_selected() {
    let mut s = small(1, 1);
    ok(&mut s, "set_layer", json!({"name": "A"}));
    ok(&mut s, "add_layer", json!({"name": "B"}));
    ok(&mut s, "add_layer", json!({"name": "C"}));
    ok(&mut s, "select_layer", json!({"layer": 1}));
    ok(&mut s, "move_layer", json!({"layer": 0, "to": 2}));
    let names: Vec<&str> = s
        .document()
        .layers()
        .iter()
        .map(|l| l.props.name.as_str())
        .collect();
    assert_eq!(names, ["B", "C", "A"]);
    assert_eq!(s.document().current_layer(), 0, "B is still current");
    ok(&mut s, "undo", json!({}));
    let names: Vec<&str> = s
        .document()
        .layers()
        .iter()
        .map(|l| l.props.name.as_str())
        .collect();
    assert_eq!(names, ["A", "B", "C"]);
    assert_eq!(s.document().current_layer(), 1);
}

#[test]
fn layer_settings_change_the_view_and_undo() {
    let mut s = small(1, 1);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 5})); // white
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1})); // black
    let px = |s: &mut Session| {
        let img = ok(s, "view", json!({"zoom": 1})).image.unwrap();
        img.rgba[..3].to_vec()
    };
    assert_eq!(px(&mut s), [0, 0, 0]);
    ok(&mut s, "set_layer", json!({"visible": false}));
    assert_eq!(px(&mut s), [255, 255, 255]);
    ok(
        &mut s,
        "set_layer",
        json!({"visible": true, "opacity": 128}),
    );
    let grey = px(&mut s)[0];
    assert!((126..=129).contains(&grey), "{grey}");
    assert!(run(&mut s, "set_layer", json!({})).is_err());
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));
    assert_eq!(px(&mut s), [0, 0, 0]);
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(
        info["layers"][1],
        json!({"index": 1, "name": "Layer 2", "visible": true, "opacity": 255, "blend": "normal", "solo": false, "mute": false, "group": null})
    );
}

#[test]
fn mixed_transaction_undoes_and_redoes_exactly() {
    let mut s = small(4, 3);
    ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 4, "height": 3, "color": 1}),
    );
    ok(&mut s, "add_layer", json!({"name": "Paint"}));
    ok(&mut s, "fill", json!({"x": 0, "y": 0, "color": 6}));
    let before = s.document().clone();

    ok(&mut s, "begin_transaction", json!({"name": "Rework"}));
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 2}));
    ok(&mut s, "duplicate_layer", json!({}));
    ok(&mut s, "set_color", json!({"index": 2, "hex": "#abcdef"}));
    ok(
        &mut s,
        "line",
        json!({"x0": 0, "y0": 2, "x1": 3, "y1": 2, "color": 0}),
    );
    ok(&mut s, "move_layer", json!({"to": 0}));
    ok(&mut s, "set_layer", json!({"layer": 1, "visible": false}));
    ok(&mut s, "merge_down", json!({"layer": 2}));
    ok(&mut s, "delete_layer", json!({"layer": 0}));
    ok(&mut s, "add_layer", json!({}));
    ok(
        &mut s,
        "ellipse",
        json!({"x": 0, "y": 0, "width": 4, "height": 3, "color": 3, "filled": true}),
    );
    let out = ok(&mut s, "end_transaction", json!({}));
    assert!(out.summary.contains("one undo step"), "{}", out.summary);
    let after = s.document().clone();
    assert_ne!(before, after);

    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document(), &before);
    ok(&mut s, "redo", json!({}));
    assert_eq!(s.document(), &after);
}

// ----- Files -----

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ochre-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn save_and_open_round_trip() {
    let dir = temp_dir("save");
    let path = dir.join("art.ochre");
    let p = path.to_str().unwrap();
    let mut s = small(5, 4);
    ok(
        &mut s,
        "set_palette",
        json!({"colors": ["#00000000", "#123456", "#abcdef80"]}),
    );
    ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 5, "height": 4, "color": 1}),
    );
    ok(&mut s, "add_layer", json!({"name": "Glass"}));
    ok(
        &mut s,
        "ellipse",
        json!({"x": 1, "y": 1, "width": 3, "height": 2, "color": 2, "filled": true}),
    );
    ok(&mut s, "set_layer", json!({"opacity": 99}));
    assert!(s.has_unsaved_changes());
    assert!(run(&mut s, "save", json!({})).is_err(), "no path yet");

    let out = ok(&mut s, "save", json!({"path": p}));
    assert!(
        out.summary.starts_with(&format!("Saved {p} (")),
        "{}",
        out.summary
    );
    assert!(!s.has_unsaved_changes());
    assert!(!dir.join("art.ochre.tmp").exists());
    let saved = s.document().clone();

    let mut t = Session::default();
    let out = ok(&mut t, "open", json!({"path": p}));
    assert_eq!(
        out.summary,
        format!("Opened {p}: 5x4, 2 layers, 3 colours; undo history cleared")
    );
    assert_eq!(t.document(), &saved);
    assert_eq!(t.path(), Some(path.as_path()));
    assert!(run(&mut t, "undo", json!({})).is_err());

    // Saving again without a path goes back to the same file.
    ok(&mut t, "pixels", json!({"points": [[0, 0]], "color": 2}));
    assert!(t.has_unsaved_changes());
    ok(&mut t, "save", json!({}));
    let mut u = Session::default();
    ok(&mut u, "open", json!({"path": p}));
    assert_eq!(u.document().current_layer(), 1);
    assert_eq!(u.document().pixels()[0], 2);
    let info = ok(&mut u, "info", json!({})).data.unwrap();
    assert_eq!(info["path"], json!(p));
    assert_eq!(info["unsaved_changes"], json!(false));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn opening_bad_files_explains_why() {
    let dir = temp_dir("bad");
    let mut s = small(2, 2);
    let missing = dir.join("missing.ochre");
    let err = run(&mut s, "open", json!({"path": missing.to_str().unwrap()})).unwrap_err();
    assert!(err.to_string().starts_with("could not read"), "{err}");
    let junk = dir.join("junk.ochre");
    std::fs::write(&junk, b"hello").unwrap();
    let err = run(&mut s, "open", json!({"path": junk.to_str().unwrap()})).unwrap_err();
    assert!(err.to_string().contains("not a readable zip"), "{err}");
    // A failed open leaves the document alone.
    assert_eq!((s.document().width(), s.document().height()), (2, 2));
    std::fs::remove_dir_all(&dir).unwrap();
}

// Drawing by hand: brushes and live strokes.

#[test]
fn brushes_have_a_size_and_shape() {
    let mut s = small(5, 5);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[2, 2]], "color": 1, "size": 3}),
    );
    assert_eq!(picture(&s), "00000 00100 01110 00100 00000");
    ok(
        &mut s,
        "pixels",
        json!({"points": [[2, 2]], "color": 2, "size": 3, "shape": "square"}),
    );
    assert_eq!(picture(&s), "00000 02220 02220 02220 00000");
    let out = ok(
        &mut s,
        "stroke",
        json!({"points": [[0, 0], [4, 0]], "color": 3, "size": 2, "shape": "square"}),
    );
    assert_eq!(
        out.summary,
        "Stroke: 10 pixels changed, 2 outside the canvas"
    );
    assert_eq!(picture(&s), "33333 33333 02220 02220 00000");
    let bad = run(
        &mut s,
        "pixels",
        json!({"points": [[0, 0]], "color": 1, "shape": "star"}),
    )
    .unwrap_err();
    assert!(bad.to_string().contains("\"round\" or \"square\""), "{bad}");
    assert!(
        run(
            &mut s,
            "pixels",
            json!({"points": [[0, 0]], "color": 1, "size": 65})
        )
        .is_err()
    );
}

/// The one rectangle a small live edit reports changing.
fn one(rects: Vec<Bounds>) -> Bounds {
    assert_eq!(rects.len(), 1, "{rects:?}");
    rects[0]
}

/// Draws a stroke by hand through `points`, one sample at a time.
fn by_hand(s: &mut Session, points: &[(i32, i32)], ink: Ink, pixel_perfect: bool) -> Outcome {
    s.stroke_begin("Stroke", points[0], ink, pixel_perfect)
        .unwrap();
    for &p in &points[1..] {
        s.stroke_to(p);
    }
    s.commit_live().expect("a stroke was being drawn")
}

#[test]
fn a_stroke_by_hand_matches_the_stroke_command() {
    let samples = [(1, 1), (4, 2), (6, 6), (2, 7), (2, 7), (7, 0), (0, 4)];
    for (size, shape, pp) in [
        (1, "round", true),
        (1, "round", false),
        (3, "round", true),
        (4, "square", false),
    ] {
        let mut hand = small(9, 9);
        let ink = Ink {
            size,
            shape: TipShape::parse(shape).unwrap(),
            ..Ink::color(5)
        };
        let out = by_hand(&mut hand, &samples, ink, pp);

        let mut cmd = small(9, 9);
        let points: Vec<[i32; 2]> = samples.iter().map(|&(x, y)| [x, y]).collect();
        let expected = ok(
            &mut cmd,
            "stroke",
            json!({"points": points, "color": 5, "size": size, "shape": shape, "pixel_perfect": pp}),
        );
        assert_eq!(picture(&hand), picture(&cmd), "size {size} {shape} {pp}");
        assert_eq!(
            out.change.unwrap().changed,
            expected.change.unwrap().changed
        );
        assert_eq!(out.change.unwrap().bounds, expected.change.unwrap().bounds);
    }
}

#[test]
fn a_stroke_lands_as_it_goes_and_is_one_undo_step() {
    let mut s = small(6, 3);
    ok(&mut s, "pixels", json!({"points": [[2, 1]], "color": 4}));
    let first = s
        .stroke_begin("Stroke", (0, 1), Ink::color(1), true)
        .unwrap();
    let first = one(first);
    assert_eq!((first.x, first.y, first.width), (0, 1, 1));
    let next = one(s.stroke_to((5, 1)));
    assert_eq!((next.x, next.width), (1, 5));
    assert_eq!(picture(&s), "000000 111111 000000", "drawn before it ends");
    assert_eq!(s.stroke_at(), Some((5, 1)));
    assert_eq!(s.history().undo_depth(), 1, "not recorded yet");

    let out = s.commit_live().unwrap();
    assert_eq!(out.summary, "Stroke: 6 pixels changed");
    assert!(s.commit_live().is_none());
    assert_eq!(s.history().undo_depth(), 2);
    ok(&mut s, "undo", json!({}));
    assert_eq!(
        picture(&s),
        "000000 004000 000000",
        "the old pixel comes back"
    );
    ok(&mut s, "redo", json!({}));
    assert_eq!(picture(&s), "000000 111111 000000");
}

#[test]
fn pixel_perfect_puts_back_what_a_dropped_corner_covered() {
    let mut s = small(3, 3);
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 7}));
    s.stroke_begin("Stroke", (0, 0), Ink::color(1), true)
        .unwrap();
    s.stroke_to((1, 0));
    assert_eq!(picture(&s), "110 000 000");
    let changed = one(s.stroke_to((1, 1)));
    assert_eq!(
        picture(&s),
        "170 010 000",
        "the corner shows its colour again"
    );
    assert_eq!(
        (changed.x, changed.y, changed.width, changed.height),
        (1, 0, 1, 2)
    );
    let out = s.commit_live().unwrap();
    assert_eq!(out.change.unwrap().changed, 2);
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "070 000 000");
}

#[test]
fn any_other_edit_ends_the_stroke_first() {
    let mut s = small(4, 1);
    s.stroke_begin("Erase", (0, 0), Ink::color(2), true)
        .unwrap();
    s.stroke_to((1, 0));
    // Looking does not end it.
    ok(&mut s, "read_pixels", json!({}));
    assert_eq!(s.stroke_at(), Some((1, 0)));
    ok(&mut s, "pixels", json!({"points": [[3, 0]], "color": 3}));
    assert_eq!(s.stroke_at(), None);
    assert_eq!(s.history().can_undo(), Some("Pixels"));
    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid pixels");
    assert_eq!(ok(&mut s, "undo", json!({})).summary, "Undid erase");
    assert_eq!(picture(&s), "0000");
}

#[test]
fn a_stroke_off_the_canvas_draws_what_is_on_it() {
    let mut s = small(3, 3);
    let none = s
        .stroke_begin("Stroke", (-5, -5), Ink::color(1), true)
        .unwrap();
    assert!(none.is_empty());
    s.stroke_to((1, 1));
    s.stroke_to((9, 1));
    let out = s.commit_live().unwrap();
    // The line in from (-5, -5) crosses the corner on its way.
    assert_eq!(picture(&s), "100 011 000");
    assert_eq!(out.change.unwrap().changed, 3);
    assert!(
        s.stroke_begin("Stroke", (0, 0), Ink::color(200), true)
            .is_err()
    );
    assert!(s.stroke_at().is_none());
}

#[test]
fn the_owner_takes_over_an_open_transaction() {
    let mut s = small(3, 1);
    ok(&mut s, "begin_transaction", json!({"name": "Agent work"}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    assert_eq!(s.take_over().as_deref(), Some("Agent work"));
    assert_eq!(s.take_over(), None);
    by_hand(&mut s, &[(2, 0)], Ink::color(2), true);
    assert_eq!(
        s.history().undo_depth(),
        2,
        "the agent's step and the owner's"
    );
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "100");
}

// Shapes, fill, picker and colour replace.

#[test]
fn shapes_take_a_brush() {
    let mut s = small(7, 7);
    ok(
        &mut s,
        "line",
        json!({"x0": 1, "y0": 3, "x1": 5, "y1": 3, "color": 1, "size": 3, "shape": "square"}),
    );
    assert_eq!(
        picture(&s),
        "0000000 0000000 1111111 1111111 1111111 0000000 0000000"
    );
    let mut s = small(7, 7);
    let out = ok(
        &mut s,
        "rect",
        json!({"x": 1, "y": 1, "width": 5, "height": 5, "color": 2, "size": 2, "shape": "square"}),
    );
    assert_eq!(out.change.unwrap().changed, 6 * 6 - 4);
    assert_eq!(
        picture(&s),
        "0000000 0222222 0222222 0220022 0220022 0222222 0222222"
    );
    // Filled shapes keep their inside with a wide brush.
    let mut s = small(7, 7);
    ok(
        &mut s,
        "ellipse",
        json!({"x": 1, "y": 1, "width": 5, "height": 5, "color": 3, "filled": true, "size": 3}),
    );
    assert_eq!(s.document().get(3, 3), Some(3));
    assert_eq!(
        s.document().get(3, 0),
        Some(3),
        "the brush reaches past the box"
    );
}

#[test]
fn only_changes_one_colour() {
    let mut s = small(5, 1);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[1, 0], [3, 0]], "color": 2}),
    );
    let out = ok(
        &mut s,
        "line",
        json!({"x0": 0, "y0": 0, "x1": 4, "y1": 0, "color": 5, "only": 2}),
    );
    assert_eq!(picture(&s), "05050");
    assert_eq!(out.summary, "Line: 2 pixels changed");
    assert!(
        run(
            &mut s,
            "pixels",
            json!({"points": [[0, 0]], "color": 1, "only": 99})
        )
        .is_err()
    );

    // By hand too: the stroke passes over the 5s and changes only them.
    let ink = Ink {
        only: Some(5),
        ..Ink::color(7)
    };
    by_hand(&mut s, &[(0, 0), (4, 0), (0, 0)], ink, false);
    assert_eq!(picture(&s), "07070");
}

#[test]
fn pick_reads_the_current_or_the_top_layer() {
    let mut s = small(3, 1);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0]], "color": 4}),
    );
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 6}));
    let at = |s: &mut Session, x: i32, all: bool| {
        ok(s, "pick", json!({"x": x, "y": 0, "all_layers": all}))
            .data
            .unwrap()
    };
    assert_eq!(
        at(&mut s, 0, false)["index"],
        0,
        "the current layer is empty there"
    );
    assert_eq!(at(&mut s, 0, true)["index"], 4);
    assert_eq!(at(&mut s, 0, true)["layer"], 0);
    assert_eq!(at(&mut s, 1, true)["index"], 6);
    assert_eq!(at(&mut s, 2, true)["index"], 0);
    assert_eq!(at(&mut s, 2, true)["layer"], Value::Null);
    ok(&mut s, "set_layer", json!({"visible": false}));
    assert_eq!(at(&mut s, 1, true)["index"], 4, "hidden layers are skipped");
    let summary = ok(&mut s, "pick", json!({"x": 1, "y": 0, "all_layers": true})).summary;
    assert_eq!(summary, "Colour 4 #c0c0c0 at (1, 0) on layer 0 \"Layer 1\"");
    assert!(run(&mut s, "pick", json!({"x": 3, "y": 0})).is_err());
    assert_eq!(s.history().undo_depth(), 4, "picking is not an edit");
}

fn command(name: &str, args: Value) -> ochre_core::Command {
    ochre_core::Command::parse(name, args.as_object().unwrap()).unwrap()
}

#[test]
fn a_preview_follows_the_mouse_and_lands_as_the_command() {
    let mut s = small(6, 4);
    ok(&mut s, "pixels", json!({"points": [[5, 3]], "color": 9}));
    let rect = |w: u32, h: u32| {
        command(
            "rect",
            json!({"x": 1, "y": 0, "width": w, "height": h, "color": 2}),
        )
    };
    s.preview(&rect(5, 4)).unwrap();
    assert_eq!(picture(&s), "022222 020002 020002 022222");
    let changed = one(s.preview(&rect(2, 2)).unwrap());
    assert_eq!(
        picture(&s),
        "022000 022000 000000 000009",
        "the old preview is gone"
    );
    assert_eq!((changed.x, changed.width, changed.height), (1, 5, 4));
    let out = s.commit_live().unwrap();
    assert_eq!(out.summary, "Rectangle: 4 pixels changed");

    let mut cmd = small(6, 4);
    ok(&mut cmd, "pixels", json!({"points": [[5, 3]], "color": 9}));
    ok(
        &mut cmd,
        "rect",
        json!({"x": 1, "y": 0, "width": 2, "height": 2, "color": 2}),
    );
    assert_eq!(picture(&s), picture(&cmd));
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "000000 000000 000000 000009");
}

#[test]
fn a_cancelled_preview_leaves_no_trace() {
    let mut s = small(4, 1);
    s.preview(&command(
        "line",
        json!({"x0": 0, "y0": 0, "x1": 3, "y1": 0, "color": 1}),
    ))
    .unwrap();
    assert_eq!(picture(&s), "1111");
    let restored = one(s.cancel_live());
    assert_eq!(restored.width, 4);
    assert_eq!(picture(&s), "0000");
    assert!(s.commit_live().is_none());
    assert_eq!(s.history().undo_depth(), 0, "nothing was recorded");
}

#[test]
fn a_moving_preview_reports_only_what_changed() {
    // A 200-pixel line nudged one pixel down at its far end changes only
    // pixels near that end, and far-apart changes come back as separate
    // rectangles rather than one big box.
    let mut s = small(256, 256);
    let line = |y1: i32| {
        command(
            "line",
            json!({"x0": 0, "y0": 0, "x1": 200, "y1": y1, "color": 1}),
        )
    };
    s.preview(&line(100)).unwrap();
    let rects = s.preview(&line(101)).unwrap();
    let area: u32 = rects.iter().map(|b| b.width * b.height).sum();
    assert!(area < 201 * 102 / 4, "{rects:?}");
    // Each rectangle holds changed pixels only within its 32-pixel tiles.
    for b in &rects {
        assert!(b.width <= 256 && b.height <= 32, "{b:?}");
    }
    // The same preview again changes nothing.
    assert!(s.preview(&line(101)).unwrap().is_empty());
}

#[test]
fn new_documents_start_from_a_preset_palette() {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 8, "height": 8, "preset": "greys_4"}),
    );
    let hex = s.document().palette().to_hex_list();
    assert_eq!(
        hex,
        ["#00000000", "#000000", "#555555", "#aaaaaa", "#ffffff"]
    );
    let both = run(
        &mut s,
        "new_document",
        json!({"width": 8, "height": 8, "preset": "greys_4", "palette": ["#000000"]}),
    );
    assert!(both.unwrap_err().to_string().contains("not both"));
    assert!(
        run(
            &mut s,
            "new_document",
            json!({"width": 8, "height": 8, "preset": "rainbow"}),
        )
        .is_err()
    );
}

#[test]
fn resizing_the_canvas_keeps_pixels_by_the_anchor_and_undoes() {
    let mut s = small(3, 2);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[2, 1]], "color": 2}));
    // Centred, growing by 2 and by 1: one column each side, the extra row below.
    let out = ok(&mut s, "resize_canvas", json!({"width": 5, "height": 3}));
    assert!(out.summary.contains("from 3x2 to 5x3"), "{}", out.summary);
    assert_eq!(picture(&s), "00000 00020 00000");
    ok(&mut s, "select_layer", json!({"layer": 0}));
    assert_eq!(picture(&s), "01000 00000 00000");
    assert_eq!(s.history().can_undo(), Some("Resize canvas"));

    ok(&mut s, "undo", json!({}));
    assert_eq!((s.document().width(), s.document().height()), (3, 2));
    assert_eq!(picture(&s), "100 000");
    ok(&mut s, "redo", json!({}));
    assert_eq!((s.document().width(), s.document().height()), (5, 3));

    // Shrinking from the bottom right cuts the top left off.
    let mut s = small(3, 3);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [2, 2], [1, 2]], "color": 3}),
    );
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 2, "height": 2, "anchor": "bottom_right"}),
    );
    assert_eq!(picture(&s), "00 33");
    // Top left, growing: the picture stays put.
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 3, "height": 3, "anchor": "top_left"}),
    );
    assert_eq!(picture(&s), "000 330 000");
    let same = ok(&mut s, "resize_canvas", json!({"width": 3, "height": 3}));
    assert!(same.summary.contains("nothing changed"));
    assert!(run(&mut s, "resize_canvas", json!({"width": 0, "height": 3})).is_err());
    assert!(
        run(
            &mut s,
            "resize_canvas",
            json!({"width": 3, "height": 3, "anchor": "middle"}),
        )
        .is_err()
    );
}

#[test]
fn a_duplicate_is_untitled_and_leaves_the_file_alone() {
    let dir = temp_dir("duplicate");
    let file = dir.join("lantern.ochre");
    let mut s = small(4, 4);
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 2}));
    ok(&mut s, "save", json!({"path": file.display().to_string()}));
    assert_eq!(s.name(), "lantern.ochre");
    ok(&mut s, "pixels", json!({"points": [[2, 2]], "color": 2}));

    let out = ok(&mut s, "duplicate_document", json!({}));
    assert!(out.summary.contains("lantern copy"), "{}", out.summary);
    assert_eq!(s.name(), "lantern copy");
    assert_eq!(s.file_name(), "lantern copy.ochre");
    assert!(s.path().is_none());
    assert!(s.has_unsaved_changes());
    assert!(run(&mut s, "save", json!({})).is_err(), "asks for a path");
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "0000 0200 0000 0000", "undo still works");

    let mut original = Session::default();
    ok(
        &mut original,
        "open",
        json!({"path": file.display().to_string()}),
    );
    assert_eq!(picture(&original), "0000 0200 0000 0000");
    std::fs::remove_dir_all(dir).ok();
}

fn png(width: u32, height: u32, rgba: Vec<u8>) -> Vec<u8> {
    ochre_core::render::encode_png(&ochre_core::Image {
        width,
        height,
        rgba,
    })
    .unwrap()
}

#[test]
fn opening_a_png_makes_an_untitled_document_from_its_colours() {
    use ochre_core::file::import_png_bytes;
    // Red, clear, blue / clear (other rgb), red, white.
    let bytes = png(
        3,
        2,
        vec![
            255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 255, //
            9, 9, 9, 0, 255, 0, 0, 255, 255, 255, 255, 128,
        ],
    );
    let doc = import_png_bytes(&bytes).unwrap();
    assert_eq!(
        doc.palette().to_hex_list(),
        ["#00000000", "#ff0000", "#0000ff", "#ffffff80"]
    );
    assert_eq!(doc.pixels(), &[1, 0, 2, 0, 1, 3]);

    // No transparency: colour 0 is still kept transparent for the eraser.
    let doc = import_png_bytes(&png(1, 1, vec![1, 2, 3, 255])).unwrap();
    assert_eq!(doc.palette().to_hex_list(), ["#00000000", "#010203"]);
    assert_eq!(doc.pixels(), &[1]);

    // Exactly 256 opaque colours fit, with no room for transparent.
    let many = |n: u32| {
        let rgba = (0..n)
            .flat_map(|i| [i as u8, (i >> 8) as u8, 7, 255])
            .collect();
        png(n, 1, rgba)
    };
    let doc = import_png_bytes(&many(256)).unwrap();
    assert_eq!(doc.palette().len(), 256);
    assert_eq!(doc.pixels()[0], 0);
    let err = import_png_bytes(&many(257)).unwrap_err();
    assert!(err.contains("more than 256 colours"), "{err}");

    // Through the session: untitled, named after the PNG.
    let dir = temp_dir("import");
    let file = dir.join("lantern.png");
    std::fs::write(&file, &bytes).unwrap();
    let mut s = Session::default();
    let out = ok(&mut s, "open", json!({"path": file.display().to_string()}));
    assert!(out.summary.starts_with("Imported"), "{}", out.summary);
    assert!(s.path().is_none());
    assert_eq!(s.name(), "lantern.png");
    assert_eq!(s.file_name(), "lantern.ochre");
    assert!(!s.has_unsaved_changes());
    std::fs::write(dir.join("not.png"), b"hello").unwrap();
    let bad = run(
        &mut s,
        "open",
        json!({"path": dir.join("not.png").display().to_string()}),
    );
    assert!(bad.unwrap_err().to_string().contains("not a readable PNG"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_can_include_hidden_layers() {
    let dir = temp_dir("export-hidden");
    let mut s = small(2, 1);
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 5}));
    ok(&mut s, "set_layer", json!({"visible": false}));
    let shown = dir.join("shown.png");
    let all = dir.join("all.png");
    ok(
        &mut s,
        "export_png",
        json!({"path": shown.display().to_string()}),
    );
    ok(
        &mut s,
        "export_png",
        json!({"path": all.display().to_string(), "hidden_layers": true}),
    );
    let colours = |p: &std::path::Path| {
        let doc = ochre_core::file::import_png(p).unwrap();
        doc.palette().len()
    };
    assert_eq!(colours(&shown), 2, "transparent and black");
    assert_eq!(colours(&all), 3, "and white from the hidden layer");
    std::fs::remove_dir_all(dir).ok();
}

fn selection(s: &Session) -> Option<Bounds> {
    s.document().selection().and_then(|m| m.bounds())
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> Bounds {
    Bounds {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn drawing_stays_inside_the_selection() {
    let mut s = small(6, 4);
    ok(
        &mut s,
        "select_rect",
        json!({"x": 1, "y": 1, "width": 2, "height": 2}),
    );
    assert!(!s.has_unsaved_changes(), "selecting is not worth saving");
    let out = ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 6, "height": 4, "color": 1, "filled": true}),
    );
    assert!(out.summary.contains("4 pixels"), "{}", out.summary);
    assert_eq!(picture(&s), "000000 011000 011000 000000");
    // Fill floods only inside it.
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "fill", json!({"x": 1, "y": 1, "color": 2}));
    assert_eq!(picture(&s), "000000 022000 022000 000000");
    // A stroke by hand and a preview are clipped too.
    by_hand(&mut s, &[(0, 3), (5, 3), (5, 0)], Ink::color(3), false);
    assert_eq!(picture(&s), "000000 022000 022000 000000");
    s.preview(&command(
        "line",
        json!({"x0": 0, "y0": 1, "x1": 5, "y1": 1, "color": 4}),
    ))
    .unwrap();
    s.commit_live();
    assert_eq!(picture(&s), "000000 044000 022000 000000");
    let info = ok(&mut s, "info", json!({}));
    assert_eq!(info.data.unwrap()["selection"]["pixels"], 4);
    ok(&mut s, "select_none", json!({}));
    ok(&mut s, "pixels", json!({"points": [[5, 3]], "color": 1}));
    assert_eq!(s.document().get(5, 3), Some(1));
}

#[test]
fn selections_combine_and_undo() {
    let mut s = small(5, 3);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0], [4, 0], [4, 2]], "color": 2}),
    );
    let out = ok(&mut s, "select_color", json!({"x": 0, "y": 0}));
    assert_eq!(out.summary, "Selected 2 pixels, within 2x1 at (0, 0)");
    let out = ok(
        &mut s,
        "select_color",
        json!({"x": 0, "y": 0, "contiguous": false}),
    );
    assert_eq!(out.summary, "Selected 4 pixels, within 5x3 at (0, 0)");
    ok(
        &mut s,
        "select_rect",
        json!({"x": 3, "y": 0, "width": 2, "height": 3, "mode": "subtract"}),
    );
    assert_eq!(selection(&s), Some(rect(0, 0, 2, 1)));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 2, "y": 2, "width": 1, "height": 1, "mode": "add"}),
    );
    assert_eq!(selection(&s), Some(rect(0, 0, 3, 3)));
    ok(&mut s, "invert_selection", json!({}));
    assert_eq!(s.document().selection().unwrap().count(), 15 - 3);
    ok(&mut s, "select_all", json!({}));
    assert_eq!(s.document().selection().unwrap().count(), 15);
    let out = ok(&mut s, "select_none", json!({}));
    assert_eq!(out.summary, "Nothing selected");
    assert_eq!(s.history().can_undo(), Some("Select none"));
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().selection().unwrap().count(), 12);
    // Taking everything away selects nothing.
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 0, "width": 5, "height": 3, "mode": "subtract"}),
    );
    assert!(s.document().selection().is_none());
    assert!(run(&mut s, "select_color", json!({"x": 9, "y": 0})).is_err());
}

#[test]
fn moving_lifts_the_selection_and_is_one_step() {
    let mut s = small(6, 2);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0], [5, 1]], "color": 3}),
    );
    ok(&mut s, "pixels", json!({"points": [[3, 0]], "color": 4}));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 0, "width": 2, "height": 1}),
    );
    let out = ok(&mut s, "move_selection", json!({"dx": 2, "dy": 0}));
    assert_eq!(picture(&s), "003300 000003", "{}", out.summary);
    assert_eq!(selection(&s), Some(rect(2, 0, 2, 1)));
    assert_eq!(s.history().can_undo(), Some("Move"));
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "330400 000003");
    assert_eq!(selection(&s), Some(rect(0, 0, 2, 1)));

    // Transparent pixels in what moves let what is underneath show.
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 0, "width": 3, "height": 1}),
    );
    ok(&mut s, "move_selection", json!({"dx": 1, "dy": 0}));
    assert_eq!(picture(&s), "033400 000003");

    // With nothing selected the whole layer moves, off the edge too.
    ok(&mut s, "select_none", json!({}));
    ok(&mut s, "move_selection", json!({"dx": 0, "dy": 1}));
    assert_eq!(picture(&s), "000000 033400");
    assert!(s.document().selection().is_none());
}

#[test]
fn floating_by_hand_matches_the_command_and_can_be_cancelled() {
    let start = || {
        let mut s = small(6, 3);
        ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 5}));
        ok(
            &mut s,
            "select_rect",
            json!({"x": 1, "y": 1, "width": 1, "height": 1}),
        );
        s
    };
    let mut by_command = start();
    ok(&mut by_command, "move_selection", json!({"dx": 3, "dy": 1}));

    let mut s = start();
    let depth = s.history().undo_depth();
    s.float_begin(FloatSource::Lift).unwrap();
    s.float_to(1, 0);
    let rects = s.float_to(3, 1);
    assert!(rects.len() == 2, "where it was and where it is: {rects:?}");
    assert_eq!(s.floating(), Some((3, 1)));
    assert_eq!(picture(&s), picture(&by_command));
    assert_eq!(selection(&s), selection(&by_command));
    s.commit_live();
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert_eq!(s.document(), by_command.document());

    let mut s = start();
    s.float_begin(FloatSource::Lift).unwrap();
    s.float_to(2, 0);
    s.float_transform(ochre_core::Clip::flip_horizontal);
    s.cancel_live();
    assert_eq!(
        s.document(),
        start().document(),
        "cancel puts everything back"
    );
    assert_eq!(s.history().undo_depth(), depth);
}

#[test]
fn flips_and_turns() {
    let mut s = small(4, 3);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0], [1, 1]], "color": 2}),
    );
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 0, "width": 2, "height": 2}),
    );
    ok(&mut s, "flip", json!({"direction": "horizontal"}));
    assert_eq!(picture(&s), "2200 2000 0000");
    ok(&mut s, "flip", json!({"direction": "vertical"}));
    assert_eq!(picture(&s), "2000 2200 0000");
    ok(&mut s, "rotate", json!({}));
    assert_eq!(picture(&s), "2200 2000 0000");
    assert_eq!(s.history().can_undo(), Some("Rotate"));

    // A 3x1 selection turns into 1x3 about its middle.
    let mut s = small(3, 3);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 1], [1, 1], [2, 1]], "color": 1}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 1]], "color": 3}));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 1, "width": 3, "height": 1}),
    );
    ok(&mut s, "rotate", json!({}));
    assert_eq!(picture(&s), "030 010 010");
    assert_eq!(selection(&s), Some(rect(1, 0, 1, 3)));

    // Nothing selected: the whole layer.
    ok(&mut s, "select_none", json!({}));
    ok(&mut s, "flip", json!({"direction": "vertical"}));
    assert_eq!(picture(&s), "010 010 030");
}

#[test]
fn copy_cut_paste_and_clear() {
    let mut s = small(4, 2);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0]], "color": 6}),
    );
    assert!(
        run(&mut s, "paste", json!({})).is_err(),
        "nothing copied yet"
    );
    assert!(run(&mut s, "clear", json!({})).is_err(), "nothing selected");
    ok(
        &mut s,
        "select_rect",
        json!({"x": 0, "y": 0, "width": 2, "height": 1}),
    );
    let out = ok(&mut s, "copy", json!({}));
    assert_eq!(out.summary, "Copied 2 pixels, within 2x1 at (0, 0)");
    ok(&mut s, "paste", json!({"x": 2, "y": 1}));
    assert_eq!(picture(&s), "6600 0066");
    assert_eq!(selection(&s), Some(rect(2, 1, 2, 1)), "what was pasted");
    assert_eq!(s.history().can_undo(), Some("Paste"));
    ok(&mut s, "cut", json!({}));
    assert_eq!(picture(&s), "6600 0000");
    ok(&mut s, "paste", json!({}));
    assert_eq!(picture(&s), "6600 0066", "where it was cut from");
    ok(&mut s, "clear", json!({}));
    assert_eq!(picture(&s), "6600 0000");

    // Copy merged takes what all visible layers show.
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 2}));
    ok(&mut s, "select_all", json!({}));
    ok(&mut s, "copy", json!({"merged": true}));
    ok(
        &mut s,
        "new_document",
        json!({"width": 4, "height": 2, "preset": "greys_4"}),
    );
    let out = ok(&mut s, "paste", json!({}));
    // The top layer's #404040 shows at (1, 0): it becomes #555555.
    assert!(
        out.summary.contains("nearest palette colour"),
        "{}",
        out.summary
    );
    assert_eq!(s.document().get(1, 0), Some(2));
}

#[test]
fn crop_to_selection_and_export_it() {
    let mut s = small(5, 4);
    ok(&mut s, "pixels", json!({"points": [[2, 1]], "color": 1}));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 1, "y": 1, "width": 3, "height": 2}),
    );
    ok(
        &mut s,
        "select_rect",
        json!({"x": 3, "y": 2, "width": 1, "height": 1, "mode": "subtract"}),
    );
    let dir = temp_dir("export-selection");
    let png = dir.join("sel.png");
    ok(
        &mut s,
        "export_png",
        json!({"path": png.display().to_string(), "selection": true, "scale": 2}),
    );
    let doc = ochre_core::file::import_png(&png).unwrap();
    assert_eq!((doc.width(), doc.height()), (6, 4));
    assert_eq!(doc.get(5, 3), Some(0), "the unselected corner is clear");

    ok(&mut s, "crop_to_selection", json!({}));
    assert_eq!((s.document().width(), s.document().height()), (3, 2));
    assert_eq!(picture(&s), "010 000");
    assert!(s.document().selection().is_none());
    ok(&mut s, "undo", json!({}));
    assert_eq!((s.document().width(), s.document().height()), (5, 4));
    assert_eq!(selection(&s), Some(rect(1, 1, 3, 2)));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn pictures_from_elsewhere_go_through_the_clipboard() {
    let mut s = small(3, 1);
    let image = ochre_core::Image {
        width: 3,
        height: 1,
        rgba: vec![0, 0, 0, 255, 250, 250, 250, 255, 9, 9, 9, 0],
    };
    let missing = s.set_clipboard_image(&image);
    assert_eq!(missing, 1, "black is in the palette; near-white is not");
    ok(&mut s, "paste", json!({}));
    assert_eq!(picture(&s), "150");
    let back = s.clipboard_image().unwrap();
    assert_eq!(back.rgba[4..8], [255, 255, 255, 255]);
    assert_eq!(back.rgba[8..12], [0, 0, 0, 0]);
}

#[test]
fn blend_modes_are_layer_settings_and_solo_and_mute_are_not() {
    let mut s = small(3, 1);
    ok(&mut s, "add_layer", json!({}));
    let depth = s.history().undo_depth();
    let out = ok(&mut s, "set_layer", json!({"blend": "multiply"}));
    assert_eq!(
        out.summary,
        "Layer 1 \"Layer 2\": visible, opacity 255, blend multiply"
    );
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert_eq!(s.document().layers()[1].props.blend, Blend::Multiply);

    let path = std::env::temp_dir().join(format!("ochre-solo-{}.ochre", std::process::id()));
    ok(
        &mut s,
        "save",
        json!({ "path": path.display().to_string() }),
    );
    let out = ok(&mut s, "set_layer", json!({"layer": 0, "solo": true}));
    assert!(out.summary.ends_with("soloed"), "{}", out.summary);
    assert_eq!(s.document().shown_layers(), [0]);
    ok(&mut s, "set_layer", json!({"layer": 0, "mute": true}));
    assert!(s.document().shown_layers().is_empty());
    assert_eq!(s.history().undo_depth(), depth + 1, "not undo steps");
    assert!(!s.has_unsaved_changes(), "nothing to save");
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["layers"][0]["solo"], true);
    assert_eq!(info["layers"][0]["mute"], true);
    assert_eq!(info["layers"][1]["blend"], "multiply");

    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().layers()[1].props.blend, Blend::Normal);
    assert!(
        s.document().layers()[0].view.solo,
        "undo leaves the view alone"
    );
    let err = run(&mut s, "set_layer", json!({"blend": "overlay"})).unwrap_err();
    assert!(err.to_string().contains("\"multiply\""), "{err}");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn opacity_dragged_by_hand_is_one_step() {
    let mut s = small(2, 1);
    let depth = s.history().undo_depth();
    let mut props = s.document().layers()[0].props.clone();
    for opacity in [200, 150, 100] {
        props.opacity = opacity;
        assert_eq!(s.adjust_layer(0, props.clone()).unwrap().len(), 1);
    }
    assert_eq!(s.document().layers()[0].props.opacity, 100);
    assert_eq!(s.history().undo_depth(), depth, "not a step until done");
    s.commit_live().unwrap();
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert_eq!(s.history().can_undo(), Some("Layer settings"));
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().layers()[0].props.opacity, 255);

    props.opacity = 50;
    s.adjust_layer(0, props).unwrap();
    s.cancel_live();
    assert_eq!(s.document().layers()[0].props.opacity, 255);
    assert_eq!(s.history().undo_depth(), depth);
    assert!(s.adjust_layer(5, LayerProps::named("x")).is_err());
}

#[test]
fn merging_down_bakes_a_blend_where_the_palette_has_the_colour() {
    // 1 black, 3 #808080, 5 white, 6 red.
    let mut s = small(3, 1);
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [2, 0]], "color": 3}),
    );
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 6}));
    ok(&mut s, "add_layer", json!({}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 5}));
    ok(&mut s, "pixels", json!({"points": [[2, 0]], "color": 6}));
    ok(&mut s, "set_layer", json!({"blend": "multiply"}));
    ok(&mut s, "merge_down", json!({}));
    // Black times grey is black; white times red is red; red times grey
    // is not in the palette, so red, as a normal layer would give.
    assert_eq!(picture(&s), "166");
}

/// What the canvas looks like, as RGBA at zoom 1 without a backdrop's
/// effect on solid pixels: for checking the picture stays the same.
fn looks(s: &mut Session) -> Vec<u8> {
    ok(s, "view", json!({"zoom": 1})).image.unwrap().rgba
}

fn palette(s: &Session) -> Vec<String> {
    s.document().palette().to_hex_list()
}

fn ramps(s: &Session) -> Vec<(u8, u8)> {
    s.document()
        .palette()
        .ramps()
        .iter()
        .map(|r| (r.start, r.end))
        .collect()
}

/// A 4x1 canvas in colours 1, 2, 3 and 8 of the starter palette, whose
/// greys 1 to 5 are a ramp.
fn four_colours() -> Session {
    let mut s = small(4, 1);
    for (x, c) in [(0, 1), (1, 2), (2, 3), (3, 8)] {
        ok(&mut s, "pixels", json!({"points": [[x, 0]], "color": c}));
    }
    s
}

#[test]
fn colours_come_and_go_without_changing_the_picture() {
    let mut s = four_colours();
    let seen = looks(&mut s);
    let start = palette(&s);
    assert_eq!(ramps(&s), [(1, 5)]);

    let out = ok(&mut s, "add_color", json!({"hex": "#123456", "at": 2}));
    assert_eq!(out.summary, "Colour 2 added: #123456");
    assert_eq!(picture(&s), "1349");
    assert_eq!(palette(&s)[2], "#123456");
    assert_eq!(ramps(&s), [(1, 6)], "a colour added inside a ramp joins it");
    assert_eq!(looks(&mut s), seen);
    ok(&mut s, "undo", json!({}));
    assert_eq!(
        (picture(&s), palette(&s)),
        ("1238".to_owned(), start.clone())
    );

    ok(&mut s, "move_color", json!({"from": 1, "to": 5}));
    assert_eq!(picture(&s), "5128");
    assert!(ramps(&s).is_empty(), "the ramp's order changed");
    assert_eq!(looks(&mut s), seen);
    ok(&mut s, "undo", json!({}));
    assert_eq!(ramps(&s), [(1, 5)]);

    let err = run(&mut s, "delete_color", json!({"index": 3})).unwrap_err();
    assert!(err.to_string().contains("replace_with"), "{err}");
    let out = ok(
        &mut s,
        "delete_color",
        json!({"index": 3, "replace_with": 8}),
    );
    assert_eq!(
        out.summary,
        "Colour 3 deleted; its 1 pixels became colour 7"
    );
    assert_eq!(picture(&s), "1277");
    assert_eq!(palette(&s).len(), 15);
    assert_eq!(ramps(&s), [(1, 4)], "the ramp shrinks");
    ok(&mut s, "undo", json!({}));
    assert_eq!(
        (picture(&s), palette(&s)),
        ("1238".to_owned(), start.clone())
    );
    assert_eq!(looks(&mut s), seen);

    ok(&mut s, "delete_color", json!({"index": 12}));
    assert_eq!(picture(&s), "1238", "an unused colour goes quietly");
    assert!(
        run(
            &mut s,
            "delete_color",
            json!({"index": 1, "replace_with": 1})
        )
        .is_err()
    );
    let full: Vec<String> = (0..256).map(|i| format!("#{i:02x}0000")).collect();
    ok(&mut s, "set_palette", json!({"colors": full}));
    assert!(
        run(&mut s, "add_color", json!({"hex": "#ffffff"})).is_err(),
        "full"
    );
}

#[test]
fn replacing_and_merging_colours_reach_every_layer() {
    let mut s = four_colours();
    ok(&mut s, "add_layer", json!({}));
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0]], "color": 2}),
    );
    let out = ok(&mut s, "replace_color", json!({"from": 2, "to": 6}));
    assert_eq!(
        out.summary,
        "Replace colour: 3 pixels of colour 2 became colour 6"
    );
    assert_eq!(picture(&s), "6600");
    ok(&mut s, "select_layer", json!({"layer": 0}));
    assert_eq!(picture(&s), "1638");
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "1238");

    // Colour 6 made the same as 2, then merged into it.
    let two = palette(&s)[2].clone();
    ok(&mut s, "set_color", json!({"index": 6, "hex": two}));
    ok(&mut s, "replace_color", json!({"from": 2, "to": 6}));
    let seen = looks(&mut s);
    let out = ok(&mut s, "merge_duplicate_colors", json!({}));
    assert_eq!(
        out.summary,
        "1 duplicate colours merged; 3 pixels moved to the first of each"
    );
    assert_eq!(palette(&s).len(), 15);
    assert_eq!(picture(&s), "1237");
    assert_eq!(looks(&mut s), seen);
    assert_eq!(
        ok(&mut s, "merge_duplicate_colors", json!({})).summary,
        "Merge duplicate colours: there are none"
    );
}

#[test]
fn sorting_keeps_the_picture() {
    let mut s = four_colours();
    let seen = looks(&mut s);
    let out = ok(&mut s, "sort_palette", json!({"by": "lightness"}));
    assert_eq!(out.summary, "Palette sorted by lightness, colours 0 to 15");
    assert_eq!(looks(&mut s), seen);
    let p = s.document().palette();
    assert_eq!(
        p.get(0),
        Some(ochre_core::Rgba::TRANSPARENT),
        "clear stays first"
    );
    let light: Vec<f32> = p.colors()[1..].iter().map(|c| c.lightness()).collect();
    assert!(light.windows(2).all(|w| w[0] <= w[1]), "{light:?}");
    assert!(
        ramps(&s).is_empty(),
        "other colours now sit between the greys"
    );

    ok(&mut s, "sort_palette", json!({"by": "hue"}));
    assert_eq!(looks(&mut s), seen);
    assert_eq!(
        ok(&mut s, "sort_palette", json!({"by": "hue"})).summary,
        "Sort palette by hue: already in order"
    );
    assert!(
        run(
            &mut s,
            "sort_palette",
            json!({"by": "hue", "from": 5, "to": 2})
        )
        .is_err()
    );
}

#[test]
fn palettes_replace_with_or_without_moving_pixels() {
    let mut s = four_colours();
    let err = run(&mut s, "set_palette", json!({"preset": "greys_4"})).unwrap_err();
    assert!(err.to_string().contains("remap"), "{err}");
    let out = ok(
        &mut s,
        "set_palette",
        json!({"preset": "greys_4", "remap": true}),
    );
    assert_eq!(
        out.summary,
        "Palette set: 5 colours; 1 pixels took the nearest new colour"
    );
    // Black, dark grey and grey are nearest the greys with their numbers;
    // the yellow (8) goes to the light grey.
    assert_eq!(picture(&s), "1233");
    assert_eq!(ramps(&s), [(1, 4)], "the preset's ramp comes with it");
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "1238");
    assert!(run(&mut s, "set_palette", json!({})).is_err());
    assert!(
        run(
            &mut s,
            "set_palette",
            json!({"preset": "starter", "colors": ["#000000"]})
        )
        .is_err()
    );
}

#[test]
fn palette_files_round_trip_and_swaps_only_preview() {
    let dir = temp_dir("palette-files");
    let mut s = four_colours();
    for ext in ["hex", "gpl", "png"] {
        let path = dir.join(format!("p.{ext}")).display().to_string();
        ok(&mut s, "export_palette", json!({"path": path}));
        let before = palette(&s);
        ok(&mut s, "import_palette", json!({"path": path}));
        assert_eq!(palette(&s), before, "{ext}");
    }

    let seen = looks(&mut s);
    let mut swap = palette(&s);
    swap[1] = "#ff00ff".to_owned();
    let swapped = ok(&mut s, "view", json!({"zoom": 1, "palette": swap}));
    assert_ne!(swapped.image.unwrap().rgba, seen);
    assert_eq!(looks(&mut s), seen, "the document is untouched");
    assert!(run(&mut s, "view", json!({"palette": ["#000000"]})).is_err());
}

#[test]
fn shading_steps_along_ramps_once_per_stroke() {
    let mut s = small(5, 1);
    ok(
        &mut s,
        "line",
        json!({"x0": 0, "y0": 0, "x1": 4, "y1": 0, "color": 3}),
    );
    ok(&mut s, "pixels", json!({"points": [[4, 0]], "color": 8}));
    // A wide brush covers each pixel several times; each steps once.
    let out = ok(
        &mut s,
        "shade",
        json!({"points": [[0, 0], [4, 0], [1, 0]], "size": 3}),
    );
    assert!(
        out.summary.starts_with("Shade: 4 pixels changed"),
        "{}",
        out.summary
    );
    assert_eq!(picture(&s), "44448", "8 is outside the ramp");
    ok(
        &mut s,
        "shade",
        json!({"points": [[0, 0], [1, 0]], "lighter": false}),
    );
    assert_eq!(picture(&s), "33448");
    // The ramp's ends stay put.
    ok(&mut s, "set_ramp", json!({"from": 3, "to": 4}));
    assert_eq!(ramps(&s), [(3, 4)]);
    ok(&mut s, "shade", json!({"points": [[0, 0], [3, 0]]}));
    assert_eq!(picture(&s), "44448");
    ok(
        &mut s,
        "set_ramp",
        json!({"from": 4, "to": 4, "ramp": false}),
    );
    assert!(ramps(&s).is_empty());
    assert!(run(&mut s, "set_ramp", json!({"from": 2, "to": 2})).is_err());
    ok(&mut s, "undo", json!({}));
    assert_eq!(ramps(&s), [(3, 4)]);

    // Going back over pixels steps them no further.
    ok(&mut s, "set_ramp", json!({"from": 1, "to": 5}));
    ok(
        &mut s,
        "shade",
        json!({"points": [[0, 0], [3, 0], [0, 0]], "lighter": false}),
    );
    assert_eq!(picture(&s), "33338");
    ok(&mut s, "undo", json!({}));
    ok(&mut s, "undo", json!({}));

    // By hand: back and forth over the same pixels still steps once.
    ok(&mut s, "set_ramp", json!({"from": 1, "to": 5}));
    let ink = Ink {
        shade: Some(false),
        ..Ink::color(0)
    };
    s.stroke_begin("Shade", (0, 0), ink, false).unwrap();
    s.stroke_to((3, 0));
    s.stroke_to((0, 0));
    s.stroke_to((3, 0));
    s.commit_live();
    assert_eq!(picture(&s), "33338");
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "44448");
}

/// A 2 by 2 PNG: red, green / blue, transparent.
fn reference_png(name: &str) -> std::path::PathBuf {
    let dir = temp_dir(name);
    let path = dir.join("reference.png");
    let image = ochre_core::Image {
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 0, 0, 0, 0,
        ],
    };
    std::fs::write(&path, ochre_core::render::encode_png(&image).unwrap()).unwrap();
    path
}

/// The colour `view` shows at canvas pixel (x, y), at zoom 1.
fn seen(s: &mut Session, x: u32, y: u32, reference: bool) -> [u8; 4] {
    let image = ok(s, "view", json!({"zoom": 1, "reference": reference}))
        .image
        .unwrap();
    let at = ((y * image.width + x) * 4) as usize;
    image.rgba[at..at + 4].try_into().unwrap()
}

#[test]
fn a_reference_shows_under_or_over_and_is_never_part_of_the_picture() {
    let png = reference_png("reference");
    let mut s = small(4, 4);
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 1}));
    let plain = seen(&mut s, 0, 0, false);
    let err = run(&mut s, "set_reference", json!({"opacity": 10})).unwrap_err();
    assert!(err.to_string().contains("give a path"), "{err}");

    let out = ok(
        &mut s,
        "set_reference",
        json!({"path": png.display().to_string(), "opacity": 255}),
    );
    assert_eq!(
        out.summary,
        "Reference: 2x2 pixels at (0, 0), 100%, opacity 255, under the drawing"
    );
    assert!(s.has_unsaved_changes());
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["reference"]["width"], 2);
    // Under the drawing: shows where the drawing is see-through.
    assert_eq!(seen(&mut s, 0, 0, true), [255, 0, 0, 255]);
    assert_eq!(seen(&mut s, 0, 0, false), plain, "view can leave it out");
    assert_eq!(seen(&mut s, 1, 1, true), seen(&mut s, 1, 1, false));
    // Picked from only when asked; the nearest palette colour comes back.
    let picked = ok(&mut s, "pick", json!({"x": 0, "y": 1, "reference": true}));
    assert_eq!(picked.data.as_ref().unwrap()["reference"], "#0000ff");
    assert!(
        picked
            .summary
            .starts_with("Reference colour #0000ff at (0, 1)")
    );
    let picked = ok(&mut s, "pick", json!({"x": 0, "y": 1}));
    assert_eq!(picked.data.unwrap()["index"], 0);
    // Where it is see-through, the picker looks at the drawing.
    let picked = ok(&mut s, "pick", json!({"x": 1, "y": 1, "reference": true}));
    assert_eq!(picked.data.unwrap()["index"], 1);

    // Over the drawing, scaled and moved.
    ok(
        &mut s,
        "set_reference",
        json!({"above": true, "scale": 200, "x": 0, "y": 0}),
    );
    assert_eq!(
        seen(&mut s, 1, 1, true),
        [255, 0, 0, 255],
        "covers the drawing"
    );
    assert_eq!(seen(&mut s, 2, 0, true), [0, 255, 0, 255]);
    assert_eq!(seen(&mut s, 3, 3, true), plain_at(&mut s, 3, 3));
    ok(&mut s, "set_reference", json!({"visible": false}));
    assert_eq!(seen(&mut s, 1, 1, true), seen(&mut s, 1, 1, false));

    // Exports leave it out.
    let dir = temp_dir("reference-export");
    let exported = dir.join("out.png");
    ok(&mut s, "set_reference", json!({"visible": true}));
    ok(
        &mut s,
        "export_png",
        json!({"path": exported.display().to_string()}),
    );
    let doc = ochre_core::file::import_png(&exported).unwrap();
    assert_eq!(doc.palette().len(), 2, "transparent and colour 1 only");

    // Fit scales it to the canvas; undo and clear.
    ok(&mut s, "set_reference", json!({"scale": 100, "x": 1}));
    ok(&mut s, "set_reference", json!({"fit": true}));
    let r = s.document().reference().unwrap();
    assert_eq!((r.scale, r.x, r.y), (200, 0, 0));
    ok(&mut s, "undo", json!({}));
    let r = s.document().reference().unwrap();
    assert_eq!((r.scale, r.x), (100, 1));
    ok(&mut s, "clear_reference", json!({}));
    assert!(s.document().reference().is_none());
    assert!(run(&mut s, "clear_reference", json!({})).is_err());
    ok(&mut s, "undo", json!({}));
    assert!(s.document().reference().is_some());
}

fn plain_at(s: &mut Session, x: u32, y: u32) -> [u8; 4] {
    seen(s, x, y, false)
}

#[test]
fn a_reference_is_saved_and_moves_with_the_canvas() {
    let png = reference_png("reference-save");
    let mut s = small(4, 4);
    ok(
        &mut s,
        "set_reference",
        json!({"path": png.display().to_string(), "x": 1, "y": 2, "scale": 150, "opacity": 77, "above": true}),
    );
    let path = temp_dir("reference-save").join("with.ochre");
    ok(&mut s, "save", json!({"path": path.display().to_string()}));
    let mut t = Session::default();
    ok(&mut t, "open", json!({"path": path.display().to_string()}));
    assert_eq!(t.document().reference(), s.document().reference());

    // Growing the canvas to the left and up moves it with the picture.
    ok(
        &mut s,
        "resize_canvas",
        json!({"width": 6, "height": 6, "anchor": "bottom_right"}),
    );
    let r = s.document().reference().unwrap();
    assert_eq!((r.x, r.y), (3, 4));
    ok(&mut s, "undo", json!({}));
    let r = s.document().reference().unwrap();
    assert_eq!((r.x, r.y), (1, 2));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 1, "y": 1, "width": 2, "height": 2}),
    );
    ok(&mut s, "crop_to_selection", json!({}));
    let r = s.document().reference().unwrap();
    assert_eq!((r.x, r.y), (0, 1));
}
