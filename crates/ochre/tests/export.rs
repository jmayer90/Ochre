//! `ochre export` writes a document's pictures through the real program.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use ochre_core::Session;
use serde_json::{Value, json};

fn ok(s: &mut Session, name: &str, args: Value) {
    s.run(name, args.as_object().unwrap())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// A folder of the test's own, deleted with everything in it at the end,
/// also when the test fails.
struct Scratch(std::path::PathBuf);

impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scratch(name: &str) -> Scratch {
    let dir = std::env::temp_dir().join(format!("ochre-export-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    Scratch(dir)
}

/// Saves `doc.ochre` in `dir`: 8x4 in 2x2 tiles, two tiles, an animation
/// over two slots, and a second layer, hidden, named "Top / sky".
fn save_document(dir: &Path, tiles: bool) -> PathBuf {
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 4}));
    ok(
        &mut s,
        "pixels",
        json!({"points": [[0, 0], [3, 1]], "color": 1}),
    );
    if tiles {
        ok(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 2, "tile_height": 2}),
        );
        ok(&mut s, "add_tiles", json!({"layer": 0}));
        ok(
            &mut s,
            "add_animation",
            json!({"name": "two step", "x": 0, "y": 0, "frames": 2}),
        );
    }
    ok(&mut s, "add_layer", json!({"name": "Top / sky"}));
    ok(&mut s, "pixels", json!({"points": [[7, 3]], "color": 2}));
    ok(&mut s, "set_layer", json!({"visible": false}));
    let path = dir.join("doc.ochre");
    ok(&mut s, "save", json!({"path": path.to_str().unwrap()}));
    path
}

fn export(args: &[&str], file: &Path, out: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ochre"))
        .arg("export")
        .arg(file)
        .arg("--out")
        .arg(out)
        .args(args)
        .output()
        .unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn png_size(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap();
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    (word(16), word(20))
}

#[test]
fn with_nothing_asked_it_writes_everything_the_document_has() {
    let dir = scratch("all");
    let file = save_document(&dir, true);
    let out = dir.join("out");
    let result = export(&[], &file, &out);
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        files(&out),
        [
            "doc-sheet.json",
            "doc-sheet.png",
            "doc-tiles.png",
            "doc-tileset.png",
            "doc-two_step.gif",
            "doc.png",
            "doc.tmx",
            "doc.tsx",
        ]
    );
    assert_eq!(png_size(&out.join("doc.png")), (8, 4));
    assert!(stdout.contains("Exported for Tiled"), "{stdout}");
}

#[test]
fn layers_and_frames_are_written_on_request_at_a_scale() {
    let dir = scratch("layers");
    let file = save_document(&dir, true);
    let out = dir.join("out");
    let result = export(&["--layers", "--frames", "--scale", "2"], &file, &out);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        files(&out),
        ["doc-Layer_1.png", "doc-Top___sky.png", "doc-frames"]
    );
    assert_eq!(png_size(&out.join("doc-Layer_1.png")), (16, 8));
    // The hidden layer is written alone, and only its own pixel (7, 3),
    // twice the size, shows.
    let mut top = Session::default();
    let path = out.join("doc-Top___sky.png");
    ok(&mut top, "open", json!({"path": path.to_str().unwrap()}));
    let shown: Vec<usize> = (0..top.document().pixels().len())
        .filter(|&i| top.document().pixels()[i] != 0)
        .collect();
    assert_eq!(shown, [6 * 16 + 14, 6 * 16 + 15, 7 * 16 + 14, 7 * 16 + 15]);
    assert_eq!(files(&out.join("doc-frames")).len(), 2);
}

#[test]
fn asking_for_what_the_document_lacks_is_an_error() {
    let dir = scratch("lacks");
    let file = save_document(&dir, false);
    let out = dir.join("out");
    let result = export(&["--png", "--tiled"], &file, &out);
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("--tiled: the document has no tiles"),
        "{stderr}"
    );
    assert!(
        !out.join("doc.png").exists(),
        "nothing written before the check"
    );
    let result = export(&[], &file, &out);
    assert!(result.status.success());
    assert_eq!(files(&out), ["doc.png"]);
}

/// Whether any pixel of the PNG at `path` shows.
fn shows_anything(path: &Path) -> bool {
    let mut s = Session::default();
    ok(&mut s, "open", json!({"path": path.to_str().unwrap()}));
    s.document().pixels().iter().any(|&p| p != 0)
}

#[test]
fn a_layer_in_a_hidden_group_is_written() {
    let dir = scratch("group");
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 4, "height": 4}));
    ok(&mut s, "add_layer", json!({"name": "Hat"}));
    ok(&mut s, "pixels", json!({"points": [[1, 1]], "color": 2}));
    ok(&mut s, "add_group", json!({"name": "Clothes"}));
    ok(&mut s, "set_group", json!({"group": 0, "visible": false}));
    let file = dir.join("doc.ochre");
    ok(&mut s, "save", json!({"path": file.to_str().unwrap()}));
    let out = dir.join("out");
    let result = export(&["--layers", "--png"], &file, &out);
    assert!(result.status.success());
    assert!(shows_anything(&out.join("doc-Hat.png")));
    assert!(
        !shows_anything(&out.join("doc.png")),
        "the group is hidden again after"
    );
}

#[test]
fn animations_whose_names_differ_only_in_capitals_keep_their_own_files() {
    let dir = scratch("capitals");
    let mut s = Session::default();
    ok(&mut s, "new_document", json!({"width": 8, "height": 4}));
    ok(
        &mut s,
        "set_tile_grid",
        json!({"tile_width": 2, "tile_height": 2}),
    );
    for (name, y, frames) in [("Walk", 0, 2), ("walk", 2, 3)] {
        ok(
            &mut s,
            "add_animation",
            json!({"name": name, "x": 0, "y": y, "frames": frames}),
        );
    }
    let file = dir.join("doc.ochre");
    ok(&mut s, "save", json!({"path": file.to_str().unwrap()}));
    let out = dir.join("out");
    let result = export(&["--gif", "--frames"], &file, &out);
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success(), "{stdout}");
    assert_eq!(
        files(&out),
        ["doc-Walk.gif", "doc-frames", "doc-walk-1.gif"]
    );
    assert_eq!(
        files(&out.join("doc-frames")),
        [
            "Walk-00.png",
            "Walk-01.png",
            "walk-1-00.png",
            "walk-1-01.png",
            "walk-1-02.png",
        ]
    );
    assert!(stdout.contains("3 frames of \"walk\""), "{stdout}");
}

#[test]
fn it_says_its_version() {
    let result = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(
        String::from_utf8_lossy(&result.stdout).trim(),
        format!("ochre {}", env!("CARGO_PKG_VERSION"))
    );
}
