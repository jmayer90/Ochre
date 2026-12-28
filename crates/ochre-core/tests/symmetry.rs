//! Symmetry drawing through the session: commands, strokes by
//! hand, previews, fill, tiles, and saving.

use ochre_core::{Command, Error, Ink, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("arguments are an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// The canvas as rows of digits joined by "/".
fn picture(s: &Session) -> String {
    let d = s.document();
    d.pixels()
        .chunks(d.width() as usize)
        .map(|row| {
            row.iter()
                .map(|&p| char::from(b'0' + p))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn canvas(width: u32, height: u32) -> Session {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": width, "height": height}),
    );
    s
}

#[test]
fn a_line_is_mirrored_in_the_same_undo_step() {
    let mut s = canvas(8, 2);
    let out = ok(&mut s, "set_symmetry", json!({"left_right": true}));
    assert_eq!(out.summary, "Symmetry: left-right, crossing at (4, 1)");
    let depth = s.history().undo_depth();
    ok(
        &mut s,
        "line",
        json!({"x0": 0, "y0": 0, "x1": 2, "y1": 0, "color": 1}),
    );
    assert_eq!(picture(&s), "11100111/00000000");
    assert_eq!(s.history().undo_depth(), depth + 1);
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "00000000/00000000");
    assert!(
        s.has_unsaved_changes(),
        "setting symmetry is a change to save"
    );
}

#[test]
fn four_and_eight_way_symmetry_and_a_moved_axis() {
    let mut s = canvas(6, 6);
    ok(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "top_bottom": true}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 1]], "color": 1}));
    assert_eq!(picture(&s), "000000/100001/000000/000000/100001/000000");

    let mut s = canvas(6, 6);
    ok(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "diagonal": true}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 1]], "color": 1}));
    assert_eq!(picture(&s), "010010/100001/000000/000000/100001/010010");

    // The vertical axis moved to run through the middle of pixel 1.
    let mut s = canvas(6, 1);
    ok(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "x": 1.5, "y": 0.5}),
    );
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0]], "color": 1}),
    );
    assert_eq!(picture(&s), "111000");
    // Axes left out keep their setting; middle puts the crossing back.
    let out = ok(&mut s, "set_symmetry", json!({"middle": true}));
    assert_eq!(out.summary, "Symmetry: left-right, crossing at (3, 0.5)");
    ok(&mut s, "set_symmetry", json!({"left_right": false}));
    assert_eq!(
        ok(&mut s, "info", json!({})).data.unwrap()["symmetry"]["left_right"],
        false
    );
}

#[test]
fn bad_settings_are_refused() {
    let mut s = canvas(8, 5);
    // The middle of 8 x 5 is an edge across and a pixel's middle down.
    let e = run(&mut s, "set_symmetry", json!({"diagonal": true})).unwrap_err();
    assert!(e.to_string().contains("diagonal"), "{e}");
    let e = run(&mut s, "set_symmetry", json!({"x": 3})).unwrap_err();
    assert!(e.to_string().contains("both x and y"), "{e}");
    let e = run(&mut s, "set_symmetry", json!({"x": 3.25, "y": 1})).unwrap_err();
    assert!(e.to_string().contains("steps of 0.5"), "{e}");
    let e = run(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "x": 9, "y": 1}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("inside"), "{e}");
    let e = run(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "per_tile": true}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("tiled"), "{e}");
    assert!(!s.document().symmetry().is_on(), "nothing was changed");
}

#[test]
fn strokes_by_hand_and_previews_show_their_copies_at_once() {
    let mut s = canvas(8, 2);
    ok(&mut s, "set_symmetry", json!({"left_right": true}));
    s.stroke_begin("Stroke", (0, 0), Ink::color(1), true)
        .unwrap();
    s.stroke_to((1, 0));
    assert_eq!(picture(&s), "11000011/00000000", "before the stroke ends");
    s.commit_live();
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), "00000000/00000000");

    let line = Command::Line {
        from: (0, 1),
        to: (2, 1),
        ink: Ink::color(2),
    };
    s.preview(&line).unwrap();
    assert_eq!(picture(&s), "00000000/22200222");
    s.cancel_live();
    assert_eq!(picture(&s), "00000000/00000000");
}

#[test]
fn shading_on_the_axis_steps_once() {
    let mut s = canvas(3, 1);
    ok(
        &mut s,
        "set_palette",
        json!({"colors": ["#000000", "#333333", "#666666", "#999999"]}),
    );
    ok(&mut s, "set_ramp", json!({"from": 1, "to": 3}));
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [1, 0], [2, 0]], "color": 1}),
    );
    ok(&mut s, "set_symmetry", json!({"left_right": true}));
    // Pixel 1 is on the axis: it is its own mirror image.
    ok(
        &mut s,
        "shade",
        json!({"points": [[0, 0], [1, 0]], "lighter": true}),
    );
    assert_eq!(picture(&s), "222");
    let mut ink = Ink::color(0);
    ink.shade = Some(true);
    s.stroke_begin("Shade", (1, 0), ink, false).unwrap();
    s.stroke_to((0, 0));
    s.commit_live();
    assert_eq!(picture(&s), "333");
}

#[test]
fn fill_fills_from_each_mirrored_point() {
    let mut s = canvas(7, 1);
    // Two areas, split by a wall: 0001000.
    ok(&mut s, "pixels", json!({"points": [[3, 0]], "color": 1}));
    ok(&mut s, "set_symmetry", json!({"left_right": true}));
    ok(&mut s, "fill", json!({"x": 0, "y": 0, "color": 2}));
    assert_eq!(picture(&s), "2221222");
    // Not contiguous: one colour everywhere, symmetry or not.
    ok(
        &mut s,
        "fill",
        json!({"x": 0, "y": 0, "color": 3, "contiguous": false}),
    );
    assert_eq!(picture(&s), "3331333");
}

#[test]
fn per_tile_axes_repeat_in_every_tile_and_copies_keep_to_their_tile() {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 8, "height": 1, "tile_width": 4, "tile_height": 1}),
    );
    ok(
        &mut s,
        "set_symmetry",
        json!({"left_right": true, "per_tile": true}),
    );
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [5, 0]], "color": 1}),
    );
    assert_eq!(picture(&s), "10010110");

    // Across the canvas, with in_tile: each copy stays in the tile its
    // own start is in.
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 8, "height": 1, "tile_width": 4, "tile_height": 1}),
    );
    ok(&mut s, "set_symmetry", json!({"left_right": true}));
    ok(
        &mut s,
        "line",
        json!({"x0": 2, "y0": 0, "x1": 5, "y1": 0, "color": 1, "in_tile": true}),
    );
    // The line keeps to 2..3; its copy starts at 5 and keeps to 4..7.
    assert_eq!(picture(&s), "00111100");
}

#[test]
fn symmetry_is_saved_with_the_document() {
    let mut s = canvas(8, 8);
    ok(
        &mut s,
        "set_symmetry",
        json!({"top_bottom": true, "antidiagonal": true, "x": 3.5, "y": 2.5}),
    );
    let path = std::env::temp_dir().join(format!("ochre-symmetry-{}.ochre", std::process::id()));
    ok(&mut s, "save", json!({"path": path.display().to_string()}));
    let mut t = Session::default();
    ok(&mut t, "open", json!({"path": path.display().to_string()}));
    assert_eq!(t.document().symmetry(), s.document().symmetry());
    let info = ok(&mut t, "info", json!({})).data.unwrap();
    assert_eq!(info["symmetry"]["x"], 3.5);
    assert_eq!(info["symmetry"]["antidiagonal"], true);
    // Resizing keeps the axes where they fit.
    ok(&mut t, "resize_canvas", json!({"width": 16, "height": 16}));
    assert!(t.document().symmetry().top_bottom);
    std::fs::remove_file(path).unwrap();
}
