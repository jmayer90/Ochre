# ADR-0001: Build our own pixel editor, clean-room in Rust, MCP first

**Status:** Accepted, 2026-12-05. The dependency list under *Stack* is revised by
[ADR-0003](ADR-0003-dependencies-for-core-and-mcp.md) (accepted 2026-12-05):
no rmcp, and our own zip code.

## Context

Ochre began as the art tool for a 2D game. The game's art was to be drawn
stroke by stroke, not made by an image-generation model, by a person and an
agent working in the same editor. So the editor had to let an agent draw
through MCP and see its work, with a clean interface, speed and a workflow as
simple as PyxelEdit's. It had to be free or open source, and tools we build
are written in Rust.

## Options

1. **PhotoCraft with its MCP server.** Free and open source, and the agent can
   see its canvas, but it is a photo editor with no pixel-art tools.
2. **Aseprite with an existing MCP server.** The strongest pixel editor with
   the most mature MCP server, but it is paid, building it from source needs
   Visual Studio, and its interface has more in it than we want.
3. **A free editor plus an MCP server we write** (Pixelorama, LibreSprite).
   No MCP exists for either; we would be bolting onto a large codebase in
   another language (GDScript, or C++ under the GPL).
4. **Our own editor in Rust, clean-room,** with PyxelEdit's workflow as the
   base, improvements from open tools, and MCP as a first-class interface.

## Decision

Option 4.

- **Clean-room:** PyxelEdit is studied only by using it. Its code, files,
  icons and wording are not used. Its behaviour informs our own
  [requirements](../requirements.md), written in our words.
- **Borrowing rules:** code under MIT, Apache-2.0 or CC0 may be used with
  attribution (for example Pixelorama, Piskel, Rust crates). GPL code
  (LibreSprite, rx, GrafX2) and Aseprite's proprietary source are ideas
  only. Ochre itself is licensed under MIT or Apache-2.0, at the user's
  choice.
- **Stack:** Rust on the GNU toolchain; egui for the interface (MIT or
  Apache-2.0); rmcp, the official Rust MCP SDK (Apache-2.0); `png` and `gif`
  crates. Each dependency is named with its licence before it is added.
- **Shape:** one command registry behind the interface, shortcuts, command
  files and MCP; indexed colour on a locked palette; Tiled export.
- **Built in parts,** each usable on its own ([roadmap](../roadmap.md)).

## Consequences

- Art made by the agent is still AI-made content for Steam's disclosure,
  even though it is drawn stroke by stroke.
- We own the tool: features can fit a game's needs (Tiled export, palette
  lock, palette swaps), and a game's own tools can share Ochre's core library.
- Building an editor costs real work before any art exists.
