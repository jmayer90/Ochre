//! Free transform: the `transform` command and scaling and
//! turning floating pixels by hand.

use ochre_core::session::FloatSource;
use ochre_core::{Error, FreeTransform, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// The canvas as rows of digits.
fn picture(s: &Session) -> Vec<String> {
    let d = s.document();
    d.pixels()
        .chunks(d.width() as usize)
        .map(|r| r.iter().map(|&v| char::from(b'0' + v)).collect())
        .collect()
}

/// An 8 × 8 canvas with a 2 × 2 block of four colours at (2, 2), selected.
fn block() -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 8}));
    ok(&mut s, "pixels", json!({"points": [[2, 2]], "color": 1}));
    ok(&mut s, "pixels", json!({"points": [[3, 2]], "color": 2}));
    ok(&mut s, "pixels", json!({"points": [[2, 3]], "color": 3}));
    ok(&mut s, "pixels", json!({"points": [[3, 3]], "color": 4}));
    ok(
        &mut s,
        "select_rect",
        json!({"x": 2, "y": 2, "width": 2, "height": 2}),
    );
    s
}

#[test]
fn transform_scales_about_a_pivot_in_one_undo_step() {
    let mut s = block();
    let before = picture(&s);
    let depth = s.history().undo_depth();
    let out = ok(
        &mut s,
        "transform",
        json!({"scale_x": 2, "scale_y": 2, "cx": 2, "cy": 2}),
    );
    assert!(out.summary.contains("200% × 200%"), "{}", out.summary);
    assert_eq!(s.history().undo_depth(), depth + 1);
    assert_eq!(
        picture(&s)[2..6],
        ["00112200", "00112200", "00334400", "00334400"]
    );
    // The selection follows.
    assert_eq!(
        s.document()
            .selection()
            .and_then(|m| m.bounds())
            .map(|b| (b.x, b.y, b.width, b.height)),
        Some((2, 2, 4, 4))
    );
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), before);
}

#[test]
fn transform_turns_mirrors_and_moves() {
    let mut s = block();
    // A quarter turn about the block's middle, as rotate does.
    ok(&mut s, "transform", json!({"angle": 90}));
    // 1 2 / 3 4 turned clockwise is 3 1 / 4 2.
    assert_eq!(picture(&s)[2..4], ["00310000", "00420000"]);
    // Mirrored and moved two to the right.
    ok(&mut s, "transform", json!({"scale_x": -1, "dx": 2}));
    assert_eq!(picture(&s)[2..4], ["00001300", "00002400"]);
}

#[test]
fn turning_by_any_angle_adds_no_colours() {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 24, "height": 24}));
    ok(
        &mut s,
        "rect",
        json!({"x": 6, "y": 6, "width": 12, "height": 12, "color": 3, "filled": true}),
    );
    ok(
        &mut s,
        "line",
        json!({"x0": 6, "y0": 11, "x1": 17, "y1": 11, "color": 5}),
    );
    let out = ok(&mut s, "transform", json!({"angle": 30}));
    assert!(out.summary.contains("turned 30°"), "{}", out.summary);
    let colours: std::collections::BTreeSet<u8> = s.document().pixels().iter().copied().collect();
    assert_eq!(colours.into_iter().collect::<Vec<_>>(), [0, 3, 5]);
    // A turned square reaches further across than the square did.
    let row = &picture(&s)[12];
    assert!(
        row.starts_with("0000") && row.trim_matches('0').len() > 12,
        "{row}"
    );
}

#[test]
fn free_transforms_by_hand_start_again_from_the_lifted_pixels() {
    let mut s = block();
    let before = picture(&s);
    s.float_begin(FloatSource::Lift).unwrap();
    assert_eq!(
        s.float_free_bounds().map(|b| (b.x, b.y, b.width, b.height)),
        Some((2, 2, 2, 2))
    );
    let mut t = FreeTransform::identity((3.0, 3.0));
    t.scale_x = 0.5;
    t.scale_y = 0.5;
    s.float_free_transform(&t);
    t.scale_x = 1.0;
    t.scale_y = 1.0;
    s.float_free_transform(&t);
    // Shrunk and grown again: nothing lost.
    assert_eq!(picture(&s), before);
    t.angle = 45.0;
    s.float_free_transform(&t);
    let depth = s.history().undo_depth();
    let out = s.commit_live().expect("floating");
    assert!(out.summary.starts_with("Transform"), "{}", out.summary);
    assert_eq!(s.history().undo_depth(), depth + 1);
    // Cancelling puts everything back.
    s.float_begin(FloatSource::Lift).unwrap();
    s.float_free_transform(&FreeTransform { scale_x: 3.0, ..t });
    s.cancel_live();
    ok(&mut s, "undo", json!({}));
    assert_eq!(picture(&s), before);
}

#[test]
fn transform_refuses_a_zero_scale() {
    let mut s = block();
    let e = run(&mut s, "transform", json!({"scale_x": 0})).unwrap_err();
    assert!(e.to_string().contains("at least 0.01"), "{e}");
}
