//! Palette gradients and hue-shifted ramps.

use ochre_core::{Error, Outcome, Ramp, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

/// A 2x1 picture in black and white on a three-colour palette.
fn black_and_white() -> Session {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 2, "height": 1, "palette": ["#00000000", "#000000", "#ffffff"]}),
    );
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    ok(&mut s, "pixels", json!({"points": [[1, 0]], "color": 2}));
    s
}

fn hexes(s: &Session) -> Vec<String> {
    s.document().palette().to_hex_list()
}

fn ramps(s: &Session) -> Vec<(u8, u8)> {
    s.document()
        .palette()
        .ramps()
        .iter()
        .map(|&Ramp { start, end }| (start, end))
        .collect()
}

#[test]
fn a_gradient_goes_after_the_darker_colour_as_one_ramp_and_one_step() {
    let mut s = black_and_white();
    let steps = s.history().undo_labels().count();
    ok(
        &mut s,
        "add_gradient",
        json!({"from": 1, "to": 2, "steps": 3}),
    );
    let hex = hexes(&s);
    assert_eq!(hex.len(), 6);
    assert_eq!((hex[1].as_str(), hex[5].as_str()), ("#000000", "#ffffff"));
    // Even greys, getting lighter.
    let grey: Vec<u8> = hex[2..5]
        .iter()
        .map(|h| u8::from_str_radix(&h[1..3], 16).unwrap())
        .collect();
    assert!(grey.windows(2).all(|w| w[0] < w[1]), "{hex:?}");
    // White moved along and the picture kept its look.
    assert_eq!(s.document().pixels(), [1, 5]);
    // Black, the in-betweens and white (right beside them) make the ramp.
    assert_eq!(ramps(&s), [(1, 5)]);
    assert_eq!(s.history().undo_labels().count(), steps + 1);
    ok(&mut s, "undo", json!({}));
    assert_eq!(hexes(&s), ["#00000000", "#000000", "#ffffff"]);
    assert_eq!(s.document().pixels(), [1, 2]);
    assert!(ramps(&s).is_empty());
}

#[test]
fn from_the_lighter_colour_the_gradient_goes_before_it() {
    let mut s = black_and_white();
    ok(
        &mut s,
        "add_gradient",
        json!({"from": 2, "to": 1, "steps": 2}),
    );
    let hex = hexes(&s);
    assert_eq!(hex.len(), 5);
    assert_eq!((hex[1].as_str(), hex[4].as_str()), ("#000000", "#ffffff"));
    assert_eq!(s.document().pixels(), [1, 4]);
    assert_eq!(ramps(&s), [(1, 4)]);
}

#[test]
fn colours_apart_make_a_ramp_from_the_first_alone() {
    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 1, "height": 1, "palette": ["#00000000", "#202040", "#ff0000", "#e0e0a0"]}),
    );
    ok(
        &mut s,
        "add_gradient",
        json!({"from": 1, "to": 3, "steps": 4, "hue_shift": 60}),
    );
    assert_eq!(hexes(&s).len(), 8);
    assert_eq!(hexes(&s)[6], "#ff0000");
    assert_eq!(ramps(&s), [(1, 5)]);
}

#[test]
fn a_gradient_needs_two_colours_and_room() {
    let mut s = black_and_white();
    assert!(run(&mut s, "add_gradient", json!({"from": 1, "to": 1})).is_err());
    assert!(run(&mut s, "add_gradient", json!({"from": 1, "to": 9})).is_err());
    assert!(
        run(
            &mut s,
            "add_gradient",
            json!({"from": 1, "to": 2, "steps": 0})
        )
        .is_err()
    );
    let mut full = Session::default();
    ok(&mut full, "new_document", json!({"width": 1, "height": 1}));
    let len = full.document().palette().len();
    for _ in len..254 {
        ok(&mut full, "add_color", json!({"hex": "#123456"}));
    }
    let e = run(
        &mut full,
        "add_gradient",
        json!({"from": 1, "to": 2, "steps": 3}),
    )
    .unwrap_err();
    assert!(e.to_string().contains("room for 2 more"), "{e}");
    // The default is four colours.
    ok(&mut s, "add_gradient", json!({"from": 1, "to": 2}));
    assert_eq!(hexes(&s).len(), 7);
}
