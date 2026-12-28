//! `ochre`: the Ochre window, its MCP server, and the headless runner.
//!
//! ```text
//! ochre [<file.ochre>]
//! ochre run <commands.jsonl> [--out <folder>] [--json] [--time]
//! ochre export <file.ochre> [--out <folder>] [--scale <n>] [--png] ...
//! ochre mcp
//! ochre commands
//! ochre install | uninstall
//! ochre --version
//! ```
//!
//! This is `ochre-app`, built as a Windows program so the window opens with
//! no console window beside it. Terminals and agents run it through `ochre`
//! ([`front.rs`](front.rs)), which passes its input and output through.

#![cfg_attr(windows, windows_subsystem = "windows")]

mod export;
mod files;
mod install;
mod keymap;
mod link;
mod mcp;
mod prefs;
mod recovery;
mod tools;
mod window;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use ochre_core::{COMMANDS, ParamKind, Session, render};
use serde_json::{Map, Value};

const USAGE: &str = "\
Ochre: a pixel-art and tile editor an agent can drive.

Usage:
  ochre [<file.ochre>]
      Open the Ochre window, with the file if given. While it is open, an
      agent using \"ochre mcp\" draws in it and you watch the changes live.
  ochre run <commands.jsonl> [--out <folder>] [--json] [--time]
      Run a command file: one JSON object per line, such as
        {\"cmd\": \"line\", \"x0\": 0, \"y0\": 0, \"x1\": 7, \"y1\": 3, \"color\": 1}
      Blank lines and lines starting with # are skipped. Each view is saved
      as <file name>-view-NN.png in the output folder (default: the current
      folder), and an animation asked for as a GIF as <file name>-view-NN.gif.
      Stops at the first error.
      --json  print each result as JSON instead of a sentence
      --time  print how long each command took
  ochre export <file.ochre> [--out <folder>] [--scale <n>] [what...]
      Write the document's pictures into the output folder (default: the
      current folder), named after the file. What to write; with none
      given, everything the document has (--png, and --sheet and --gif if
      it has animations, --tileset and --tiled if it has tiles):
      --png      the whole picture, <name>.png
      --layers   each layer alone, <name>-<layer>.png
      --sheet    the animations as a sprite sheet, <name>-sheet.png and .json
      --gif      each animation as <name>-<animation>.gif
      --frames   each animation's frames as PNGs in <name>-frames
      --tileset  the tileset picture, <name>-tiles.png
      --tiled    a Tiled map and tileset, <name>.tmx, .tsx, -tileset.png
      --scale    whole-number scale for the pictures, 1 to 64 (not Tiled's)
  ochre mcp
      Serve every command as an MCP tool over standard input and output,
      for an agent such as Claude Code. See .mcp.json. When the Ochre
      window is open, commands act on its document; otherwise on a
      document of the server's own.
  ochre commands
      List every command and its parameters.
  ochre install [--quiet]
      Install this copy of Ochre for you: into your programs folder, with
      a Start menu entry, .ochre files opening in Ochre and Ochre offered
      for PNG files. Asks first; --quiet asks nothing.
  ochre uninstall [--quiet] [--remove-settings]
      Remove the installed Ochre and everything it registered. Asks
      whether to delete its settings too; --quiet keeps them unless
      --remove-settings is given. Documents are never touched.
  ochre --version
      Say which version this is.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("run") => match RunOptions::parse(&args[1..]) {
            Ok(options) => run(&options),
            Err(message) => fail(&message),
        },
        Some("export") => match export::ExportOptions::parse(&args[1..]) {
            Ok(options) => match export::export(&options) {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    eprintln!("ochre export: {message}");
                    ExitCode::FAILURE
                }
            },
            Err(message) => fail(&message),
        },
        Some("mcp") if args.len() == 1 => match mcp::serve() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("ochre mcp: {e}");
                ExitCode::FAILURE
            }
        },
        Some("install") => install::main_install(&args[1..]),
        Some("uninstall") => install::main_uninstall(&args[1..]),
        Some("commands") if args.len() == 1 => {
            list_commands();
            ExitCode::SUCCESS
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("--version" | "-V") => {
            println!("ochre {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        None => open_window(None),
        Some(path)
            if args.len() == 1 && (path.ends_with(".ochre") || Path::new(path).is_file()) =>
        {
            open_window(Some(PathBuf::from(path)))
        }
        Some(other) => fail(&format!("unknown command \"{other}\"")),
    }
}

fn open_window(file: Option<PathBuf>) -> ExitCode {
    match window::run(file) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("ochre: {message}");
            ExitCode::FAILURE
        }
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("ochre: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

struct RunOptions {
    file: PathBuf,
    out: PathBuf,
    json: bool,
    time: bool,
}

impl RunOptions {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut file = None;
        let mut out = PathBuf::from(".");
        let (mut json, mut time) = (false, false);
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            match arg.as_str() {
                "--out" => {
                    out = it.next().ok_or("--out needs a folder")?.into();
                }
                "--json" => json = true,
                "--time" => time = true,
                flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
                path if file.is_none() => file = Some(PathBuf::from(path)),
                extra => return Err(format!("unexpected argument \"{extra}\"")),
            }
        }
        Ok(Self {
            file: file.ok_or("run needs a command file")?,
            out,
            json,
            time,
        })
    }
}

fn run(options: &RunOptions) -> ExitCode {
    let text = match std::fs::read_to_string(&options.file) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("ochre: could not read {}: {e}", options.file.display());
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::create_dir_all(&options.out) {
        eprintln!("ochre: could not create {}: {e}", options.out.display());
        return ExitCode::FAILURE;
    }
    let stem = options
        .file
        .file_stem()
        .map_or("ochre".into(), |s| s.to_string_lossy().into_owned());

    let mut session = Session::default();
    let mut views = 0;
    let started = Instant::now();
    for (number, line) in text.lines().enumerate().map(|(i, l)| (i + 1, l.trim())) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, args) = match parse_line(line) {
            Ok(parsed) => parsed,
            Err(message) => {
                eprintln!("line {number}: {message}");
                return ExitCode::FAILURE;
            }
        };
        let t = Instant::now();
        let ran =
            crate::keymap::run_command(&name, &args, crate::keymap::default_path().as_deref())
                .unwrap_or_else(|| session.run(&name, &args).map_err(|e| e.to_string()));
        let outcome = match ran {
            Ok(outcome) => outcome,
            Err(e) => {
                eprintln!("line {number}: {e}");
                return ExitCode::FAILURE;
            }
        };
        let elapsed = t.elapsed();

        let mut saved = None;
        let mut saved_gif = None;
        if let Some(image) = &outcome.image {
            views += 1;
            let path = options.out.join(format!("{stem}-view-{views:02}.png"));
            if let Err(message) = save_png(&path, image) {
                eprintln!("line {number}: {message}");
                return ExitCode::FAILURE;
            }
            saved = Some(path);
        }
        if let Some(gif) = &outcome.gif {
            let path = options.out.join(format!("{stem}-view-{views:02}.gif"));
            if let Err(e) = std::fs::write(&path, gif) {
                eprintln!("line {number}: could not write {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
            saved_gif = Some(path);
        }

        let mut report = if options.json {
            let mut json = outcome.to_json();
            if let Some(path) = &saved {
                json["saved"] = Value::String(path.display().to_string());
            }
            if let Some(path) = &saved_gif {
                json["saved_gif"] = Value::String(path.display().to_string());
            }
            json.to_string()
        } else {
            let mut s = format!("{number:>4}  {}", outcome.summary);
            let paths: Vec<String> = [&saved, &saved_gif]
                .into_iter()
                .flatten()
                .map(|p| p.display().to_string())
                .collect();
            if !paths.is_empty() {
                s.push_str(&format!(" -> {}", paths.join(", ")));
            }
            if let Some(data) = &outcome.data
                && name != "export_png"
            {
                s.push_str(&format!("\n      {data}"));
            }
            s
        };
        if options.time {
            report.push_str(&format!("  [{:.1} us]", elapsed.as_secs_f64() * 1e6));
        }
        println!("{report}");
    }
    if options.time {
        println!("total {:.2} ms", started.elapsed().as_secs_f64() * 1e3);
    }
    ExitCode::SUCCESS
}

/// Splits `{"cmd": "line", ...}` into the command name and its arguments.
fn parse_line(line: &str) -> Result<(String, Map<String, Value>), String> {
    let value: Value = serde_json::from_str(line).map_err(|e| format!("not valid JSON: {e}"))?;
    let Value::Object(mut map) = value else {
        return Err("each line must be a JSON object such as {\"cmd\": \"undo\"}".into());
    };
    match map.remove("cmd") {
        Some(Value::String(name)) => Ok((name, map)),
        _ => Err("each line needs \"cmd\" naming the command, such as \"line\"".into()),
    }
}

fn save_png(path: &Path, image: &ochre_core::Image) -> Result<(), String> {
    let bytes = render::encode_png(image).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| format!("could not write {}: {e}", path.display()))
}

fn list_commands() {
    for spec in COMMANDS {
        println!("{}\n    {}", spec.name, spec.summary);
        for p in spec.params {
            let kind = match p.kind {
                ParamKind::Integer { min, max } => format!("integer {min} to {max}"),
                ParamKind::Boolean => "true or false".into(),
                ParamKind::Text => "text".into(),
                ParamKind::ColorIndex => "palette index".into(),
                ParamKind::Points => "[[x, y], ...]".into(),
                ParamKind::Hex => "\"#rrggbb\"".into(),
                ParamKind::HexList => "[\"#rrggbb\", ...]".into(),
                ParamKind::Choice(words) => words.join(" or "),
                ParamKind::Half { max } => format!("number 0 to {max}, in steps of 0.5"),
                ParamKind::Number { min, max } => format!("number {min} to {max}"),
            };
            let need = if p.required { "" } else { ", optional" };
            println!("    {} ({kind}{need}): {}", p.name, p.summary);
        }
        println!();
    }
}
