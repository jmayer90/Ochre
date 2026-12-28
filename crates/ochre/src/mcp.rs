//! Ochre's MCP server: JSON-RPC 2.0 over standard input and output, one
//! message per line, with the command registry as its tools.
//!
//! Written for Ochre rather than built on an SDK; see ADR-0003. It handles
//! `initialize`, `ping`, `tools/list` and `tools/call`, and ignores
//! notifications and responses it has no use for.
//!
//! When the Ochre window is open, tool calls go to it over the local
//! connection in [`crate::link`], so the owner watches the agent draw;
//! otherwise they run on a document of the server's own.

use std::io::{self, BufRead, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;

use ochre_core::{COMMANDS, Change, CommandSpec, Effect, Image, Outcome, Session, render};
use serde_json::{Map, Value, json};

use crate::link::{self, Link};

/// Protocol versions this server speaks, newest first. The parts Ochre uses
/// are the same in all of them.
const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// Shown to the agent when it connects.
const INSTRUCTIONS: &str = "\
Ochre is a pixel-art editor. You draw on one indexed-colour canvas: every pixel \
is a palette index (0-255), so only palette colours can be drawn. In the starter \
palette, index 0 is transparent and drawing with it erases. Coordinates are \
pixels with (0, 0) at the top left; shapes may run off the edge and are clipped.

Start with new_document (pass your colours as its palette, or use set_palette). \
Draw with pixels, stroke, line, rect, ellipse and fill. Look with view, or pass \
view: true to any tool that changes the canvas to get a picture back with the \
result. read_pixels returns exact palette indices when details matter. Wrap a \
piece of work in begin_transaction and end_transaction so it undoes as one \
step. export_png writes a PNG file.

On a tiled document (set_tile_grid), add_animation names a run of slots as frames; view_animation shows them, and export_gif, export_frames and export_sheet write them out.

If the owner has the Ochre window open, your commands act on the document shown there and they watch each change as it happens.";

/// JSON-RPC error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Runs the server until standard input closes.
pub fn serve() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut server = Server::new(Some(link::window_file()));
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        if input.read_until(b'\n', &mut buffer)? == 0 {
            return Ok(());
        }
        let line = String::from_utf8_lossy(&buffer);
        if let Some(reply) = server.handle_line(&line) {
            output.write_all(reply.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

/// The server's state: its own editing session, used while no window is
/// open, and the connection to the window when one is.
#[derive(Default)]
pub struct Server {
    session: Session,
    /// Where to look for a running window; `None` never looks.
    window_file: Option<PathBuf>,
    window: Option<Link>,
}

struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl Server {
    pub fn new(window_file: Option<PathBuf>) -> Self {
        Self {
            window_file,
            ..Self::default()
        }
    }

    /// Handles one line of input and returns the line to send back, if any.
    pub fn handle_line(&mut self, line: &str) -> Option<String> {
        let line = line.trim();
        if line.is_empty() {
            return None;
        }
        let reply = match serde_json::from_str::<Value>(line) {
            Err(e) => Some(error_response(
                Value::Null,
                RpcError::new(PARSE_ERROR, format!("not valid JSON: {e}")),
            )),
            // Older protocol versions allow a batch of messages.
            Ok(Value::Array(batch)) if batch.is_empty() => Some(error_response(
                Value::Null,
                RpcError::new(INVALID_REQUEST, "an empty batch"),
            )),
            Ok(Value::Array(batch)) => {
                let replies: Vec<Value> = batch
                    .into_iter()
                    .filter_map(|m| self.handle_message(m))
                    .collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            Ok(message) => self.handle_message(message),
        };
        reply.map(|r| r.to_string())
    }

    fn handle_message(&mut self, message: Value) -> Option<Value> {
        let Value::Object(mut message) = message else {
            return Some(error_response(
                Value::Null,
                RpcError::new(INVALID_REQUEST, "a message must be a JSON object"),
            ));
        };
        let Some(method) = message
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            // A response to a request we never send, or junk without an id.
            return message.get("id").filter(|id| !id.is_null()).and_then(|_| {
                (!message.contains_key("result") && !message.contains_key("error")).then(|| {
                    error_response(
                        message["id"].clone(),
                        RpcError::new(INVALID_REQUEST, "a request needs a \"method\""),
                    )
                })
            });
        };
        let params = message.remove("params").unwrap_or(Value::Null);
        let Some(id) = message.remove("id") else {
            // Notifications (initialized, cancelled, ...) need no reply.
            return None;
        };
        Some(match self.handle_request(&method, params) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(e) => error_response(id, e),
        })
    }

    fn handle_request(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "initialize" => Ok(initialize(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": COMMANDS.iter().map(tool).collect::<Vec<_>>() })),
            "tools/call" => self.call_tool(params),
            other => Err(RpcError::new(
                METHOD_NOT_FOUND,
                format!("Ochre does not handle \"{other}\""),
            )),
        }
    }

    fn call_tool(&mut self, params: Value) -> Result<Value, RpcError> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new(INVALID_PARAMS, "tools/call needs a tool \"name\""))?;
        ochre_core::command::spec(name)
            .ok_or_else(|| RpcError::new(INVALID_PARAMS, format!("Unknown tool: {name}")))?;
        let args = match params.get("arguments") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(map)) => map.clone(),
            Some(_) => {
                return Err(RpcError::new(
                    INVALID_PARAMS,
                    "tool arguments must be a JSON object",
                ));
            }
        };

        // Look for a window before every command while there is none, so
        // a window opened mid-session is picked up.
        let mut just_connected = false;
        if self.window.is_none()
            && let Some(file) = &self.window_file
        {
            self.window = Link::find(file);
            just_connected = self.window.is_some();
        }
        if let Some(window) = &mut self.window {
            return Ok(match window.call(name, &args) {
                Ok(mut result) => {
                    if just_connected && let Some(content) = result["content"].as_array_mut() {
                        content.push(json!({ "type": "text", "text": CONNECTED }));
                    }
                    result
                }
                Err(_) => {
                    self.window = None;
                    tool_error(format!(
                        "{name}: the Ochre window closed or stopped answering, so this \
                         command may not have run. Later commands use Ochre's own document \
                         (not the one the window showed) until a window is open again."
                    ))
                }
            });
        }
        Ok(run_tool(&mut self.session, name, &args).result)
    }
}

const CONNECTED: &str = "Connected to the Ochre window: this and later commands act \
on the document open there, which the owner can watch. Check it with info or view.";

/// A command's MCP tool result, a one-line summary, and what it reported
/// changing on the canvas (drawing commands only).
pub(crate) struct Ran {
    pub result: Value,
    pub summary: String,
    pub ok: bool,
    pub change: Option<Change>,
}

/// Runs a command. A panic inside the command becomes a tool error.
pub(crate) fn run_tool(session: &mut Session, name: &str, args: &Map<String, Value>) -> Ran {
    run_tool_with_keys(
        session,
        name,
        args,
        crate::keymap::default_path().as_deref(),
    )
}

/// Runs a command, with `keys` and `set_key` answered from the keymap file
/// at `keys`.
pub(crate) fn run_tool_with_keys(
    session: &mut Session,
    name: &str,
    args: &Map<String, Value>,
    keys: Option<&std::path::Path>,
) -> Ran {
    let ran = panic::catch_unwind(AssertUnwindSafe(|| {
        crate::keymap::run_command(name, args, keys)
            .unwrap_or_else(|| session.run(name, args).map_err(|e| e.to_string()))
    }));
    let failed = |summary: String| Ran {
        result: tool_error(summary.clone()),
        summary,
        ok: false,
        change: None,
    };
    match ran {
        Ok(Ok(outcome)) => Ran {
            result: tool_result(&outcome),
            change: outcome.change,
            summary: outcome.summary,
            ok: true,
        },
        Ok(Err(e)) => failed(e),
        Err(_) => failed(format!(
            "{name}: Ochre hit an internal error and did not finish this command. \
             The canvas may be partly changed; check it with view. Please report this."
        )),
    }
}

fn error_response(id: Value, e: RpcError) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "ochre",
            "title": "Ochre",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": INSTRUCTIONS
    })
}

/// One registry command as an MCP tool definition.
fn tool(spec: &CommandSpec) -> Value {
    json!({
        "name": spec.name,
        "title": title(spec.name),
        "description": spec.summary,
        "inputSchema": spec.input_schema(),
        "annotations": {
            "readOnlyHint": spec.effect == Effect::ReadOnly,
            "destructiveHint": spec.name == "new_document",
            "openWorldHint": false
        }
    })
}

/// `begin_transaction` becomes "Begin transaction".
fn title(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let mut chars = spaced.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn tool_result(outcome: &Outcome) -> Value {
    let mut content = vec![json!({ "type": "text", "text": outcome.to_json().to_string() })];
    if let Some(image) = &outcome.image {
        content.push(image_content(image));
    }
    if let Some(gif) = &outcome.gif {
        content.push(json!({ "type": "image", "data": base64(gif), "mimeType": "image/gif" }));
    }
    json!({ "content": content, "isError": false })
}

pub(crate) fn tool_error(message: String) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

fn image_content(image: &Image) -> Value {
    match render::encode_png(image) {
        Ok(png) => json!({ "type": "image", "data": base64(&png), "mimeType": "image/png" }),
        Err(e) => json!({ "type": "text", "text": format!("the view could not be encoded: {e}") }),
    }
}

/// Standard base64 with padding (RFC 4648).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> shift & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(server: &mut Server, message: Value) -> Value {
        let reply = server
            .handle_line(&message.to_string())
            .expect("a request gets a reply");
        serde_json::from_str(&reply).unwrap()
    }

    fn call(server: &mut Server, name: &str, arguments: Value) -> Value {
        let reply = send(
            server,
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                   "params": {"name": name, "arguments": arguments}}),
        );
        reply["result"].clone()
    }

    #[test]
    fn base64_matches_rfc_examples() {
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), expected);
        }
    }

    #[test]
    fn initialize_negotiates_the_version() {
        let mut s = Server::default();
        let r = send(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                   "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                              "clientInfo": {"name": "test", "version": "1"}}}),
        );
        assert_eq!(r["id"], json!(0));
        assert_eq!(r["result"]["protocolVersion"], json!("2025-06-18"));
        assert_eq!(r["result"]["serverInfo"]["name"], json!("ochre"));
        assert!(r["result"]["capabilities"]["tools"].is_object());

        let r = send(
            &mut s,
            json!({"jsonrpc": "2.0", "id": "a", "method": "initialize",
                   "params": {"protocolVersion": "2099-01-01"}}),
        );
        assert_eq!(r["id"], json!("a"));
        assert_eq!(r["result"]["protocolVersion"], json!(PROTOCOL_VERSIONS[0]));
    }

    #[test]
    fn notifications_and_responses_get_no_reply() {
        let mut s = Server::default();
        assert_eq!(
            s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            None
        );
        assert_eq!(
            s.handle_line(r#"{"jsonrpc":"2.0","id":5,"result":{}}"#),
            None
        );
        assert_eq!(s.handle_line("   "), None);
    }

    #[test]
    fn every_command_is_listed_with_its_schema() {
        let mut s = Server::default();
        let r = send(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        );
        let tools = r["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), COMMANDS.len());
        let line = tools.iter().find(|t| t["name"] == "line").unwrap();
        assert_eq!(line["title"], json!("Line"));
        assert!(line["inputSchema"]["properties"]["view"].is_object());
        assert_eq!(line["annotations"]["readOnlyHint"], json!(false));
        let view = tools.iter().find(|t| t["name"] == "view").unwrap();
        assert!(view["inputSchema"]["properties"].get("view").is_none());
        assert_eq!(view["annotations"]["readOnlyHint"], json!(true));
    }

    #[test]
    fn drawing_reports_what_changed() {
        let mut s = Server::default();
        call(&mut s, "new_document", json!({"width": 8, "height": 8}));
        let r = call(
            &mut s,
            "line",
            json!({"x0": 0, "y0": 0, "x1": 7, "y1": 0, "color": 1}),
        );
        assert_eq!(r["isError"], json!(false));
        let content = r["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        let text: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text["summary"], json!("Line: 8 pixels changed"));
        assert_eq!(text["changed"], json!(8));
    }

    #[test]
    fn view_true_returns_a_picture_with_the_edit() {
        let mut s = Server::default();
        call(&mut s, "new_document", json!({"width": 16, "height": 16}));
        let r = call(
            &mut s,
            "rect",
            json!({"x": 2, "y": 2, "width": 4, "height": 4, "color": 6, "view": true}),
        );
        let content = r["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[1]["type"], json!("image"));
        assert_eq!(content[1]["mimeType"], json!("image/png"));
        // Base64 of the PNG signature.
        assert!(
            content[1]["data"]
                .as_str()
                .unwrap()
                .starts_with("iVBORw0KGgo")
        );
        let text: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text["image"], json!({"width": 256, "height": 256}));
    }

    #[test]
    fn the_view_tool_returns_an_image() {
        let mut s = Server::default();
        let r = call(&mut s, "view", json!({"zoom": 2}));
        let content = r["content"].as_array().unwrap();
        assert_eq!(content[1]["type"], json!("image"));
    }

    #[test]
    fn command_errors_are_tool_errors() {
        let mut s = Server::default();
        let r = call(&mut s, "pixels", json!({"points": [[0, 0]], "color": 99}));
        assert_eq!(r["isError"], json!(true));
        assert_eq!(
            r["content"][0]["text"],
            json!("colour 99 is not in the palette, which has colours 0 to 15")
        );
        let r = call(&mut s, "undo", json!({}));
        assert_eq!(r["content"][0]["text"], json!("there is nothing to undo"));
        let r = call(
            &mut s,
            "line",
            json!({"x0": 0, "y0": 0, "x1": 1, "y1": 1, "color": 1, "view": "yes"}),
        );
        assert_eq!(r["isError"], json!(true));
        // "view" is only for tools that change the canvas.
        let r = call(&mut s, "info", json!({"view": true}));
        assert_eq!(r["isError"], json!(true));
    }

    #[test]
    fn protocol_errors_use_json_rpc_codes() {
        let mut s = Server::default();
        let r: Value = serde_json::from_str(&s.handle_line("{not json").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], json!(PARSE_ERROR));
        assert_eq!(r["id"], Value::Null);
        let r = send(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
        );
        assert_eq!(r["error"]["code"], json!(METHOD_NOT_FOUND));
        let r = send(
            &mut s,
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "smudge"}}),
        );
        assert_eq!(r["error"]["code"], json!(INVALID_PARAMS));
        let r: Value = serde_json::from_str(&s.handle_line("[]").unwrap()).unwrap();
        assert_eq!(r["error"]["code"], json!(INVALID_REQUEST));
    }

    #[test]
    fn batches_get_a_batch_reply() {
        let mut s = Server::default();
        let reply = s
            .handle_line(
                &json!([
                    {"jsonrpc": "2.0", "id": 1, "method": "ping"},
                    {"jsonrpc": "2.0", "method": "notifications/initialized"},
                    {"jsonrpc": "2.0", "id": 2, "method": "ping"}
                ])
                .to_string(),
            )
            .unwrap();
        let r: Value = serde_json::from_str(&reply).unwrap();
        assert_eq!(r.as_array().unwrap().len(), 2);
    }

    #[test]
    fn titles_read_as_words() {
        assert_eq!(title("begin_transaction"), "Begin transaction");
        assert_eq!(title("view"), "View");
    }
}
