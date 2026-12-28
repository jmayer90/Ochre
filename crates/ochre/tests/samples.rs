//! The sample command files run cleanly through the real program.

use std::path::Path;
use std::process::Command;

fn run_sample(name: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::temp_dir().join(format!("ochre-samples-{}-{name}", std::process::id()));
    std::fs::create_dir_all(root.join("target/samples")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .current_dir(&root)
        .args(["run", &format!("samples/{name}.jsonl"), "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout).into_owned();
    assert!(
        result.status.success(),
        "{name} failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(out.join(format!("{name}-view-01.png")).exists());
    std::fs::remove_dir_all(&out).unwrap();
    stdout
}

#[test]
fn lantern_sample_is_one_undo_step() {
    let out = run_sample("lantern-16");
    assert!(out.contains("Transaction \"Lantern\" ended: 16 edits, one undo step"));
    assert!(out.contains("Undid lantern"));
    assert!(out.contains("Redid lantern"));
}

#[test]
fn shapes_sample_runs() {
    let out = run_sample("shapes");
    assert!(out.contains("Fill: 45 pixels changed"));
}

#[test]
fn villager_sample_runs_with_views_after_edits() {
    let out = run_sample("villager-16");
    assert!(out.contains("Transaction \"Villager\" ended: 21 edits, one undo step"));
    assert!(out.contains("villager-16-view-03.png"));
}

#[test]
fn layered_lantern_saves_and_reopens() {
    let out = run_sample("lantern-layers");
    assert!(out.contains("Saved target/samples/lantern.ochre"));
    assert!(out.contains("Opened target/samples/lantern.ochre: 16x16, 2 layers, 8 colours"));
}

#[test]
fn errors_name_the_line() {
    let dir = std::env::temp_dir().join(format!("ochre-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("bad.jsonl");
    std::fs::write(&file, "# comment\n\n{\"cmd\": \"undo\"}\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_ochre"))
        .args(["run"])
        .arg(&file)
        .arg("--out")
        .arg(&dir)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(stderr.trim(), "line 3: there is nothing to undo");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tiles_sample_edits_every_copy() {
    let out = run_sample("tiles");
    assert!(out.contains("Added tile 1 from the slot"), "{out}");
    assert!(out.contains("Placed tile 1 (turned 270°)"), "{out}");
}

#[test]
fn symmetry_sample_mirrors_eight_ways_and_per_tile() {
    let out = run_sample("symmetry");
    assert!(
        out.contains(r"Symmetry: left-right, top-bottom, diagonal \ and diagonal /"),
        "{out}"
    );
    assert!(out.contains("Line: 40 pixels changed"), "{out}");
}

#[test]
fn animation_sample_plays_and_exports() {
    let out = run_sample("animation");
    assert!(
        out.contains(
            "Added animation \"bounce\": 4 frames from column 0, row 0, 90 ms each, ping-pong"
        ),
        "{out}"
    );
    assert!(out.contains("one round 610 ms"), "{out}");
    assert!(out.contains("-view-01.gif"), "{out}");
    assert!(
        out.contains("Exported \"bounce\" as a GIF of 6 frames"),
        "{out}"
    );
}

#[test]
fn terrain_sample_generates_paints_and_exports() {
    let out = run_sample("terrain");
    assert!(
        out.contains("Generated terrain set \"pond\" (blob, edges and corners): 48 tiles, 48 new"),
        "{out}"
    );
    assert!(out.contains("Painted water at 11 slots"), "{out}");
    assert!(!out.contains("roughly"), "{out}");
    assert!(out.contains("1 terrain set"), "{out}");
}

#[test]
fn night_street_sample_shows_three_scenes() {
    let out = run_sample("night-street");
    assert!(out.contains("Scene of 64x40 at (0, 0), zoom 4"), "{out}");
    assert!(out.contains("night lighting"), "{out}");
    assert!(out.contains("night-street-view-03.png"), "{out}");
}

#[test]
fn three_terrains_are_generated_a_pair_at_a_time() {
    let out = run_sample("terrain-three");
    assert!(
        out.contains("Added to terrain set \"land\" (blob, edges and corners): 48 tiles, 46 new"),
        "{out}"
    );
    assert!(out.contains("terrains 1 sand, 2 water, 3 grass"), "{out}");
    assert!(
        out.contains("Painted grass at 11 slots: 11 slots changed"),
        "{out}"
    );
    assert!(!out.contains("roughly"), "{out}");
    assert!(
        out.contains("Tile mix: 0:6, 1, mirrored at random"),
        "{out}"
    );
}
