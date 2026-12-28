//! Talks to the real `ochre mcp` process over its standard input and
//! output, as an MCP client such as Claude Code does.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

impl Client {
    fn start() -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ochre"))
            .arg("mcp")
            .current_dir(std::env::temp_dir())
            // Never draw in a window the person running the tests has open.
            .env(
                "OCHRE_WINDOW_FILE",
                std::env::temp_dir().join("ochre-test-no-window.json"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            input,
            output,
            next_id: 0,
        }
    }

    fn send_line(&mut self, line: &str) {
        writeln!(self.input, "{line}").unwrap();
        self.input.flush().unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "one message per line: {line:?}");
        serde_json::from_str(&line).unwrap()
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send_line(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        let reply = self.read();
        assert_eq!(reply["id"], json!(id));
        reply
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))["result"].clone()
    }

    fn finish(mut self) {
        drop(self.input);
        let status = self.child.wait().unwrap();
        assert!(status.success(), "server exits cleanly when input closes");
    }
}

#[test]
fn a_full_session_over_stdio() {
    let mut c = Client::start();
    let init = c.request(
        "initialize",
        json!({"protocolVersion": "2025-11-25", "capabilities": {},
               "clientInfo": {"name": "ochre-test", "version": "0"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], json!("2025-11-25"));
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("palette")
    );
    c.send_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);

    let tools = c.request("tools/list", json!({}));
    assert_eq!(
        tools["result"]["tools"].as_array().unwrap().len(),
        ochre_core::COMMANDS.len()
    );

    c.call("new_document", json!({"width": 16, "height": 16}));
    c.call("begin_transaction", json!({"name": "Box"}));
    c.call(
        "rect",
        json!({"x": 2, "y": 2, "width": 12, "height": 12, "color": 1}),
    );
    c.call("fill", json!({"x": 8, "y": 8, "color": 7}));
    let end = c.call("end_transaction", json!({}));
    assert!(
        end["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("one undo step")
    );

    let view = c.call("view", json!({"grid": true}));
    assert_eq!(view["content"][1]["type"], json!("image"));

    // A bad line, then the server carries on.
    c.send_line("{this is not json");
    assert_eq!(c.read()["error"]["code"], json!(-32700));
    let bad = c.call("line", json!({"x0": 0}));
    assert_eq!(bad["isError"], json!(true));

    let read = c.call(
        "read_pixels",
        json!({"x": 2, "y": 2, "width": 3, "height": 2}),
    );
    let text: Value = serde_json::from_str(read["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text["data"]["rows"], json!([[1, 1, 1], [1, 7, 7]]));

    assert!(c.request("ping", json!({}))["result"].is_object());
    c.finish();
}
