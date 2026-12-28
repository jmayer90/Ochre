# ADR-0003: Write our own MCP server and zip code; use serde_json and png

**Status:** Accepted, 2026-12-05. Revises the
dependency list in [ADR-0001](ADR-0001-build-our-own-editor.md) (*Stack*).

## Context

Does each dependency save more than it costs, against writing the part
ourselves? ADR-0001 named rmcp, `png`, `gif`, `zip` and egui. Every crate costs build
time, updates to follow and code we did not write. It pays when the work it
saves is large or easy to get wrong. Measured on 2026-12-05 by adding each
crate to an empty project and counting its dependency tree (`cargo tree`):

| Crate | Version | Licence | Crates pulled in (itself included) | What it would do for us |
| --- | --- | --- | --- | --- |
| rmcp (server, stdio, macros) | 3.12.1 | Apache-2.0 | 75, including tokio, schemars and proc-macros | The MCP protocol |
| serde_json | 1.0.154 | MIT or Apache-2.0 | 6 | JSON for MCP messages, command files and `document.json` |
| png | 0.18.1 | MIT or Apache-2.0 | 11, all pure Rust (deflate, CRC, Adler) | Writing views and exports; reading images later |
| zip, deflate only | 9.9.0 | MIT | about 20, including proc-macros, randomness and Windows bindings | The `.ochre` container |

## Options, one per crate

### MCP: rmcp, or our own

What Ochre needs from MCP is small and stable: JSON-RPC 2.0 messages, one per
line, over standard input and output, with `initialize`, `tools/list`,
`tools/call`, `ping` and a few notifications. One client, one request at a
time, and each command runs in microseconds.

- **rmcp** brings an async runtime (tokio) for a server that never waits on
  anything, a schema generator (schemars) when our command registry already
  knows every parameter, and macros that would make the registry and the MCP
  tools two separate descriptions of the same commands.
- **Our own** is about 300 lines: a read-dispatch-write loop around the
  command registry. Tool schemas come straight from the registry, so a
  command added for the window or a shortcut is an MCP tool at once. We keep
  up with protocol changes ourselves; the parts we use have not changed in
  substance across MCP versions.

The window may need the agent to reach a running editor rather than
start its own server. That is a transport question (a local socket or HTTP)
to settle then, and it is also small without rmcp.

### JSON: serde_json, or our own

A correct JSON reader and writer (escapes, Unicode, number edge cases) is
fiddly code where mistakes surface as corrupted documents. serde_json is the
standard, fast, and small (6 crates). **Keep it.**

### PNG: png, or our own

Writing a PNG is easy (about 150 lines on top of a deflate library). Reading
any PNG a person imports is not: bit depths, palettes, interlacing,
filters. png is pure Rust, small (11 crates), and brings `miniz_oxide`, the
deflate code our zip handling would need anyway. **Keep it.**

### Zip: zip, or our own

An `.ochre` file is a zip with a handful of entries: `document.json`, indexed
PNGs that are already compressed, and `preview.png`. That needs only
"stored" and "deflate" entries, written by us and read back by us. The zip
crate, even trimmed to deflate, pulls in about 20 crates for encryption-ready
plumbing and options we would never use. A reader and writer for our subset
is about 250 lines over `miniz_oxide`, which png already brings, and other
programs can still unzip the file. **Write our own** when the file
format is built, and confirm it with measured timings.

### Later

- **egui and eframe** (the window): a GUI toolkit is far too large to write. Keep as
  in ADR-0001; count its tree when the window starts.
- **gif** (animation export): evaluate when animation export is built.

## Decision

- Our own MCP server over standard input and output, driven by the command
  registry. No rmcp, tokio or schemars.
- Use serde_json and png.
- Our own zip reader and writer for `.ochre`, confirmed when the file
  format is built.
- Every other crate is evaluated the same way when it is first needed, with
  its licence, tree size and what it saves recorded with the change that adds it.

## Consequences

- The command registry is the single description of every command; MCP tool
  definitions are generated from it, never written twice.
- We own a small amount of protocol and container code and its tests.
