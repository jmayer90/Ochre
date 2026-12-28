# Ochre

A clean, fast pixel-art and tile editor, written in Rust, that an AI agent
can drive as easily as a person can with a mouse.

You draw in Ochre's window. An agent such as Claude Code draws in the same
window through [MCP](https://modelcontextprotocol.io), stroke by stroke, and
gets a picture of its work back. You watch each change land and can take
over at any moment. You and the agent draw through the same commands, on
the same document with the same undo history.

![The Ochre window: drawing tools on the left, a small house and a lamp post on the canvas, and the preview, palette and layers on the right](docs/images/window.png)

Ochre is named after the earth pigment coloured by iron oxide: rust you
paint with, and the oldest paint people used.

## What it can do

- **Indexed colour on a locked palette.** Every pixel is a palette colour,
  so nothing off-palette can be drawn. Ramps, gradients and hue-shifted
  ramps, and a shading pen that steps along a ramp.
- **Drawing tools:** pen (round or square, pixel-perfect lines), eraser,
  lines, rectangles and ellipses, fill, colour picker, rectangle select and
  magic wand, move, free transform that keeps pixel art clean, symmetry on
  up to four axes, and texture brushes (density, scatter, dither patterns).
- **Layers and groups,** with opacity, blend modes, solo and mute.
- **Tiles:** the canvas is a grid of slots that can show tiles from the
  document's tileset, in any of eight orientations. Edit a tile anywhere and
  every copy updates. Import pictures and mock-ups split into unique tiles,
  with flips and turns recognised.
- **Terrain:** draw six pieces, generate a full terrain set (a 47-tile
  blob set or a 16-tile dual grid), and paint with a terrain brush that
  picks the right tile as you go. Paint tiles at random from a weighted mix.
- **Animation:** frames are runs of tiles, with a timeline, frame-by-frame
  drawing on the canvas, onion skins, playback and per-frame timing.
- **Exports:** PNG, sprite sheets with JSON, animated GIFs, frames as PNGs,
  tileset pictures, and [Tiled](https://www.mapeditor.org) maps and tilesets
  with their terrain.
- **A mock scene view,** for agents and command files: a region at the
  game's zoom under the project's lighting (day, dusk, night), with glowing
  lights.
- **Several documents in tabs,** a dark theme (light and system too), crash
  recovery, named undo for every action, and shortcuts that follow common
  drawing software and can be changed.

![A pond painted with the terrain brush, with the hand-drawn pieces it was generated from along the top](docs/images/terrain.png)

![A bouncing ball in frame view, with its four frames in the timeline](docs/images/animation.png)

The full list, with every tool, key and option, is in
[the requirements](docs/requirements.md).

## Status

Ochre is at version 0.1. Everything planned for it is built and covered by
an automated test suite; the [roadmap](docs/roadmap.md) lists the known gaps.
It was made to draw the art for a 2D
game in development and has not yet carried a whole game, so expect rough
edges.

It is built and tested on **Windows 11** only. The libraries it uses run
elsewhere, but it has not been built or tried on macOS or Linux.

## Building

You need [Rust](https://rustup.rs) 1.95 or newer. The project is developed
on the GNU toolchain (`stable-x86_64-pc-windows-gnu`), which needs a
one-time setup for the window to link: see
[Building](docs/architecture.md#building). The MSVC toolchain has not been
tried.

```
cargo build --release -p ochre
```

That makes two programs in `target/release`: `ochre-app.exe`, which is
Ochre, and `ochre.exe`, a small console front for terminals and agents that
runs it. Use `ochre.exe` from a terminal or for MCP; `ochre-app.exe` opens
the window without a console window beside it. The library crate,
`ochre-core`, builds and tests without the setup above.

## Installing

Download `Ochre-setup-0.1.0.exe` (about 10 MB) from
[Releases](https://github.com/jmayer90/Ochre/releases), or build it yourself
with `.\scripts\build-setup.ps1`, which puts it in `target\setup\release`.
You need Windows on a 64-bit Intel or AMD processor.

Running it installs Ochre for you, with no administrator prompt:
into `%LOCALAPPDATA%\Programs\Ochre`, with an Ochre entry in the Start menu.
`.ochre` files then open in Ochre, and Ochre is offered under Open with
for PNG files. Windows lets only you make a program the default for a file
type another program has, so to have PNGs open in Ochre on a double-click,
right-click a PNG, choose Open with > Choose another app, pick Ochre and
choose Always. Opening a file while Ochre is open adds it as a tab.

The setup file is not signed, so Windows SmartScreen warns the first time
it runs (More info > Run anyway). To check that a download is the file that
was published, compare `Get-FileHash Ochre-setup-0.1.0.exe` in PowerShell
with the `.sha256` file beside it.

To uninstall, use Settings > Apps > Installed apps > Ochre > Uninstall. It
removes the program and everything it registered, and asks whether to
delete your settings too; your documents are never touched. From a
terminal, `ochre install` and `ochre uninstall` do the same for the copy
you run them from.

## Using it

```
ochre [file.ochre]                    open the window
ochre mcp                             serve every command to an agent over MCP
ochre run <commands.jsonl> --out dir  run a command file headless
ochre export <file.ochre> --out dir   write a document's pictures and files
ochre commands                        list every command and its parameters
ochre install | uninstall             install this copy for you, or remove it
ochre --help                          all of the above, with every option
```

### Drawing by hand

Run `ochre` (or open a `.ochre` file or a PNG with it). File > New makes
a picture, a tiled document or an animated sprite. Tools sit on the
left; the palette, tiles, terrain, layers and history are in the dock on the
right; the animation timeline runs along the bottom. Each tool's key and
modifier tricks are in its tooltip, and View > Settings (Ctrl+,) changes
preferences and shows where the file that holds the keys is.

Documents are saved as `.ochre` files: a single zip holding a JSON
description and indexed PNGs, documented field by field in
[the file format](docs/file-format.md).

### Working with an agent

`ochre mcp` serves Ochre's commands (109 of them) as MCP tools over
standard input and output. If the Ochre window is open, the agent's commands
act on the document in front and you see them happen; if not, the agent
works on a document of its own, headless.

For [Claude Code](https://claude.com/claude-code), this repository's
[`.mcp.json`](.mcp.json) already points at the release build, so starting
Claude Code in this folder is enough. For another MCP client, or another
folder, give it the full path:

```json
{
  "mcpServers": {
    "ochre": {
      "command": "C:/path/to/Ochre/target/release/ochre.exe",
      "args": ["mcp"]
    }
  }
}
```

A good first prompt: *"Make a 16x16 document and draw a lantern; show me
each step."* The agent sees its work with `view`, which returns a picture,
and can wrap each step in `begin_transaction` and `end_transaction` so it
undoes as one.

### Command files

A command file is one JSON command per line; the same commands the agent
uses. `#` starts a comment.

```jsonl
# A 16x16 picture: a filled square, an outline and a line, then a look at it.
{"cmd": "new_document", "width": 16, "height": 16}
{"cmd": "rect", "x": 2, "y": 2, "width": 12, "height": 12, "color": 1, "filled": true}
{"cmd": "rect", "x": 2, "y": 2, "width": 12, "height": 12, "color": 6}
{"cmd": "line", "x0": 3, "y0": 12, "x1": 12, "y1": 3, "color": 9}
{"cmd": "view", "zoom": 8}
{"cmd": "save", "path": "hello.ochre"}
```

`ochre run hello.jsonl --out .` runs it, writes each `view` as a PNG, and
saves `hello.ochre`.

### Exports for a game's build

`ochre export <file.ochre> --out <folder>` writes everything a document
has: the picture, sprite sheets and GIFs for its animations, its tileset,
and Tiled files if it has tiles. Flags pick some of these (`--png`,
`--layers`, `--sheet`, `--gif`, `--frames`, `--tileset`, `--tiled`), and
`--scale` enlarges pictures. A game's build script can call it so the art
stays in `.ochre` files.

## Samples

[`samples/`](samples) holds command files that show each part of Ochre;
each says at the top what it shows. Run one from the repository root:

```
cargo run --release -p ochre -- run samples/terrain.jsonl --out target/samples
```

Keep `--out target/samples`: the samples that save or export write there
too, and `--out` is what makes the folder.

| Sample | Shows |
| --- | --- |
| `shapes.jsonl` | Every drawing command, to judge shapes by eye |
| `lantern-16.jsonl`, `villager-16.jsonl` | Small sprites drawn the way an agent draws |
| `lantern-layers.jsonl` | Layers, saved and opened again |
| `symmetry.jsonl` | Mirrored drawing, on the canvas and per tile |
| `tiles.jsonl` | Tiles placed turned and mirrored; one edit updates every copy |
| `animation.jsonl` | A four-frame animation exported as a GIF and a sprite sheet |
| `terrain.jsonl` | A terrain set generated from six pieces, painted, exported to Tiled |
| `terrain-three.jsonl` | Three terrains in one set, and a random mix kept with the document |
| `night-street.jsonl` | The mock scene view by day, at dusk and at night ([`ochre-scene.json`](samples/ochre-scene.json)) |

## Documentation

- [Requirements](docs/requirements.md): what Ochre does, in full.
- [Architecture](docs/architecture.md): how the code is organised, how a
  command flows, how to add one, and building.
- [The file format](docs/file-format.md).
- [Roadmap](docs/roadmap.md) and [decisions](docs/decisions/README.md): how
  it was built, and why.
- [Documentation map](docs/README.md): which document owns which fact.

## Contributing

Reports from using Ochre are the most welcome thing you can send.
[CONTRIBUTING.md](CONTRIBUTING.md) says how to report a fault or offer a
change.

## How the project is run

Ochre is built in small steps. Every change is tested (`cargo fmt --check`,
`cargo clippy --all-targets` with no warnings, `cargo test`), and measured
where speed is at stake. [AGENTS.md](AGENTS.md) is the working agreement for
coding agents in this repository.

Its workflow was learned from PyxelEdit by using it as an ordinary user,
clean-room, and improved with ideas from open-source editors. No code,
art, icons or wording from other editors is used.

## Licence

Ochre is licensed under either of

- the MIT licence ([LICENSE-MIT](LICENSE-MIT)), or
- the Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE)),

at your option. This is the same choice Rust itself and most Rust libraries
offer. The libraries and fonts built into Ochre have licences of their own,
in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt), which the installer
puts beside the program.

Unless you say otherwise, any contribution you submit for inclusion in Ochre,
as defined in the Apache-2.0 licence, is dual-licensed as above, without any
additional terms or conditions.
