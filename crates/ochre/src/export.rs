//! `ochre export`: every picture a document makes, from the command line.
//! It opens the file in a session of its own and runs the same
//! export commands an agent would, so the files match what the window and
//! MCP write.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ochre_core::Session;
use serde_json::{Value, json};

/// One kind of output.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Png,
    Layers,
    Sheet,
    Gif,
    Frames,
    Tileset,
    Tiled,
}

impl What {
    const ALL: [(What, &'static str); 7] = [
        (What::Png, "--png"),
        (What::Layers, "--layers"),
        (What::Sheet, "--sheet"),
        (What::Gif, "--gif"),
        (What::Frames, "--frames"),
        (What::Tileset, "--tileset"),
        (What::Tiled, "--tiled"),
    ];

    fn from_flag(flag: &str) -> Option<What> {
        Self::ALL.iter().find(|(_, f)| *f == flag).map(|(w, _)| *w)
    }

    fn flag(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(w, _)| *w == self)
            .map_or("", |(_, f)| f)
    }
}

#[derive(Debug)]
pub struct ExportOptions {
    pub file: PathBuf,
    pub out: PathBuf,
    pub scale: u32,
    /// Empty: everything the document has.
    pub what: Vec<What>,
}

impl ExportOptions {
    pub fn parse(args: &[String]) -> Result<Self, String> {
        let mut file = None;
        let mut out = PathBuf::from(".");
        let mut scale = 1;
        let mut what = Vec::new();
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--out" => out = it.next().ok_or("--out needs a folder")?.into(),
                "--scale" => {
                    let n = it.next().ok_or("--scale needs a whole number")?;
                    scale = n
                        .parse()
                        .ok()
                        .filter(|s| (1..=64).contains(s))
                        .ok_or_else(|| format!("--scale takes 1 to 64, not \"{n}\""))?;
                }
                flag if flag.starts_with("--") => match What::from_flag(flag) {
                    Some(w) if !what.contains(&w) => what.push(w),
                    Some(_) => {}
                    None => return Err(format!("unknown option {flag}")),
                },
                path if file.is_none() => file = Some(PathBuf::from(path)),
                extra => return Err(format!("unexpected argument \"{extra}\"")),
            }
        }
        Ok(Self {
            file: file.ok_or("export needs a .ochre file")?,
            out,
            scale,
            what,
        })
    }
}

/// A name made safe for a file: letters, digits, `-` and `_` kept, the
/// rest `_`.
fn safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() { "_".into() } else { s }
}

/// A file name for each of `names`, no two the same even where capitals do
/// not count (Windows): a name already used gets a number after it.
fn file_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let plain: Vec<String> = names.map(safe).collect();
    let mut taken: HashSet<String> = plain.iter().map(|n| n.to_lowercase()).collect();
    let mut used = HashSet::new();
    let mut out = Vec::with_capacity(plain.len());
    for (i, name) in plain.into_iter().enumerate() {
        if used.insert(name.to_lowercase()) {
            out.push(name);
            continue;
        }
        let numbered = (i..)
            .map(|n| format!("{name}-{n}"))
            .find(|n| taken.insert(n.to_lowercase()))
            .expect("a free number exists");
        out.push(numbered);
    }
    out
}

/// Runs one command, its arguments given as JSON.
fn run(session: &mut Session, name: &str, args: Value) -> Result<String, String> {
    let args = args.as_object().expect("arguments are an object");
    session
        .run(name, args)
        .map(|o| o.summary)
        .map_err(|e| format!("{name}: {e}"))
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// Writes the outputs; returns a line for each file or group of files.
pub fn export(options: &ExportOptions) -> Result<Vec<String>, String> {
    let mut session = Session::default();
    run(&mut session, "open", json!({ "path": text(&options.file) }))?;
    std::fs::create_dir_all(&options.out)
        .map_err(|e| format!("could not create {}: {e}", options.out.display()))?;
    let stem = options
        .file
        .file_stem()
        .map_or("ochre".into(), |s| s.to_string_lossy().into_owned());
    let doc = session.document();
    let animations: Vec<String> = doc.animations().iter().map(|a| a.name.clone()).collect();
    let layers: Vec<(String, bool)> = doc
        .layers()
        .iter()
        .map(|l| (l.props.name.clone(), l.props.visible))
        .collect();
    let groups: Vec<bool> = doc.groups().iter().map(|g| g.visible).collect();
    let animation_files = file_names(animations.iter().map(String::as_str));
    let layer_files = file_names(layers.iter().map(|(name, _)| name.as_str()));
    let has_tiles = doc.grid().is_some() && !doc.tiles().is_empty();

    let asked = !options.what.is_empty();
    let what = if asked {
        options.what.clone()
    } else {
        let mut all = vec![What::Png];
        if !animations.is_empty() {
            all.extend([What::Sheet, What::Gif]);
        }
        if has_tiles {
            all.extend([What::Tileset, What::Tiled]);
        }
        all
    };
    for &w in &what {
        let missing = match w {
            What::Sheet | What::Gif | What::Frames if animations.is_empty() => {
                Some("the document has no animations")
            }
            What::Tileset | What::Tiled if !has_tiles => Some("the document has no tiles"),
            _ => None,
        };
        if let Some(why) = missing {
            return Err(format!("{}: {why}", w.flag()));
        }
    }

    let scale = options.scale;
    let at = |name: String| options.out.join(name);
    let mut lines = Vec::new();
    for w in what {
        match w {
            What::Png => {
                let path = at(format!("{stem}.png"));
                lines.push(run(
                    &mut session,
                    "export_png",
                    json!({ "path": text(&path), "scale": scale }),
                )?);
            }
            What::Layers => {
                // Each layer alone, whether it or its group is hidden, at
                // its own opacity and blend; what was visible is put back
                // after.
                for g in 0..groups.len() {
                    run(
                        &mut session,
                        "set_group",
                        json!({ "group": g, "visible": true }),
                    )?;
                }
                for (i, file) in layer_files.iter().enumerate() {
                    for j in 0..layers.len() {
                        run(
                            &mut session,
                            "set_layer",
                            json!({ "layer": j, "visible": i == j }),
                        )?;
                    }
                    let path = at(format!("{stem}-{file}.png"));
                    lines.push(run(
                        &mut session,
                        "export_png",
                        json!({ "path": text(&path), "scale": scale }),
                    )?);
                }
                for (j, (_, visible)) in layers.iter().enumerate() {
                    run(
                        &mut session,
                        "set_layer",
                        json!({ "layer": j, "visible": visible }),
                    )?;
                }
                for (g, visible) in groups.iter().enumerate() {
                    run(
                        &mut session,
                        "set_group",
                        json!({ "group": g, "visible": visible }),
                    )?;
                }
            }
            What::Sheet => {
                let path = at(format!("{stem}-sheet.png"));
                lines.push(run(
                    &mut session,
                    "export_sheet",
                    json!({ "path": text(&path), "scale": scale }),
                )?);
            }
            What::Gif => {
                for (name, file) in animations.iter().zip(&animation_files) {
                    let path = at(format!("{stem}-{file}.gif"));
                    lines.push(run(
                        &mut session,
                        "export_gif",
                        json!({ "path": text(&path), "name": name, "scale": scale }),
                    )?);
                }
            }
            What::Frames => {
                let folder = at(format!("{stem}-frames"));
                for (name, file) in animations.iter().zip(&animation_files) {
                    // export_frames names the files after the animation, so
                    // one whose file name is taken goes by another for now.
                    let renamed = *file != safe(name);
                    let called = if renamed { file } else { name };
                    if renamed {
                        run(
                            &mut session,
                            "set_animation",
                            json!({ "name": name, "rename": file }),
                        )?;
                    }
                    let line = run(
                        &mut session,
                        "export_frames",
                        json!({ "folder": text(&folder), "name": called, "scale": scale }),
                    )?;
                    if renamed {
                        run(
                            &mut session,
                            "set_animation",
                            json!({ "name": file, "rename": name }),
                        )?;
                    }
                    lines.push(line.replacen(&format!("\"{called}\""), &format!("\"{name}\""), 1));
                }
            }
            What::Tileset => {
                let path = at(format!("{stem}-tiles.png"));
                lines.push(run(
                    &mut session,
                    "export_tileset",
                    json!({ "path": text(&path), "scale": scale }),
                )?);
            }
            What::Tiled => {
                let path = at(format!("{stem}.tmx"));
                lines.push(run(
                    &mut session,
                    "export_tiled",
                    json!({ "path": text(&path) }),
                )?);
            }
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn options_parse_and_explain_mistakes() {
        let o = ExportOptions::parse(&args(&[
            "a.ochre", "--gif", "--out", "x", "--gif", "--scale", "3",
        ]))
        .unwrap();
        assert_eq!(o.what, [What::Gif]);
        assert_eq!((o.out, o.scale), (PathBuf::from("x"), 3));
        let o = ExportOptions::parse(&args(&["a.ochre"])).unwrap();
        assert!(o.what.is_empty());
        let err = |w: &[&str]| ExportOptions::parse(&args(w)).unwrap_err();
        assert!(err(&["--png"]).contains("needs a .ochre file"));
        assert!(err(&["a.ochre", "--scale", "0"]).contains("1 to 64"));
        assert!(err(&["a.ochre", "--webp"]).contains("unknown option --webp"));
        assert!(err(&["a.ochre", "b.ochre"]).contains("unexpected"));
    }

    #[test]
    fn names_are_made_safe_for_files() {
        assert_eq!(safe("Walk left"), "Walk_left");
        assert_eq!(safe("a/b:c"), "a_b_c");
        assert_eq!(safe(""), "_");
    }

    #[test]
    fn no_two_names_make_the_same_file() {
        let names = |n: &[&str]| file_names(n.iter().copied());
        assert_eq!(names(&["Walk", "run"]), ["Walk", "run"]);
        assert_eq!(names(&["Walk", "walk"]), ["Walk", "walk-1"]);
        assert_eq!(names(&["a b", "a_b", "a_b-1"]), ["a_b", "a_b-2", "a_b-1"]);
    }
}
