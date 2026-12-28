//! Times MCP tool calls as a client sees them: request written to the
//! server's input, reply read back from its output.
//!
//! ```text
//! cargo build --release -p ochre
//! cargo run --release -p ochre --example mcp_bench [path/to/ochre.exe]
//! ```

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn main() {
    let exe = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "target/release/ochre.exe".into());
    let mut child = Command::new(&exe)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("could not start {exe}: {e}"));
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut id = 0;
    let mut call = |method: &str, params: Value| -> (Duration, usize) {
        id += 1;
        let t = Instant::now();
        // One write per message, as real clients do; writing JSON straight to
        // the pipe would make a system call per fragment.
        let message = format!(
            "{}
",
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        );
        input.write_all(message.as_bytes()).unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        (t.elapsed(), line.len())
    };

    let started = Instant::now();
    call(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "bench", "version": "0"}}),
    );
    println!(
        "start and initialize: {:.2} ms\n",
        started.elapsed().as_secs_f64() * 1e3
    );
    println!("Median round trip per tool call, release build\n");

    let tool = |name: &str, args: Value| json!({"name": name, "arguments": args});
    let cases: Vec<(&str, Value)> = vec![
        ("tools/list", Value::Null),
        (
            "pixels (1 pixel)",
            tool("pixels", json!({"points": [[3, 3]], "color": 1})),
        ),
        (
            "line (64 px)",
            tool(
                "line",
                json!({"x0": 0, "y0": 0, "x1": 63, "y1": 40, "color": 2}),
            ),
        ),
        (
            "stroke (200 points)",
            tool(
                "stroke",
                json!({"points": (0..200).map(|i| [i % 64, (i * 7) % 64]).collect::<Vec<_>>(), "color": 3}),
            ),
        ),
        (
            "fill (64x64 canvas)",
            tool(
                "fill",
                json!({"x": 0, "y": 63, "color": 4, "contiguous": false}),
            ),
        ),
        ("read_pixels (64x64)", tool("read_pixels", json!({}))),
        (
            "view 64x64 at zoom 8 (512x512 PNG)",
            tool("view", json!({"zoom": 8})),
        ),
        (
            "line with view: true",
            tool(
                "line",
                json!({"x0": 0, "y0": 5, "x1": 63, "y1": 5, "color": 5, "view": true}),
            ),
        ),
    ];
    call(
        "tools/call",
        tool("new_document", json!({"width": 64, "height": 64})),
    );
    for (label, params) in cases {
        let (method, params) = if label == "tools/list" {
            ("tools/list", json!({}))
        } else {
            ("tools/call", params)
        };
        let mut samples: Vec<(Duration, usize)> =
            (0..51).map(|_| call(method, params.clone())).collect();
        samples.sort();
        let (median, bytes) = samples[samples.len() / 2];
        println!(
            "{label:<40} {:>8.3} ms  {:>7} bytes",
            median.as_secs_f64() * 1e3,
            bytes
        );
    }
    drop(input);
    child.wait().unwrap();
}
