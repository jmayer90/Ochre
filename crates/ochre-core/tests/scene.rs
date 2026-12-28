//! A mock scene at game zoom under the project's lighting.

use ochre_core::{Error, Outcome, Session};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> Result<Outcome, Error> {
    s.run(name, args.as_object().expect("an object"))
}

fn ok(s: &mut Session, name: &str, args: Value) -> Outcome {
    run(s, name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

#[test]
fn a_scene_uses_the_projects_file_beside_the_document() {
    let dir = std::env::temp_dir().join(format!("ochre-scene-{}", std::process::id()));
    let maps = dir.join("maps");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&maps).unwrap();

    let mut s = Session::default();
    ok(
        &mut s,
        "new_document",
        json!({"width": 40, "height": 20, "palette": ["#00000000", "#80a060", "#ffcc66"]}),
    );
    ok(
        &mut s,
        "rect",
        json!({"x": 0, "y": 0, "width": 40, "height": 20, "color": 1, "filled": true}),
    );
    ok(&mut s, "pixels", json!({"points": [[20, 10]], "color": 2}));
    ok(
        &mut s,
        "save",
        json!({"path": maps.join("town.ochre").display().to_string()}),
    );

    // No file yet: the placeholders, said plainly.
    let placeholder = ok(&mut s, "view_scene", json!({}));
    assert!(
        placeholder.summary.contains("placeholder"),
        "{}",
        placeholder.summary
    );
    let image = placeholder.image.unwrap();
    assert_eq!((image.width, image.height), (160, 80), "zoom 4");

    // The project's file, one folder up, is found and used.
    std::fs::write(
        dir.join("ochre-scene.json"),
        r##"{"zoom": 2, "screen": [16, 10], "default": "day",
            "conditions": {"day": {}, "night": {"tint": "#202050", "amount": 0.7,
                "lights": ["#ffcc66"], "glow_radius": 6}}}"##,
    )
    .unwrap();
    let day = ok(&mut s, "view_scene", json!({}));
    assert!(day.summary.contains("ochre-scene.json"), "{}", day.summary);
    assert!(
        day.summary.contains("conditions: day, night"),
        "{}",
        day.summary
    );
    let day = day.image.unwrap();
    assert_eq!(
        (day.width, day.height),
        (32, 20),
        "one 16x10 screen at zoom 2"
    );
    assert_eq!(&day.rgba[0..4], &[0x80, 0xa0, 0x60, 255], "day is as drawn");

    // Night: darker, with the lamp's glow round it.
    let at = |img: &ochre_core::Image, x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        img.rgba[i..i + 3].to_vec()
    };
    let region = json!({"condition": "night", "x": 12, "y": 2, "width": 16, "height": 16});
    let night = ok(&mut s, "view_scene", region).image.unwrap();
    let far = at(&night, 0, 0);
    let near = at(&night, 2 * 7, 2 * 8);
    let lamp = at(&night, 2 * 8, 2 * 8);
    assert!(far[0] < 0x80 / 2, "night is dark: {far:?}");
    assert!(
        near[0] > far[0] + 20,
        "the lamp lights the grass beside it: {near:?} vs {far:?}"
    );
    assert_eq!(lamp, vec![0xff, 0xcc, 0x66], "a light keeps its colour");

    // Mistakes are named.
    let e = run(&mut s, "view_scene", json!({"condition": "noon"}))
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("no condition \"noon\"; it has day, night"),
        "{e}"
    );
    std::fs::write(dir.join("ochre-scene.json"), "{\"zoom\": 99}").unwrap();
    let e = run(&mut s, "view_scene", json!({}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("ochre-scene.json") && e.contains("zoom"), "{e}");
    std::fs::write(dir.join("ochre-scene.json"), "{\"zoom\": 16}").unwrap();
    ok(&mut s, "new_document", json!({"width": 300, "height": 20}));
    ok(
        &mut s,
        "save",
        json!({"path": maps.join("wide.ochre").display().to_string()}),
    );
    let e = run(
        &mut s,
        "view_scene",
        json!({"x": 0, "y": 0, "width": 300, "height": 20}),
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("4096"), "{e}");
    std::fs::remove_dir_all(dir).unwrap();
}
