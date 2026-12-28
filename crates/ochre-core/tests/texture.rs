//! Texture brushes: density, scatter and dither on the drawing
//! commands and on strokes drawn by hand.

use ochre_core::texture::{Dither, Pattern, Texture};
use ochre_core::{Error, Ink, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

fn blank(w: u32, h: u32) -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": w, "height": h}));
    s
}

/// The canvas as rows of digits.
fn picture(s: &Session) -> Vec<String> {
    let d = s.document();
    d.pixels()
        .chunks(d.width() as usize)
        .map(|r| r.iter().map(|&v| char::from(b'0' + v)).collect())
        .collect()
}

fn count(s: &Session, color: u8) -> usize {
    s.document()
        .pixels()
        .iter()
        .filter(|&&p| p == color)
        .count()
}

#[test]
fn dither_lines_up_with_the_canvas_so_strokes_join() {
    let mut s = blank(6, 3);
    for y in 0..2 {
        ok(
            &mut s,
            "line",
            json!({"x0": 0, "y0": y, "x1": 5, "y1": y, "color": 1,
                   "dither": "checker", "dither_color": 2}),
        );
    }
    // Without a dither colour the other pixels are left as they are.
    ok(
        &mut s,
        "stroke",
        json!({"points": [[0, 2], [5, 2]], "color": 3, "dither": "checker"}),
    );
    assert_eq!(picture(&s), ["121212", "212121", "303030"]);
}

#[test]
fn shapes_and_fill_take_a_dither() {
    let mut s = blank(8, 4);
    ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 4, "height": 4, "color": 1, "filled": true,
               "dither": "rows", "dither_color": 2}),
    );
    ok(
        &mut s,
        "fill",
        json!({"x": 6, "y": 1, "color": 3, "dither": "quarter"}),
    );
    assert_eq!(
        picture(&s),
        ["11113030", "22220000", "11110303", "22220000"]
    );
    // Filling the same area again finds it, though some of it is still
    // the colour it started as, and stops.
    ok(
        &mut s,
        "fill",
        json!({"x": 5, "y": 1, "color": 4, "density": 50, "seed": 1}),
    );
    assert!(count(&s, 4) > 3 && count(&s, 4) < 13, "{}", count(&s, 4));
    assert_eq!(
        count(&s, 3),
        4,
        "the quarter dither's pixels are another colour"
    );
}

#[test]
fn density_draws_a_share_and_repeats_with_its_seed() {
    let draw = |seed: u32| {
        let mut s = blank(32, 32);
        ok(
            &mut s,
            "rect",
            json!({"x": 0, "y": 0, "width": 32, "height": 32, "color": 1,
                   "filled": true, "density": 25, "seed": seed}),
        );
        s
    };
    let a = draw(5);
    let n = count(&a, 1);
    assert!((180..330).contains(&n), "{n} of 1024");
    assert_eq!(picture(&a), picture(&draw(5)));
    assert_ne!(picture(&a), picture(&draw(6)));
    let mut a = a;
    ok(&mut a, "undo", json!({}));
    assert_eq!(count(&a, 1), 0, "one undo step");
}

#[test]
fn scatter_moves_dabs_a_little() {
    let mut s = blank(40, 20);
    ok(
        &mut s,
        "stroke",
        json!({"points": [[5, 10], [34, 10]], "color": 1, "scatter": 3, "seed": 9}),
    );
    let d = s.document();
    let mut off_line = 0;
    for (i, &p) in d.pixels().iter().enumerate() {
        if p == 1 {
            let (x, y) = ((i % 40) as i32, (i / 40) as i32);
            assert!((2..=37).contains(&x) && (7..=13).contains(&y), "({x}, {y})");
            off_line += usize::from(y != 10);
        }
    }
    assert!(off_line > 10);
}

#[test]
fn a_stroke_by_hand_matches_the_same_stroke_as_a_command() {
    let texture = Texture {
        density: 70,
        scatter: 2,
        seed: 4,
        dither: Some(Dither {
            pattern: Pattern::Diagonal,
            other: Some(2),
        }),
    };
    let points = [(3, 3), (20, 9), (26, 22)];
    let mut by_hand = blank(32, 32);
    let ink = Ink {
        size: 2,
        texture,
        ..Ink::color(1)
    };
    by_hand.stroke_begin("Pen", points[0], ink, true).unwrap();
    for &p in &points[1..] {
        by_hand.stroke_to(p);
    }
    by_hand.commit_live();

    let mut command = blank(32, 32);
    ok(
        &mut command,
        "stroke",
        json!({"points": points.map(|(x, y)| [x, y]), "color": 1, "size": 2,
               "density": 70, "scatter": 2, "seed": 4,
               "dither": "diagonal", "dither_color": 2}),
    );
    assert!(count(&command, 1) > 10 && count(&command, 2) > 10);
    assert_eq!(picture(&by_hand), picture(&command));
}

#[test]
fn a_dither_colour_needs_a_pattern_and_a_palette_index() {
    let mut s = blank(4, 4);
    let e = run(
        &mut s,
        "pixels",
        json!({"points": [[0, 0]], "color": 1, "dither_color": 2}),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("needs a dither pattern"), "{e}");
    let e = run(
        &mut s,
        "pixels",
        json!({"points": [[0, 0]], "color": 1, "dither": "checker", "dither_color": 200}),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("200"), "{e}");
}
