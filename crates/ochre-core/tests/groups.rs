//! Groups of layers and merging down with tile links.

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

/// Each layer's name and group, bottom first.
fn stack(s: &Session) -> Vec<(String, Option<u16>)> {
    s.document()
        .layers()
        .iter()
        .map(|l| (l.props.name.clone(), l.props.group))
        .collect()
}

fn names(s: &Session) -> Vec<String> {
    stack(s).into_iter().map(|(n, _)| n).collect()
}

/// Four layers A (bottom) to D, each with one pixel of its own colour.
fn four() -> Session {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 4, "height": 1}));
    ok(&mut s, "set_layer", json!({"layer": 0, "name": "A"}));
    for (i, name) in ["B", "C", "D"].iter().enumerate() {
        ok(&mut s, "add_layer", json!({"name": name}));
        ok(
            &mut s,
            "pixels",
            json!({"points": [[i + 1, 0]], "color": i + 2}),
        );
    }
    ok(&mut s, "select_layer", json!({"layer": 0}));
    ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
    s
}

#[test]
fn a_group_hides_dims_and_solos_its_layers() {
    let mut s = four();
    ok(&mut s, "select_layer", json!({"layer": 2}));
    let out = ok(&mut s, "add_group", json!({"name": "Trees"}));
    assert_eq!(out.data.unwrap()["group"], 0);
    ok(&mut s, "set_layer", json!({"layer": 1, "group": 0}));
    assert_eq!(
        stack(&s),
        [
            ("A".into(), None),
            ("B".into(), Some(0)),
            ("C".into(), Some(0)),
            ("D".into(), None)
        ]
    );
    let d = s.document();
    assert_eq!(d.group_span(0), Some((1, 2)));

    ok(&mut s, "set_group", json!({"group": 0, "visible": false}));
    assert_eq!(s.document().shown_layers(), [0, 3]);
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().shown_layers(), [0, 1, 2, 3]);

    ok(&mut s, "set_layer", json!({"layer": 2, "opacity": 128}));
    ok(&mut s, "set_group", json!({"group": 0, "opacity": 128}));
    assert_eq!(s.document().layer_opacity(2), 64);
    assert_eq!(s.document().layer_opacity(1), 128);
    assert_eq!(s.document().layer_opacity(0), 255);

    // Solo and mute are for now: not undo steps.
    let depth = s.history().undo_depth();
    ok(&mut s, "set_group", json!({"group": 0, "solo": true}));
    assert_eq!(s.document().shown_layers(), [1, 2]);
    ok(
        &mut s,
        "set_group",
        json!({"group": 0, "solo": false, "mute": true}),
    );
    assert_eq!(s.document().shown_layers(), [0, 3]);
    assert_eq!(s.history().undo_depth(), depth);
    let info = ok(&mut s, "info", json!({})).data.unwrap();
    assert_eq!(info["groups"][0]["name"], "Trees");
    assert_eq!(info["groups"][0]["layers"], json!([1, 2]));
    assert_eq!(info["layers"][1]["group"], 0);
}

#[test]
fn layers_join_and_leave_groups_and_stay_together() {
    let mut s = four();
    ok(&mut s, "add_group", json!({"layer": 0}));
    // D joins from the far end: it moves down beside A.
    let out = ok(&mut s, "set_layer", json!({"layer": 3, "group": 0}));
    assert!(out.summary.contains("moved from 3 to 1"), "{}", out.summary);
    assert_eq!(names(&s), ["A", "D", "B", "C"]);
    ok(&mut s, "set_layer", json!({"layer": 2, "group": 0}));
    assert_eq!(names(&s), ["A", "D", "B", "C"], "B is beside it already");
    assert_eq!(s.document().group_span(0), Some((0, 2)));

    // Leaving from the middle moves it out, above the group.
    ok(&mut s, "set_layer", json!({"layer": 1, "group": -1}));
    assert_eq!(
        stack(&s),
        [
            ("A".into(), Some(0)),
            ("B".into(), Some(0)),
            ("D".into(), None),
            ("C".into(), None)
        ]
    );
    // One undo step puts it back in the middle, in the group.
    ok(&mut s, "undo", json!({}));
    assert_eq!(names(&s), ["A", "D", "B", "C"]);
    assert_eq!(s.document().layers()[1].props.group, Some(0));
    ok(&mut s, "redo", json!({}));

    // Moving a layer into the middle of a group puts it in.
    ok(&mut s, "move_layer", json!({"layer": 3, "to": 1}));
    assert_eq!(
        stack(&s),
        [
            ("A".into(), Some(0)),
            ("C".into(), Some(0)),
            ("B".into(), Some(0)),
            ("D".into(), None)
        ]
    );
    // And moving one away from the rest takes it out.
    ok(&mut s, "move_layer", json!({"layer": 0, "to": 3}));
    assert_eq!(stack(&s)[3], ("A".into(), None));
    // A layer added above a grouped layer is in its group.
    ok(&mut s, "select_layer", json!({"layer": 0}));
    ok(&mut s, "add_layer", json!({"name": "E"}));
    assert_eq!(stack(&s)[1], ("E".into(), Some(0)));
}

#[test]
fn deleting_a_group_keeps_its_layers() {
    let mut s = four();
    ok(&mut s, "add_group", json!({"name": "First", "layer": 0}));
    ok(&mut s, "add_group", json!({"name": "Second", "layer": 3}));
    let out = ok(&mut s, "delete_group", json!({"group": 0}));
    assert!(out.summary.contains("its 1 layers stay"), "{}", out.summary);
    assert_eq!(s.document().groups().len(), 1);
    assert_eq!(s.document().groups()[0].name, "Second");
    assert_eq!(stack(&s)[0], ("A".into(), None));
    assert_eq!(stack(&s)[3], ("D".into(), Some(0)), "renumbered");
    ok(&mut s, "undo", json!({}));
    assert_eq!(s.document().groups().len(), 2);
    assert_eq!(stack(&s)[0], ("A".into(), Some(0)));
    assert_eq!(stack(&s)[3], ("D".into(), Some(1)));
    let e = err(&mut s, "delete_group", json!({"group": 5}));
    assert!(e.contains("no group 5"), "{e}");
    let e = err(&mut s, "set_layer", json!({"layer": 1, "group": 7}));
    assert!(e.contains("no group 7"), "{e}");
}

#[test]
fn groups_are_saved_and_the_format_version_only_rises_when_needed() {
    let dir = std::env::temp_dir().join(format!("ochre-groups-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plain = dir.join("plain.ochre");
    let grouped = dir.join("grouped.ochre");
    let mut s = four();
    ok(&mut s, "save", json!({"path": plain.display().to_string()}));
    ok(&mut s, "add_group", json!({"name": "Trees", "layer": 1}));
    ok(&mut s, "set_layer", json!({"layer": 2, "group": 0}));
    ok(
        &mut s,
        "set_group",
        json!({"group": 0, "opacity": 100, "visible": false, "open": false, "solo": true}),
    );
    ok(
        &mut s,
        "save",
        json!({"path": grouped.display().to_string()}),
    );

    // The description is stored uncompressed, so its text is in the file.
    let says = |path: &std::path::Path, text: &str| {
        let bytes = std::fs::read(path).unwrap();
        bytes.windows(text.len()).any(|w| w == text.as_bytes())
    };
    assert!(says(&plain, "\"version\": 1,"));
    assert!(says(&grouped, "\"version\": 2,"));

    let mut back = Session::default();
    ok(
        &mut back,
        "open",
        json!({"path": grouped.display().to_string()}),
    );
    let g = &back.document().groups()[0];
    assert_eq!(
        (g.name.as_str(), g.visible, g.opacity, g.open, g.view.solo),
        ("Trees", false, 100, false, false),
        "solo is not saved"
    );
    assert_eq!(stack(&back), stack(&s));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn merging_down_keeps_or_drops_the_lower_layers_tile_links() {
    let tiled = || {
        let mut s = Session::default();
        ok(&mut s, "new_document", json!({"width": 4, "height": 2}));
        ok(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 2, "tile_height": 2}),
        );
        ok(&mut s, "pixels", json!({"points": [[0, 0]], "color": 1}));
        ok(&mut s, "add_tile", json!({"x": 0, "y": 0}));
        ok(&mut s, "place_tile", json!({"tile": 0, "x": 2, "y": 0}));
        ok(&mut s, "add_layer", json!({}));
        ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 2}));
        s
    };
    let row = |s: &Session, y: usize| -> String {
        s.document().layers()[0].pixels()[y * 4..y * 4 + 4]
            .iter()
            .map(|&v| char::from(b'0' + v))
            .collect()
    };

    let mut keep = tiled();
    ok(&mut keep, "merge_down", json!({"keep_links": true}));
    assert_eq!(
        (row(&keep, 0), row(&keep, 1)),
        ("1010".into(), "0202".into())
    );
    let d = keep.document();
    assert!(d.layers()[0].slot(0).is_some() && d.layers()[0].slot(1).is_some());
    assert_eq!(&*d.tiles()[0], &[1, 0, 0, 2]);

    let mut unlink = tiled();
    ok(&mut unlink, "merge_down", json!({}));
    assert_eq!(
        (row(&unlink, 0), row(&unlink, 1)),
        ("1010".into(), "0200".into())
    );
    let d = unlink.document();
    assert!(
        d.layers()[0].slot(0).is_none(),
        "the changed slot is unlinked"
    );
    assert!(d.layers()[0].slot(1).is_some());
    assert_eq!(&*d.tiles()[0], &[1, 0, 0, 0]);
}
