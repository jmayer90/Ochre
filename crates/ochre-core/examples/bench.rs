//! Times common commands through the JSON command path the runner and MCP
//! use. Run in release:
//!
//! ```text
//! cargo run --release -p ochre-core --example bench
//! ```

use std::time::{Duration, Instant};

use ochre_core::render::{Backdrop, RenderOptions};
use ochre_core::session::FloatSource;
use ochre_core::{Command, FreeTransform, Ink, Session, TipShape, file, render};
use serde_json::{Value, json};

fn run(s: &mut Session, name: &str, args: Value) -> ochre_core::Outcome {
    s.run(name, args.as_object().unwrap())
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Runs `setup` then times `work`, `rounds` times; reports the median.
fn time<S>(label: &str, rounds: usize, mut setup: impl FnMut() -> S, mut work: impl FnMut(&mut S)) {
    let mut samples: Vec<Duration> = (0..rounds)
        .map(|_| {
            let mut state = setup();
            let t = Instant::now();
            work(&mut state);
            t.elapsed()
        })
        .collect();
    samples.sort();
    let median = samples[samples.len() / 2];
    println!("{label:<58} {:>10.3} ms", median.as_secs_f64() * 1e3);
}

fn blank(w: u32, h: u32) -> Session {
    let mut s = Session::default();
    run(&mut s, "new_document", json!({"width": w, "height": h}));
    s
}

/// A busy 256x256 picture: 1000 pseudo-random lines.
fn busy() -> Session {
    let mut s = blank(256, 256);
    lines(&mut s, 1000);
    s
}

fn lines(s: &mut Session, count: u32) {
    let mut seed = 12345u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) % 256
    };
    for _ in 0..count {
        let (x0, y0, x1, y1, c) = (next(), next(), next(), next(), 1 + next() % 15);
        run(
            s,
            "line",
            json!({"x0": x0, "y0": y0, "x1": x1, "y1": y1, "color": c}),
        );
    }
}

fn main() {
    println!("Ochre core timings (median), release build\n");

    time(
        "pixels: one pixel on 256x256",
        101,
        || blank(256, 256),
        |s| {
            run(s, "pixels", json!({"points": [[10, 10]], "color": 1}));
        },
    );
    time(
        "line: 64 px on 256x256",
        101,
        || blank(256, 256),
        |s| {
            run(
                s,
                "line",
                json!({"x0": 0, "y0": 0, "x1": 63, "y1": 40, "color": 1}),
            );
        },
    );
    time(
        "stroke: 200-point pen path, pixel-perfect",
        101,
        || blank(256, 256),
        |s| {
            let points: Vec<[i32; 2]> = (0..200).map(|i| [i, (i * i / 160) % 256]).collect();
            run(s, "stroke", json!({"points": points, "color": 1}));
        },
    );
    time(
        "1000 lines on 256x256 (as 1000 commands)",
        11,
        || blank(256, 256),
        |s| lines(s, 1000),
    );
    time(
        "ellipse: filled 64x64",
        101,
        || blank(256, 256),
        |s| {
            run(
                s,
                "ellipse",
                json!({"x": 0, "y": 0, "width": 64, "height": 64, "color": 1, "filled": true}),
            );
        },
    );
    time(
        "ellipse: filled 1024x1024",
        11,
        || blank(1024, 1024),
        |s| {
            run(
                s,
                "ellipse",
                json!({"x": 0, "y": 0, "width": 1024, "height": 1024, "color": 1, "filled": true}),
            );
        },
    );
    time(
        "fill: 64x64 blank area",
        101,
        || blank(64, 64),
        |s| {
            run(s, "fill", json!({"x": 0, "y": 0, "color": 1}));
        },
    );
    time(
        "fill: replace one colour everywhere, busy 256x256",
        21,
        busy,
        |s| {
            run(
                s,
                "fill",
                json!({"x": 0, "y": 0, "color": 15, "contiguous": false}),
            );
        },
    );
    time(
        "fill: 1024x1024 blank (1M pixels)",
        11,
        || blank(1024, 1024),
        |s| {
            run(s, "fill", json!({"x": 0, "y": 0, "color": 1}));
        },
    );
    time(
        "undo: the 1M-pixel fill",
        11,
        || {
            let mut s = blank(1024, 1024);
            run(&mut s, "fill", json!({"x": 0, "y": 0, "color": 1}));
            s
        },
        |s| {
            run(s, "undo", json!({}));
        },
    );
    time(
        "undo: a 1000-line transaction",
        11,
        || {
            let mut s = blank(256, 256);
            run(&mut s, "begin_transaction", json!({"name": "Lines"}));
            lines(&mut s, 1000);
            run(&mut s, "end_transaction", json!({}));
            s
        },
        |s| {
            run(s, "undo", json!({}));
        },
    );
    time(
        "view: 16x16 at zoom 16 with grid (256x256)",
        101,
        || blank(16, 16),
        |s| {
            run(s, "view", json!({"zoom": 16, "grid": true}));
        },
    );
    time("view: 64x64 at zoom 8 (512x512)", 51, busy, |s| {
        run(
            s,
            "view",
            json!({"zoom": 8, "x": 0, "y": 0, "width": 64, "height": 64}),
        );
    });
    time(
        "view: 256x256 at zoom 4 with grid (1024x1024)",
        21,
        busy,
        |s| {
            run(s, "view", json!({"zoom": 4, "grid": true}));
        },
    );
    time(
        "view + PNG encode: 16x16 at zoom 16",
        101,
        || blank(16, 16),
        |s| {
            let img = run(s, "view", json!({"zoom": 16})).image.unwrap();
            render::encode_png(&img).unwrap();
        },
    );
    time("view + PNG encode: busy 64x64 at zoom 8", 51, busy, |s| {
        let img = run(
            s,
            "view",
            json!({"zoom": 8, "x": 0, "y": 0, "width": 64, "height": 64}),
        )
        .image
        .unwrap();
        render::encode_png(&img).unwrap();
    });
    time("view + PNG encode: busy 256x256 at zoom 4", 21, busy, |s| {
        let img = run(s, "view", json!({"zoom": 4})).image.unwrap();
        render::encode_png(&img).unwrap();
    });

    println!(
        "
Drawing by hand: one mouse sample, and redrawing what it changed
"
    );
    for (label, w, h, layers) in [
        ("256x256, 4 layers", 256, 256, 4),
        ("1024x1024, 8 layers", 1024, 1024, 8),
    ] {
        let doc = layered(w, h, layers);
        for (size, shape) in [
            (1, TipShape::Round),
            (8, TipShape::Round),
            (32, TipShape::Square),
            (64, TipShape::Round),
        ] {
            let ink = Ink {
                size,
                shape,
                ..Ink::color(3)
            };
            // A stroke already under way; the timed sample moves it 6 pixels.
            let setup = || {
                let mut s = Session::new(doc.clone());
                s.stroke_begin("Stroke", (40, 40), ink, true).unwrap();
                for i in 1..=20 {
                    s.stroke_to((40 + i * 6, 40 + i * 2));
                }
                s
            };
            time(
                &format!("sample + redraw, size {size} {}, {label}", shape.name()),
                51,
                setup,
                |s| {
                    for changed in s.stroke_to((166, 86)) {
                        redraw(s, changed);
                    }
                },
            );
            time(
                &format!("end a 21-sample stroke, size {size}, {label}"),
                51,
                setup,
                |s| {
                    s.commit_live().unwrap();
                },
            );
        }
    }

    println!(
        "
Shapes dragged by hand: one mouse move of a preview, and redrawing it
"
    );
    let doc = layered(1024, 1024, 8);
    for (label, across, filled) in [
        ("line 1000 long", 1000, false),
        ("ellipse outline 1000 across", 1000, false),
        ("filled ellipse 256 across", 256, true),
        ("filled ellipse 1000 across", 1000, true),
    ] {
        let line = label.starts_with("line");
        let shape = move |w: u32| {
            let args = if line {
                json!({"x0": 10, "y0": 10, "x1": 10 + w as i32, "y1": 500, "color": 3})
            } else {
                json!({"x": 10, "y": 10, "width": w, "height": w, "color": 3, "filled": filled})
            };
            Command::parse(
                if line { "line" } else { "ellipse" },
                args.as_object().unwrap(),
            )
            .unwrap()
        };
        time(
            &format!("preview move + redraw, {label}, 1024x1024 8 layers"),
            21,
            || {
                let mut s = Session::new(doc.clone());
                s.preview(&shape(across - 1)).unwrap();
                s
            },
            |s| {
                for changed in s.preview(&shape(across)).unwrap() {
                    redraw(s, changed);
                }
            },
        );
    }
    time(
        "pick from all layers, 1024x1024 8 layers",
        101,
        || Session::new(doc.clone()),
        |s| {
            run(s, "pick", json!({"x": 500, "y": 500, "all_layers": true}));
        },
    );

    println!(
        "
Files (.ochre), in memory and through the disk
"
    );
    let dir = std::env::temp_dir().join(format!("ochre-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (label, w, h, layers, rounds) in [
        ("16x16, 1 layer (a sprite)", 16, 16, 1, 101),
        ("64x64, 3 layers", 64, 64, 3, 51),
        ("256x256, 4 busy layers", 256, 256, 4, 21),
        ("1024x1024, 8 busy layers", 1024, 1024, 8, 5),
        (
            "4096x4096, 1 busy layer (the largest canvas)",
            4096,
            4096,
            1,
            3,
        ),
    ] {
        let doc = layered(w, h, layers);
        let path = dir.join("bench.ochre");
        let bytes = file::to_bytes(&doc).unwrap();
        time(
            &format!("save {label}"),
            rounds,
            || (),
            |_| {
                file::save(&doc, &path).unwrap();
            },
        );
        time(
            &format!("open {label}"),
            rounds,
            || (),
            |_| {
                file::open(&path).unwrap();
            },
        );
        println!(
            "{:<58} {:>10} bytes",
            format!("  file size, {label}"),
            bytes.len()
        );
    }

    println!(
        "
Importing PNGs, and resizing the canvas
"
    );
    for (label, w, h, layers, rounds) in [
        ("256x256 (4 busy layers, flattened)", 256, 256, 4, 21),
        ("1024x1024 (8 busy layers, flattened)", 1024, 1024, 8, 5),
    ] {
        let mut s = Session::new(layered(w, h, layers));
        let png = dir.join("bench.png");
        run(
            &mut s,
            "export_png",
            json!({"path": png.display().to_string()}),
        );
        time(
            &format!("open a PNG, {label}"),
            rounds,
            || (),
            |_| {
                file::import_png(&png).unwrap();
            },
        );
    }
    let big = layered(1024, 1024, 8);
    time(
        "resize canvas 1024x1024 to 1200x1200, 8 layers",
        5,
        || Session::new(big.clone()),
        |s| {
            run(s, "resize_canvas", json!({"width": 1200, "height": 1200}));
        },
    );
    time(
        "undo that resize",
        5,
        || {
            let mut s = Session::new(big.clone());
            run(
                &mut s,
                "resize_canvas",
                json!({"width": 1200, "height": 1200}),
            );
            s
        },
        |s| {
            run(s, "undo", json!({}));
        },
    );
    selection(&big);
    layers(&big);
    palette(&big);
    recovery(&big);
    reference(&big);
    tiles();
    symmetry();
    animation();
    import();
    terrain();
    free_transform();
    resize_tiles();
    texture();
    scene();
    groups();
    gradients();
    frame_paste();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Selecting, the selection's outline, and moving selected pixels, on a
/// 1024x1024 canvas with 8 busy layers.
fn selection(big: &ochre_core::Document) {
    println!(
        "
Selection on 1024x1024 with 8 busy layers
"
    );
    let fresh = || Session::new(big.clone());
    let half = json!({"x": 256, "y": 256, "width": 512, "height": 512});
    let with_half = || {
        let mut s = fresh();
        run(&mut s, "select_rect", half.clone());
        s
    };
    time("select all", 11, fresh, |s| {
        run(s, "select_all", json!({}));
    });
    time("select a 512x512 rectangle", 11, fresh, |s| {
        run(s, "select_rect", half.clone());
    });
    time("magic wand, the background (contiguous)", 5, fresh, |s| {
        run(s, "select_color", json!({"x": 0, "y": 0}));
    });
    time("magic wand, one colour everywhere", 5, fresh, |s| {
        run(
            s,
            "select_color",
            json!({"x": 0, "y": 0, "contiguous": false}),
        );
    });
    time("invert selection", 11, with_half, |s| {
        run(s, "invert_selection", json!({}));
    });
    time("outline of a 512x512 rectangle", 11, with_half, |s| {
        s.document().selection().unwrap().outline();
    });
    let wand = || {
        let mut s = fresh();
        run(&mut s, "select_color", json!({"x": 0, "y": 0}));
        s
    };
    let runs = wand().document().selection().unwrap().outline().len();
    time(
        &format!("outline of the wand's background ({runs} runs)"),
        5,
        wand,
        |s| {
            s.document().selection().unwrap().outline();
        },
    );
    time("lift 512x512 to move it", 11, with_half, |s| {
        s.float_begin(FloatSource::Lift).unwrap();
    });
    let lifted = || {
        let mut s = with_half();
        s.float_begin(FloatSource::Lift).unwrap();
        s
    };
    time("drag lifted 512x512 one step", 11, lifted, |s| {
        s.float_to(7, 3);
    });
    time("put 512x512 down (one undo step)", 11, lifted, |s| {
        s.commit_live();
    });
    time("move_selection 512x512 by 10, 10", 11, with_half, |s| {
        run(s, "move_selection", json!({"dx": 10, "dy": 10}));
    });
    time("flip 512x512", 11, with_half, |s| {
        run(s, "flip", json!({"direction": "horizontal"}));
    });
    time("rotate 512x512", 11, with_half, |s| {
        run(s, "rotate", json!({}));
    });
    time("copy 512x512", 11, with_half, |s| {
        run(s, "copy", json!({}));
    });
    time("copy merged 512x512", 11, with_half, |s| {
        run(s, "copy", json!({"merged": true}));
    });
    time("clear 512x512", 11, with_half, |s| {
        run(s, "clear", json!({}));
    });
    time(
        "draw a 1000-pixel line inside a selection",
        11,
        with_half,
        |s| {
            run(
                s,
                "line",
                json!({"x0": 0, "y0": 0, "x1": 1000, "y1": 1000, "color": 1}),
            );
        },
    );
}

/// Blend modes, thumbnails and layer settings on a 1024x1024 canvas with
/// 8 busy layers.
fn layers(big: &ochre_core::Document) {
    println!(
        "
Layers on 1024x1024 with 8 busy layers
"
    );
    let whole = ochre_core::Bounds {
        x: 0,
        y: 0,
        width: big.width(),
        height: big.height(),
    };
    let fresh = || Session::new(big.clone());
    let blended = || {
        let mut s = fresh();
        for (layer, blend) in (1..8).zip([
            "multiply",
            "screen",
            "add",
            "darken",
            "lighten",
            "difference",
            "multiply",
        ]) {
            run(&mut s, "set_layer", json!({"layer": layer, "blend": blend}));
        }
        s
    };
    time("render everything, all normal", 5, fresh, |s| {
        redraw(s, whole)
    });
    time("render everything, 7 layers blended", 5, blended, |s| {
        redraw(s, whole)
    });
    time("thumbnails of all 8 layers (32 px)", 11, fresh, |s| {
        for layer in 0..8 {
            render::thumbnail(s.document(), layer, 32);
        }
    });
    time("drag opacity one step", 11, fresh, |s| {
        let mut props = s.document().layers()[7].props.clone();
        props.opacity = 100;
        s.adjust_layer(7, props).unwrap();
    });
    time("merge down a multiply layer", 5, blended, |s| {
        run(s, "merge_down", json!({"layer": 7}));
    });
    time("merge down a normal layer", 5, fresh, |s| {
        run(s, "merge_down", json!({"layer": 7}));
    });
}

/// Palette edits that renumber or recolour every layer, and shading, on a
/// 1024x1024 canvas with 8 busy layers.
fn palette(big: &ochre_core::Document) {
    println!(
        "
Palette on 1024x1024 with 8 busy layers
"
    );
    let fresh = || Session::new(big.clone());
    time("add a colour at 1 (renumbers every pixel)", 5, fresh, |s| {
        run(s, "add_color", json!({"hex": "#123456", "at": 1}));
    });
    time(
        "undo that",
        5,
        || {
            let mut s = fresh();
            run(&mut s, "add_color", json!({"hex": "#123456", "at": 1}));
            s
        },
        |s| {
            run(s, "undo", json!({}));
        },
    );
    time(
        "delete a colour in use, merging its pixels",
        5,
        fresh,
        |s| {
            run(s, "delete_color", json!({"index": 3, "replace_with": 4}));
        },
    );
    time("move a colour from 1 to 15", 5, fresh, |s| {
        run(s, "move_color", json!({"from": 1, "to": 15}));
    });
    time("sort by hue", 5, fresh, |s| {
        run(s, "sort_palette", json!({"by": "hue"}));
    });
    time("replace a colour on every layer", 5, fresh, |s| {
        run(s, "replace_color", json!({"from": 0, "to": 2}));
    });
    time(
        "load a preset, pixels to the nearest colours",
        5,
        fresh,
        |s| {
            run(
                s,
                "set_palette",
                json!({"preset": "ramps_48", "remap": true}),
            );
        },
    );
    time("shade a 1000-pixel stroke, size 8", 11, fresh, |s| {
        run(
            s,
            "shade",
            json!({"points": [[0, 0], [1000, 1000]], "size": 8}),
        );
    });
    let mut swap = big.palette().colors().to_vec();
    swap.reverse();
    time("render everything under a swapped palette", 5, fresh, |s| {
        let whole = ochre_core::Bounds {
            x: 0,
            y: 0,
            width: s.document().width(),
            height: s.document().height(),
        };
        let opts = RenderOptions {
            zoom: 1,
            region: Some(whole),
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        };
        render::render_with(s.document(), Some(&swap), &opts).unwrap();
    });
}

/// Renders a changed rectangle for upload, as the window does.
/// Autosave: the window copies the document under the lock,
/// then writes the copy on another thread.
fn recovery(big: &ochre_core::Document) {
    println!(
        "
Autosave on 1024x1024 with 8 busy layers
"
    );
    time(
        "copy the document (the window waits)",
        9,
        || (),
        |_| {
            std::hint::black_box(big.clone());
        },
    );
    let path = std::env::temp_dir().join(format!("ochre-bench-{}.ochre", std::process::id()));
    time(
        "write the recovery copy (another thread)",
        5,
        || (),
        |_| {
            ochre_core::file::save(big, &path).unwrap();
        },
    );
    let _ = std::fs::remove_file(path);
    let mut s = Session::new(big.clone());
    for x in 0..200 {
        run(&mut s, "pixels", json!({"points": [[x, 0]], "color": 2}));
    }
    time(
        "list 200 history steps",
        9,
        || (),
        |_| {
            std::hint::black_box(
                s.history()
                    .undo_labels()
                    .map(String::from)
                    .collect::<Vec<_>>(),
            );
        },
    );
}

fn reference(big: &ochre_core::Document) {
    println!(
        "
Reference image (1500x1500 PNG, shown at 70%) on 1024x1024 with 8 busy layers
"
    );
    let side = 1500u32;
    let rgba = (0..side * side)
        .flat_map(|i| [(i % 251) as u8, (i % 241) as u8, (i % 239) as u8, 255])
        .collect();
    let picture = render::Image {
        width: side,
        height: side,
        rgba,
    };
    let path = std::env::temp_dir().join(format!("ochre-bench-ref-{}.png", std::process::id()));
    std::fs::write(&path, render::encode_png(&picture).unwrap()).unwrap();
    let mut s = Session::new(big.clone());
    time(
        "load it (decode the PNG)",
        5,
        || (),
        |_| {
            run(
                &mut s,
                "set_reference",
                json!({"path": path.display().to_string(), "scale": 70}),
            );
        },
    );
    let _ = std::fs::remove_file(&path);
    for (label, reference) in [
        ("render the whole canvas without it", false),
        ("render the whole canvas with it", true),
    ] {
        let opts = RenderOptions {
            zoom: 1,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference,
        };
        time(
            label,
            9,
            || (),
            |_| {
                std::hint::black_box(render::render(s.document(), &opts).unwrap());
            },
        );
    }
}

fn tiles() {
    println!(
        "
Tiles: 16x16 tiles on a 512x512 canvas (32x32 slots)
"
    );
    // One tile placed 100 times, in every orientation.
    let placed = || {
        let mut s = Session::default();
        run(
            &mut s,
            "new_document",
            json!({"width": 512, "height": 512, "tile_width": 16, "tile_height": 16}),
        );
        lines(&mut s, 40);
        run(&mut s, "add_tile", json!({"x": 0, "y": 0}));
        for i in 1..100 {
            run(
                &mut s,
                "place_tile",
                json!({"tile": 0, "x": i % 32 * 16, "y": i / 32 * 16, "turns": i % 4, "mirrored": i % 8 >= 4}),
            );
        }
        s
    };
    time("draw a line on a tile shown 100 times", 9, placed, |s| {
        run(
            s,
            "line",
            json!({"x0": 1, "y0": 1, "x1": 14, "y1": 9, "color": 3}),
        );
    });
    time("a stroke by hand on it, 14 samples", 9, placed, |s| {
        s.stroke_begin("Stroke", (1, 1), Ink::color(4), true)
            .unwrap();
        for x in 2..15 {
            s.stroke_to((x, x / 2));
        }
        s.commit_live();
    });
    // A busy picture of 64 different tiles repeated, turned and mirrored.
    let mockup = || {
        let mut s = Session::default();
        run(
            &mut s,
            "new_document",
            json!({"width": 512, "height": 512, "tile_width": 16, "tile_height": 16}),
        );
        lines(&mut s, 64);
        run(
            &mut s,
            "add_tiles",
            json!({"x": 0, "y": 0, "width": 128, "height": 128, "empty": true}),
        );
        let count = s.document().tiles().len();
        for slot in 64..1024 {
            run(
                &mut s,
                "place_tile",
                json!({"tile": slot % count, "x": slot % 32 * 16, "y": slot / 32 * 16, "turns": slot % 4, "mirrored": slot % 3 == 0}),
            );
        }
        run(&mut s, "unlink_tiles", json!({}));
        run(&mut s, "set_tile_grid", json!({}));
        run(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 16, "tile_height": 16}),
        );
        s
    };
    time("split 1024 slots into tiles (flip-aware)", 5, mockup, |s| {
        run(s, "add_tiles", json!({"empty": true}));
    });
    let split = || {
        let mut s = mockup();
        run(
            &mut s,
            "add_tiles",
            json!({"empty": true, "x": 0, "y": 0, "width": 512, "height": 256}),
        );
        run(&mut s, "add_tiles", json!({"empty": true}));
        s
    };
    time("merge duplicate tiles", 5, split, |s| {
        run(s, "merge_duplicate_tiles", json!({}));
    });
    // What the window does for each step of a tile offset drag and for a
    // stamp drag over 32 slots: the commands, then the whole canvas drawn.
    let whole = |s: &Session| {
        redraw(
            s,
            ochre_core::Bounds {
                x: 0,
                y: 0,
                width: 512,
                height: 512,
            },
        )
    };
    time(
        "one tile offset step and the whole redraw",
        9,
        placed,
        |s| {
            run(s, "offset_tile", json!({"x": 0, "y": 0, "dx": 1, "dy": 0}));
            whole(s);
        },
    );
    time(
        "stamp a row of 32 slots and the whole redraw",
        9,
        placed,
        |s| {
            run(s, "begin_transaction", json!({"name": "Stamp tiles"}));
            for x in 0..32 {
                run(
                    s,
                    "place_tile",
                    json!({"tile": 0, "x": x * 16, "y": 256, "turns": 1}),
                );
            }
            run(s, "end_transaction", json!({}));
            whole(s);
        },
    );
    let mut s = mockup();
    run(&mut s, "add_tiles", json!({"empty": true}));
    let doc = s.document().clone();
    let path = std::env::temp_dir().join(format!("ochre-bench-tiles-{}.ochre", std::process::id()));
    time(
        "save the tiled document",
        9,
        || (),
        |_| {
            file::save(&doc, &path).unwrap();
        },
    );
    time(
        "open it",
        9,
        || (),
        |_| {
            std::hint::black_box(file::open(&path).unwrap());
        },
    );
    let _ = std::fs::remove_file(path);
}

fn symmetry() {
    println!(
        "
Symmetry: all four axes (eight copies) on 512x512
"
    );
    let eight = || {
        let mut s = blank(512, 512);
        run(
            &mut s,
            "set_symmetry",
            json!({"left_right": true, "top_bottom": true, "diagonal": true, "antidiagonal": true}),
        );
        s
    };
    time("line: 64 px, drawn eight times", 51, eight, |s| {
        run(
            s,
            "line",
            json!({"x0": 10, "y0": 20, "x1": 73, "y1": 60, "color": 1}),
        );
    });
    time(
        "a stroke by hand, 200 samples, size 3, eight times",
        21,
        eight,
        |s| {
            let ink = Ink {
                size: 3,
                ..Ink::color(2)
            };
            s.stroke_begin("Stroke", (10, 10), ink, false).unwrap();
            for i in 0..200 {
                s.stroke_to((10 + i, 10 + i / 3));
            }
            s.commit_live();
        },
    );
    time("fill from 8 mirrored points", 21, eight, |s| {
        run(s, "fill", json!({"x": 5, "y": 100, "color": 3}));
    });
}

fn animation() {
    println!(
        "
Animation: 16 frames of 32x32 in a 512x32 strip, 4 layers
"
    );
    let strip = || {
        let mut s = blank(512, 32);
        run(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 32, "tile_height": 32}),
        );
        for _ in 0..3 {
            run(&mut s, "add_layer", json!({}));
        }
        for k in 0..15 {
            run(
                &mut s,
                "ellipse",
                json!({"x": k * 32 + 4, "y": 4, "width": 24, "height": 24, "color": 1 + k % 4, "filled": true}),
            );
        }
        run(
            &mut s,
            "add_animation",
            json!({"name": "a", "x": 0, "y": 0, "frames": 15, "direction": "ping_pong"}),
        );
        s
    };
    time(
        "move a frame (pixels on every layer, one step)",
        51,
        strip,
        |s| {
            run(s, "move_frame", json!({"name": "a", "from": 0, "to": 14}));
        },
    );
    time("insert a frame", 51, strip, |s| {
        run(s, "insert_frame", json!({"name": "a", "frame": 3}));
    });
    let gif = std::env::temp_dir().join("ochre-bench.gif");
    let path = gif.to_str().unwrap().to_owned();
    time("export a GIF, 28 frames at scale 4", 11, strip, |s| {
        run(
            s,
            "export_gif",
            json!({"path": path, "name": "a", "scale": 4}),
        );
    });
    time("view_animation strip and GIF, zoom 4", 11, strip, |s| {
        run(
            s,
            "view_animation",
            json!({"name": "a", "zoom": 4, "gif": true}),
        );
    });
    let _ = std::fs::remove_file(gif);
}

fn import() {
    println!(
        "
Import: a 2048x2048 mock-up in 16x16 tiles (16384 slots)
"
    );
    // Eight tile pictures, placed turned and mirrored at random, so the
    // tileset is small but most slots need an orientation.
    let mut seed = 7u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let tiles: Vec<Vec<[u8; 4]>> = (0..8)
        .map(|t| {
            (0..256)
                .map(|i| {
                    let v = ((i * 7 + t * 31) % 5) as u8 * 50;
                    [v, 255 - v, (t * 30) as u8, 255]
                })
                .collect()
        })
        .collect();
    let (w, n) = (2048usize, 16usize);
    let mut rgba = vec![0u8; w * w * 4];
    for sy in 0..w / n {
        for sx in 0..w / n {
            let tile = &tiles[next() as usize % tiles.len()];
            let (turn, flip) = (next() % 4, next() % 2 == 1);
            for y in 0..n {
                for x in 0..n {
                    let (mut u, mut v) = (if flip { n - 1 - x } else { x }, y);
                    for _ in 0..turn {
                        (u, v) = (v, n - 1 - u);
                    }
                    let at = ((sy * n + y) * w + sx * n + x) * 4;
                    rgba[at..at + 4].copy_from_slice(&tile[v * n + u]);
                }
            }
        }
    }
    let image = ochre_core::Image {
        width: w as u32,
        height: w as u32,
        rgba,
    };
    let path = std::env::temp_dir().join("ochre-bench-mockup.png");
    std::fs::write(&path, ochre_core::render::encode_png(&image).unwrap()).unwrap();
    let p = path.to_str().unwrap().to_owned();
    time(
        "import_tiles: read, index colours, find unique tiles",
        5,
        Session::default,
        |s| {
            run(
                s,
                "import_tiles",
                json!({"path": p, "tile_width": 16, "tile_height": 16}),
            );
        },
    );
    let mut s = Session::default();
    let out = run(
        &mut s,
        "import_tiles",
        json!({"path": p, "tile_width": 16, "tile_height": 16}),
    );
    println!("  ({})", out.summary);
    let _ = std::fs::remove_file(path);

    // The same document out for Tiled: a 128x128 map, every slot linked.
    let tmx = std::env::temp_dir().join("ochre-bench-map.tmx");
    let t = tmx.to_str().unwrap().to_owned();
    time(
        "export_tiled: 128x128 map, .tsx and tileset picture",
        5,
        || (),
        |_| {
            run(&mut s, "export_tiled", json!({ "path": t }));
        },
    );
    let size = std::fs::metadata(&tmx).map_or(0, |m| m.len());
    println!("  ({size} bytes of map)");
    for end in ["tmx", "tsx"] {
        let _ = std::fs::remove_file(tmx.with_extension(end));
    }
    let _ = std::fs::remove_file(tmx.with_file_name("ochre-bench-map-tileset.png"));
}

fn terrain() {
    println!(
        "
Terrain: a 47-tile blob set of 16x16 tiles on 1024x1024 (64x64 slots)
"
    );
    let setup = || {
        let mut s = blank(1024, 1024);
        run(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 16, "tile_height": 16}),
        );
        for c in 1..6 {
            run(
                &mut s,
                "rect",
                json!({"x": c * 16, "y": 0, "width": 16, "height": 16, "color": c, "filled": true}),
            );
        }
        s
    };
    time(
        "generate_terrain: blob from six pieces, laid out",
        5,
        setup,
        |s| {
            run(
                s,
                "generate_terrain",
                json!({"name": "water", "layout": "blob", "x": 0, "y": 0, "place_x": 0, "place_y": 16}),
            );
        },
    );
    let ready = || {
        let mut s = setup();
        run(
            &mut s,
            "generate_terrain",
            json!({"name": "water", "layout": "blob", "x": 0, "y": 0}),
        );
        let sand: Vec<[i32; 2]> = (0..64)
            .flat_map(|c| (8..64).map(move |r| [c * 16, r * 16]))
            .collect();
        run(
            &mut s,
            "paint_terrain",
            json!({"set": "water", "terrain": 1, "points": sand}),
        );
        s
    };
    // A stroke by hand: 200 points along a diagonal, about 60 slots.
    let stroke: Vec<[i32; 2]> = (0..200).map(|i| [100 + i * 4, 140 + i * 4]).collect();
    time(
        "paint_terrain: a 200-point stroke over the blob",
        5,
        ready,
        |s| {
            run(
                s,
                "paint_terrain",
                json!({"set": "water", "terrain": 2, "points": stroke}),
            );
        },
    );

    // Weighted random tiles over the whole canvas.
    let every: Vec<[i32; 2]> = (0..64)
        .flat_map(|r| (0..64).map(move |c| [c * 16, r * 16]))
        .collect();
    time(
        "paint_tiles: 4096 slots from 3 weighted tiles, turned and mirrored",
        5,
        ready,
        |s| {
            run(
                s,
                "paint_tiles",
                json!({"tiles": "0:5, 1:2, 2", "points": every, "seed": 3, "turn": true, "mirror": true}),
            );
        },
    );
    // The same from the mix the document keeps.
    let kept = || {
        let mut s = ready();
        run(
            &mut s,
            "set_tile_mix",
            json!({"tiles": "0:5, 1:2, 2", "turn": true, "mirror": true}),
        );
        s
    };
    time("paint_tiles: the same from the kept mix", 5, kept, |s| {
        run(s, "paint_tiles", json!({"points": every, "seed": 3}));
    });

    // The brush's preview, worked out again at each new point of a drag:
    // the 200-point stroke, and one point.
    let points: Vec<(i32, i32)> = stroke.iter().map(|&[x, y]| (x, y)).collect();
    time("preview_terrain: the 200-point stroke", 20, ready, |s| {
        s.preview_terrain("water", 2, &points).unwrap();
    });
    time("preview_terrain: one point", 20, ready, |s| {
        s.preview_terrain("water", 2, &points[..1]).unwrap();
    });
}

fn redraw(s: &Session, region: ochre_core::Bounds) {
    let opts = RenderOptions {
        zoom: 1,
        region: Some(region),
        grid: false,
        backdrop: Backdrop::None,
        reference: false,
    };
    render::render(s.document(), &opts).unwrap();
}

/// A document with `layers` layers, each with lines scattered over it.
fn layered(w: u32, h: u32, layers: u32) -> ochre_core::Document {
    let mut s = blank(w, h);
    let mut seed = 99u32;
    let mut next = move |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 8) % n
    };
    for layer in 0..layers {
        if layer > 0 {
            run(&mut s, "add_layer", json!({}));
        }
        let count = if w >= 256 { (w / 2).min(2000) } else { 40 };
        for _ in 0..count {
            run(
                &mut s,
                "line",
                json!({"x0": next(w), "y0": next(h), "x1": next(w), "y1": next(h), "color": 1 + next(15)}),
            );
        }
    }
    s.document().clone()
}

fn free_transform() {
    println!(
        "
Free transform on the busy 256x256 picture, all of it lifted
"
    );
    for (label, scale, angle) in [
        ("transform: 150% x 150%", 1.5, 0.0),
        ("transform: turned 30 degrees", 1.0, 30.0),
        ("transform: 150% and turned 30 degrees", 1.5, 30.0),
    ] {
        time(label, 9, busy, |s| {
            run(
                s,
                "transform",
                json!({"scale_x": scale, "scale_y": scale, "angle": angle}),
            );
        });
    }
    // A drag: lifted once, then a new angle on every mouse move.
    let lifted = || {
        let mut s = busy();
        s.float_begin(FloatSource::Lift).unwrap();
        let mut t = FreeTransform::identity((128.0, 128.0));
        t.angle = 1.0;
        s.float_free_transform(&t);
        s
    };
    time(
        "one mouse move turning the lifted picture",
        9,
        lifted,
        |s| {
            let mut t = FreeTransform::identity((128.0, 128.0));
            t.angle = 33.0;
            s.float_free_transform(&t);
        },
    );
}

fn resize_tiles() {
    println!(
        "
Resizing tiles: 1024x1024 in 16x16 tiles, every slot a tile, two layers
"
    );
    let tiled = || {
        let mut s = busy();
        run(
            &mut s,
            "resize_canvas",
            json!({"width": 1024, "height": 1024, "anchor": "top_left"}),
        );
        for x in [256, 512, 768] {
            run(
                &mut s,
                "line",
                json!({"x0": x, "y0": 0, "x1": 1023 - x, "y1": 1023, "color": 3}),
            );
        }
        run(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 16, "tile_height": 16}),
        );
        run(&mut s, "add_tiles", json!({}));
        run(&mut s, "duplicate_layer", json!({}));
        s
    };
    for (label, size, content) in [
        ("resize_tiles: 16 to 32, kept centred", 32, "keep"),
        ("resize_tiles: 16 to 32, scaled", 32, "scale"),
        ("resize_tiles: 16 to 12, scaled", 12, "scale"),
    ] {
        time(label, 5, tiled, |s| {
            run(
                s,
                "resize_tiles",
                json!({"tile_width": size, "tile_height": size, "content": content}),
            );
        });
    }
}

fn texture() {
    println!(
        "
Texture brushes: 40 long strokes at size 8 on 1024x1024
"
    );
    let strokes = |extra: Value| {
        move |s: &mut Session| {
            for i in 0..40 {
                let mut args = json!({
                    "points": [[0, i * 25], [1023, 1023 - i * 25], [512, i * 20]],
                    "color": 2, "size": 8
                });
                for (k, v) in extra.as_object().unwrap() {
                    args[k] = v.clone();
                }
                run(s, "stroke", args);
            }
        }
    };
    let big = || blank(1024, 1024);
    time("40 strokes, plain", 3, big, strokes(json!({})));
    time(
        "40 strokes, density 50%, scatter 4, checker dither",
        3,
        big,
        strokes(
            json!({"density": 50, "scatter": 4, "seed": 1, "dither": "checker", "dither_color": 3}),
        ),
    );
    let filled = |extra: Value| {
        move |s: &mut Session| {
            let mut args = json!({"x": 10, "y": 10, "color": 2});
            for (k, v) in extra.as_object().unwrap() {
                args[k] = v.clone();
            }
            run(s, "fill", args);
        }
    };
    time("fill 1024x1024, plain", 3, big, filled(json!({})));
    time(
        "fill 1024x1024, quarter dither",
        3,
        big,
        filled(json!({"dither": "quarter"})),
    );
}

fn groups() {
    println!(
        "
Layer groups: 1024x1024 with 8 busy layers in 4 groups
"
    );
    let big = layered(1024, 1024, 8);
    let whole = ochre_core::Bounds {
        x: 0,
        y: 0,
        width: big.width(),
        height: big.height(),
    };
    let grouped = || {
        let mut s = Session::new(big.clone());
        for g in 0..4 {
            run(&mut s, "add_group", json!({"layer": g * 2}));
            run(&mut s, "set_layer", json!({"layer": g * 2 + 1, "group": g}));
        }
        run(&mut s, "set_group", json!({"group": 1, "opacity": 128}));
        s
    };
    time("render everything, 4 groups, one at 50%", 5, grouped, |s| {
        redraw(s, whole)
    });
    time("hide a group, then render", 5, grouped, |s| {
        run(s, "set_group", json!({"group": 2, "visible": false}));
        redraw(s, whole);
    });
    time("join a layer to a group (moves it)", 11, grouped, |s| {
        run(s, "set_layer", json!({"layer": 0, "group": 3}));
    });
    time("save with groups", 3, grouped, |s| {
        let path = std::env::temp_dir().join("ochre-bench-groups.ochre");
        run(s, "save", json!({"path": path}));
    });
}

fn gradients() {
    println!(
        "
Palette gradients: 1024x1024 with 8 busy layers
"
    );
    let big = layered(1024, 1024, 8);
    let fresh = || Session::new(big.clone());
    time(
        "add 4 colours after colour 1 (renumbers pixels)",
        5,
        fresh,
        |s| {
            run(s, "add_gradient", json!({"from": 1, "to": 6, "steps": 4}));
        },
    );
    time("add 16 colours, hue shift 60", 5, fresh, |s| {
        run(
            s,
            "add_gradient",
            json!({"from": 1, "to": 6, "steps": 16, "hue_shift": 60}),
        );
    });
    time(
        "work out 32 colours alone",
        101,
        || (),
        |_| {
            std::hint::black_box(ochre_core::gradient(
                ochre_core::Rgba::opaque(20, 30, 40),
                ochre_core::Rgba::opaque(240, 220, 200),
                32,
                60,
            ));
        },
    );
}

fn frame_paste() {
    println!(
        "
Copy and paste frames: 1024x1024 in 32x32 tiles, 8 busy layers
"
    );
    let big = layered(1024, 1024, 8);
    let ready = || {
        let mut s = Session::new(big.clone());
        run(
            &mut s,
            "set_tile_grid",
            json!({"tile_width": 32, "tile_height": 32}),
        );
        run(
            &mut s,
            "add_animation",
            json!({"name": "walk", "x": 0, "y": 0, "frames": 32}),
        );
        run(&mut s, "copy_frame", json!({"name": "walk", "frame": 0}));
        s
    };
    time("copy a frame", 11, ready, |s| {
        run(s, "copy_frame", json!({"name": "walk", "frame": 3}));
    });
    time("paste a frame (one undo step)", 11, ready, |s| {
        run(s, "paste_frame", json!({"name": "walk", "frame": 5}));
    });
    let dir = std::env::temp_dir().join("ochre-bench-sheet");
    let _ = std::fs::create_dir_all(&dir);
    let sheet = dir.join("walk.png");
    time(
        "export the 32 frames as a sheet, 8 columns",
        3,
        ready,
        |s| {
            run(s, "export_sheet", json!({"path": sheet, "columns": 8}));
        },
    );
}

fn scene() {
    println!(
        "
Mock scene: one 480x270 screen of a 1024x1024, 8-layer map at
zoom 4 (1920x1080), by day, and at night with 600 lamp pixels glowing 6 pixels
"
    );
    let mut s = Session::new(layered(1024, 1024, 8));
    let doc = s.document().clone();
    let region = ochre_core::Bounds {
        x: 0,
        y: 0,
        width: 480,
        height: 270,
    };
    let flat = ochre_core::render::render(
        &doc,
        &ochre_core::RenderOptions {
            zoom: 1,
            region: Some(region),
            grid: false,
            backdrop: ochre_core::render::Backdrop::None,
            reference: false,
        },
    )
    .unwrap();
    time(
        "view_scene by day (placeholder file)",
        11,
        || (),
        |_| {
            s.run("view_scene", json!({}).as_object().unwrap()).unwrap();
        },
    );
    let scene = ochre_core::scene::Scene::placeholder();
    let mut night = scene.condition("night").unwrap().clone();
    // Lamps: every 20th pixel of the flat picture's first colour.
    let lamp = ochre_core::Rgba::new(flat.rgba[0], flat.rgba[1], flat.rgba[2], 255);
    night.lights = vec![lamp];
    let mut lit = flat.clone();
    let mut lamps = 0;
    for (i, px) in lit.rgba.chunks_mut(4).enumerate() {
        if i % 216 == 0 {
            px.copy_from_slice(&[lamp.r, lamp.g, lamp.b, 255]);
            lamps += 1;
        }
    }
    time(
        &format!("light at night, {lamps} lamp pixels"),
        11,
        || (),
        |_| {
            let l = ochre_core::scene::light(&lit, scene.background, &night);
            ochre_core::scene::upscale(&l, 4);
        },
    );
}
