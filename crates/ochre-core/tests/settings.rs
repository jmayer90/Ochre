//! Settings as commands.

use ochre_core::{Error, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

#[test]
fn settings_read_back_change_and_are_checked() {
    let mut s = Session::default();
    let all = ok(&mut s, "settings", json!({})).data.unwrap();
    assert_eq!(all["pen_size"], 1);
    assert_eq!(all["tool"], "pen");
    assert_eq!(all["grid"], true);

    ok(
        &mut s,
        "set_settings",
        json!({"pen_size": 6, "pen_shape": "square", "tool": "fill", "onion_next": true}),
    );
    let all = ok(&mut s, "settings", json!({})).data.unwrap();
    assert_eq!(
        (
            &all["pen_size"],
            &all["pen_shape"],
            &all["tool"],
            &all["onion_next"]
        ),
        (&json!(6), &json!("square"), &json!("fill"), &json!(true))
    );
    assert_eq!(s.settings_revision(), 1);

    // Never an undo step or an unsaved change.
    assert_eq!(s.history().undo_depth(), 0);
    assert!(!s.has_unsaved_changes());

    for (bad, says) in [
        (json!({"pen_size": 65}), "1 to 64"),
        (json!({"tool": "brush"}), "\"pen\""),
        (json!({"grid": "yes"}), "true or false"),
        (json!({"colour": 3}), "no parameter \"colour\""),
        (json!({}), "at least one"),
    ] {
        let e = run(&mut s, "set_settings", bad).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
    }
    // A refused change leaves every setting as it was.
    assert_eq!(ok(&mut s, "settings", json!({})).data.unwrap(), all);
}

#[test]
fn a_brush_over_the_limit_is_refused_not_cut() {
    let mut s = Session::default();
    let e = run(&mut s, "set_settings", json!({"pen_size": 50}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("over brush_limit 32"), "{e}");
    assert_eq!(s.settings()["pen_size"], 1);
    ok(
        &mut s,
        "set_settings",
        json!({"pen_size": 50, "brush_limit": 64}),
    );
    assert_eq!(s.settings()["pen_size"], 50);
    // A lower limit brings the brush down, and says so.
    let out = ok(&mut s, "set_settings", json!({"brush_limit": 16}));
    assert_eq!(s.settings()["pen_size"], 16);
    assert!(out.summary.contains("pen_size 16"), "{}", out.summary);
}

/// A command file that sets the tools and then draws gives the same
/// picture, and ends with the same settings, every time it runs.
#[test]
fn a_command_file_with_settings_replays_the_same() {
    let file = [
        ("new_document", json!({"width": 16, "height": 16})),
        (
            "set_settings",
            json!({"pen_size": 3, "texture_density": 50, "primary_color": 4}),
        ),
        (
            "stroke",
            json!({"points": [[1, 1], [14, 12]], "color": 4, "size": 3, "density": 50, "seed": 7}),
        ),
        ("set_settings", json!({"tool": "ellipse", "filled": true})),
        (
            "ellipse",
            json!({"x": 2, "y": 8, "width": 7, "height": 6, "color": 6, "filled": true}),
        ),
    ];
    let replay = || {
        let mut s = Session::default();
        for (name, args) in &file {
            ok(&mut s, name, args.clone());
        }
        let pixels: Vec<Option<u8>> = (0..16)
            .flat_map(|y| (0..16).map(move |x| (x, y)))
            .map(|(x, y)| s.document().get(x, y))
            .collect();
        (pixels, s.settings().clone())
    };
    let (a, sa) = replay();
    let (b, sb) = replay();
    assert_eq!(a, b);
    assert_eq!(sa, sb);
    assert_eq!(sa["tool"], "ellipse");
    assert!(a.contains(&Some(4)) && a.contains(&Some(6)));
}

#[test]
fn keys_belong_to_the_program() {
    let mut s = Session::default();
    let e = run(&mut s, "keys", json!({})).unwrap_err().to_string();
    assert!(e.contains("Ochre program"), "{e}");
    let e = run(&mut s, "set_key", json!({"keys": "F6"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("needs \"to\""), "{e}");
}
