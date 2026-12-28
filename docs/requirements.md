# Ochre: Requirements

This document owns what Ochre must do. It is a clean-room specification: the
base workflow was learned by using PyxelEdit as an ordinary user, improved
with ideas from open tools. No PyxelEdit code, files, icons or wording are used. The decision to build it is
[ADR-0001](decisions/ADR-0001-build-our-own-editor.md) (accepted); the order
it is built in is the [roadmap](roadmap.md).

Everything here is built, apart from the gaps the [roadmap](roadmap.md)
lists.

## Principles

Ochre is to have a clean interface and tools that work, be fast, and be made
for agents as much as for people.

1. **Clean, not pixel-styled.** A plain, modern interface with readable text,
   simple icons and quiet colours, dark by default. The art is pixelated; the editor is not.
2. **Small and solid.** A short list of tools that each do one thing well.
   Add only what earns its place.
3. **Fast.** Instant response to every stroke, even on a laptop's
   integrated graphics. Redraw only what changed.
4. **AI native.** Every action is one command in one registry. The menus,
   buttons, keyboard shortcuts, scripts and the MCP server all call the same
   commands. An agent can draw anything a person can, and sees the result.
5. **The palette, locked.** Documents are indexed colour on their palette,
   so every pixel is a palette colour by construction. A project palette
   can be shared by many documents.
6. **Open, portable and fast files.** See [The file format](#the-file-format).

## The workflow we keep from PyxelEdit

### Documents

- **Two kinds:** a tiled document (so many tiles wide and high, each tile so
  many pixels square) or a single image. New-document dialog shows the total
  size as you type.
- **Resize** the canvas (with an anchor) or the tiles; duplicate a document.
  Resizing tiles (Image or Tiles > Resize tiles…, `resize_tiles`) keeps every
  tile, slot link, animation and terrain set: each tile's pixels keep their
  size, placed by an anchor (centre by default) and padded or cut, or are
  scaled to the new size, nearest pixel. The canvas stays the same number of
  tiles across and down, and it is one undo step. A slot showing a tile turned a quarter loses its link if the new
  tiles are not square, keeping its pixels.
- **Files:** several documents open at once, each in a tab above the canvas.
  New, Open (an `.ochre` file, or a PNG, whose colours become the palette), Save, Save as, Close, recent
  documents; dropping a file on the window opens it. New and Open add a tab
  (an untouched blank tab gives way), opening a file that is open already
  brings its tab forward, Ctrl+Tab and Ctrl+Shift+Tab step through the tabs
  and View > Documents lists them. When there are more tabs than fit, the
  strip scrolls (the mouse wheel too), keeps the tab in front in view, and a
  button at its end lists them all.
  Each tab keeps its own undo, view,
  selection, frame and tile choices; copy and paste work between tabs.
  Closing a tab, or the window, asks about each document with unsaved
  changes. Agents' commands act on the tab in front; `info` lists the tabs
  and `switch_document` brings another forward.

### Tiles

- **The canvas is a grid of tile slots.** A slot is either free pixels or a
  reference to a tile in the document's tileset.
- **Add to tileset:** one click turns a canvas slot's pixels into a new
  tileset tile and links the slot to it.
- **Place:** stamp the selected tileset tile into a slot, in any of the
  eight orientations (four rotations, each optionally mirrored). Rotate and
  flip with the transform keys while placing. Right-click a slot to pick up
  its tile.
- **Edit one, update all:** drawing on any instance changes the tile, and
  every instance updates live, whatever its orientation. The tileset,
  preview and animation views update with it.
- **Tile mask:** an option that keeps a stroke inside the tile it started in.
- **Offset:** shift a tile's contents with wrap-around, for seamless tiles.
- **The tileset is a store:** tiles stay whether or not any slot shows them
  (unused ones are dimmed and marked), until Delete tile or Remove unused.
  New tile makes a blank one; Duplicate copies one; drag a tile in the
  Tiles panel to reorder the tileset; the Clear stamp empties slots. The
  panel zooms its thumbnails and sets how many go in a row.
- **Draw on a tile directly:** double-click a tile to open it large, with a
  copy on every side, and draw with a pen, eraser, fill or picker, even when
  no slot shows it; every slot showing it follows. A stroke across an edge
  carries on at the opposite edge.
- **Import tiles** from a tileset picture or another Ochre document with the
  same tile size; tiles already there, turned or mirrored too, are skipped.
- **Tidy:** merge duplicate tiles, remove unused tiles, re-identify slots
  against the tileset.
- **Show tile indices** on the canvas; hover shows the tile under the cursor.

### Drawing tools

One key each, with the key and modifier tricks shown in every tooltip.

**Shortcuts follow common drawing software,** mainly Photoshop's
conventions, which Krita and most editors share. Every binding lives in a keymap file
and can be changed.

| Tool | Key | Notes |
| --- | --- | --- |
| Pen | B | Size, round or square, pixel-perfect (clean 1-pixel lines). Shift draws a straight line from the last point. Shift+B cycles the pen's modes: pen, shading, colour replace. Colour replace changes only pixels of the other colour: the left button turns the secondary colour into the primary, the right button the other way. |
| Eraser | E | Same options as the pen. Erases to colour 0, which is transparent in the starter palette. |
| Shapes: line, rectangle, ellipse | U, Shift+U cycles | Outline or filled, with the pen's size; shown as you drag, Esc cancels. Shift snaps lines to clean pixel angles (level, upright, 45°, two by one) and keeps shapes square or round; Alt draws from the middle. |
| Fill | G | Contiguous or global; Keep in tile, in the options bar, keeps it (and strokes and shapes) inside the tile where it starts. |
| Colour picker | I, or hold Alt with the pen, eraser or fill | From the current layer or all visible layers. The left button sets the primary colour, the right the secondary; where nothing is drawn it picks colour 0. |
| Rectangle select | M | Drag to select; a click selects nothing. Shift adds, Alt subtracts. While something is selected, drawing, fill and clear stay inside it. The selection shows as marching ants. |
| Magic wand | W | The connected area of one colour, or that colour everywhere; same modifiers. |
| Move | V | Moves the selection or layer; the pixels float until put down (Enter, or any other edit) or put back (Esc). Arrow keys nudge by one pixel, Shift+arrow by ten. |
| Tile stamp | S | Places tiles (named after the clone stamp, which shares the key). |
| Tile offset | O | No common key exists for this; O is our choice. |
| Pan, zoom | hold Space or H, Z | Ctrl+0 fits the canvas, Ctrl+1 shows actual size, Ctrl+= and Ctrl+- zoom. |

**Texture** (the options bar's Texture menu, for the pen, eraser, shapes
and fill, and the same options on the drawing commands): Density draws a
share of the pixels; Scatter lets each dab of a stroke or line wander a few
pixels; Dither draws in an ordered pattern (checker, quarter, three
quarters, eighth, rows, columns, diagonal), its other pixels in the other
colour or left alone. Patterns line up with the canvas, so separate strokes
join. Which pixels density keeps and where scatter moves a dab follow from
each pixel's place and a seed: a command with the same seed repeats
exactly, and the window takes a new seed for each stroke.

Common keys elsewhere:
- **Colours:** X swaps primary and secondary.
- **Brush size:** [ and ] make it smaller and larger.
- **Undo and redo:** Ctrl+Z undoes; Ctrl+Shift+Z and Ctrl+Y redo.
- **Selection and tile transforms:** Shift+H and Shift+V flip; Shift+R
  rotates 90°.
- **Free transform:** Ctrl+T (Image > Free transform) puts a box with
  handles round the selection, or the whole layer: drag a handle to scale
  (Shift keeps the shape), outside the box to turn (Shift snaps to 15°),
  inside to move; the options bar takes width, height and angle as numbers.
  Enter applies as one step, Esc puts everything back. Scaling picks the
  nearest pixel and turning samples a Scale2x-smoothed copy, so lines stay
  clean and no colour outside the palette appears. The `transform` command
  does the same with numbers.
- **Selection:** Ctrl+A selects all, Ctrl+D nothing, Ctrl+Shift+I inverts.
- **Clipboard:** Ctrl+C copies, Ctrl+Shift+C copies all visible layers
  merged, Ctrl+X cuts, Ctrl+V pastes as floating pixels, Delete clears.
  Copies go to the system clipboard as pictures; a picture from another
  program is pasted with each colour turned into the nearest palette colour,
  and a notice says how many.
- **Animation:** , and . step back and forward a frame; Enter plays and
  pauses.

### Animation

- **An animation is a run of tiles on the canvas,** read left to right.
  Set its range by dragging across slots. Because frames are tiles, a frame
  can reuse a tile and every frame that uses it updates together.
- **Frame by frame:** the canvas can show just the current frame, drawn on directly, and play there. The
  sheet view still shows every frame side by side.
- **A timeline along the bottom** with the frames as thumbnails.
- **Animated sprites:** a new document can be an animated sprite (frame
  size and count), so the row of tiles under it never needs managing.
- **Onion skin:** ghosted previous and next frames, toggled separately;
  over the frame (only what differs from it, so they show on an opaque
  background) or under it, at a strength that can be set, and one to four
  frames each way.
- **Playback:** play, step and restart, on the canvas; drawing pauses it.
- **Timing:** a frame time per frame, and a speed multiplier per animation.
- **Frame tools:** insert, duplicate, delete and move frames across all
  layers; adding a frame at the end makes room for it. Copy a frame and
  paste it over another, in the same or another animation: every layer,
  with tile links kept while the tile still shows those pixels. Paste with
  nothing copied changes nothing and says so.
- **Exporting animations:** a sprite sheet (one animation or all, each
  starting a row, optionally wrapped to a number of columns), an animated
  GIF, or each frame as a PNG; the dialog remembers its folder and can open
  it afterwards.

### Layers

- Add, delete, duplicate, merge down, reorder.
- Per layer: name, visibility, opacity, blend mode (a short list), solo and
  mute.
- A layers panel with thumbnails: click to choose, double-click to rename,
  drag to reorder, and buttons to add, duplicate, delete and merge down.
- Groups, one level deep: a group has a name, visibility, opacity (which
  multiplies its layers' own), solo and mute, and folds open and closed in
  the panel. Drop a layer on a group's header to put it in; drag it away
  from the group, or Layer > Take layer out of its group, to take it out. A
  group's layers stay together in the stack. New group (Ctrl+G) groups the
  current layer. Delete, with a group chosen, or Layer > Delete group, takes
  the group away and keeps its layers.
- On a tiled document, merge down either unlinks the lower layer's changed
  slots, or keeps its tile links (Layer > Merge down, keeping tile links):
  the merged pixels go into its tiles, so every copy changes too.

### Palette

- A swatch grid with a colour editor (hue, saturation and value; RGB; hex).
- Presets; import from an image; export to an image; sort; remove
  duplicates; replace one colour with another across the document.
- Palette swap: preview a document under another palette (for seasons and
  time of day).
- Gradient: add a chosen number of colours (default 4) stepping evenly from
  the primary to the secondary, mixed in OKLab so the steps look even,
  beside the primary, darkest first, marked as a ramp, in one undo step. A
  hue shift (0 to 100%) bends the ramp the way pixel artists do: shadows
  lean toward blue-violet and lights toward yellow. The dialog previews it.
- Palette files: PNG pictures, `.hex` lists and GIMP `.gpl` palettes, in
  and out. Built-in presets are palettes Ochre makes itself; any other
  palette comes in as a file.

### Panels and feedback

- Panels: preview (with its own zoom), palette, tileset, layers, info
  (size, zoom, cursor position, tile and position in tile), and the
  animation timeline. Panels collapse and resize, and every panel is in
  view without scrolling a long column: tab groups on the
  right, the timeline along the bottom.
- **Dark by default,** with light and follow-the-system as choices.
- Short notices for each action ("Opened", "Undo draw tile").
- Named undo and redo for every action.
- Autosave to a recovery folder; restore after a crash.

### Import and export

- Import images, animated GIFs, and tiled images (finds every unique tile).
- Export image, selection, tileset, animations (sheet or GIF) and tilemap.
- Repeat the last export with one shortcut.

## What Ochre adds

From the survey of open tools (Pixelorama, Piskel, LibreSprite, rx,
Aseprite's public documentation, Tiled) and from use. Ideas only; no GPL or
proprietary code.

1. **One command registry** (the model rx uses): commands with names and
   parameters, used by UI, keys, scripts and MCP alike. Settings and key
   bindings are commands too, so a session can be replayed from a file.
2. **Transactions:** group many commands into one undo step, so an agent's
   "draw a lantern" is one undo, not two hundred.
3. **Flip-aware tile matching:** when importing or tidying, recognise a tile
   that is a rotated or mirrored copy of another and link it with the right
   orientation.
4. **Tile edit modes:** edit in place (all instances change), auto (editing
   one instance splits it into a new tile when needed), and stamp (each edit
   makes a new tile). From Pixelorama.
5. **Terrain authoring:** define terrain sets and export them as Tiled terrain
   (Wang) sets; generate a full set from a few hand-drawn pieces using
   dual-grid tiling (about 6 base tiles with rotations) or the 47-tile blob
   layout.
6. **Weighted random painting:** paint with several tiles at chosen weights,
   for grass and rock variety.
7. **Tiled export as a first-class format:** `.tsx` tilesets and `.tmx` maps
   with the orientation flags Tiled uses, and properties carried through.
8. **Symmetry drawing:** draw on one side and the same stroke appears
   mirrored on the others, with every drawing tool.
   - Four axes to start: horizontal, vertical, and the two diagonals. Any
     mix can be on at once; all four together give eight-way symmetry.
   - Each axis can be moved. It snaps to a pixel edge or a pixel centre, so
     even and odd widths both mirror cleanly.
   - Axes belong to the canvas, or to the current tile so the same symmetry
     repeats in every tile.
   - The axes show as thin guides and toggle from the toolbar.
   The idea comes from Pixelorama; diagonals and per-tile axes are ours.
9. **Palette ramps and shading:** mark ramps in the palette (dark to light);
   the pen's shading mode steps a pixel along its ramp. Cheap on a locked palette and
   right for hue-shifted shadows.
10. **Tags on animations:** forward, reverse and ping-pong playback, exported
    as named animations in the sheet's JSON.
11. **Reference layer:** an image to trace or compare against, never
    exported.
12. **Seamless preview:** show a tile repeated 3×3 while drawing it.
13. **Command line:** export headlessly (sheets, JSON, split by tag or
    layer) for build scripts.
14. **Tooltips everywhere,** including panel buttons.
15. **Reshaping:** free transform with a clean pixel-art rotation, tile resizing that keeps
    tiles and can be undone, and texture brushes (scatter, density, dither).

## The file format

A document is a single file, in an open and portable format that is fast and
efficient. There is no importer for `.pyxel` files.

Decided in [ADR-0002](decisions/ADR-0002-document-file-format.md) (accepted 2026-12-05), which
compares how other editors do it:

- **One file:** an `.ochre` document is a zip holding `document.json` (layers,
  tiles and orientations, animations, palette and ramps, symmetry, view
  state), the pixels as indexed PNGs, and a flattened `preview.png`.
- **Nothing held back:** the JSON can describe every feature Ochre has.
  Openness only means other programs can look inside; Ochre's exports (PNG,
  GIF, sprite sheets with JSON, Tiled files) are how other tools use the art.
- **Fast:** our art is tiny, so a document opens in milliseconds. The editor
  works in memory and saves in the background without pausing a stroke. The
  benchmark measures open and save times.
- **Versioned:** a format version number from the start, so later versions add
  fields without breaking older files.
- **Documented** in this repository, field by field:
  [the file format](file-format.md).

## The MCP interface

- **Every command is an MCP tool,** with the same names and parameters as
  the registry, plus query tools that return the document as JSON (size,
  tiles, layers, frames, palette).
- **Agents see their work:** each change can return an image of what
  changed; view tools render the canvas at a chosen zoom, a single tile, the
  tileset, a tile repeated 3×3, the frame strip, an animation as a strip or
  GIF, and a mock scene at game zoom with the project's lighting.
- **Drawing like a hand:** strokes, lines, shapes and fills take pixel
  coordinates and palette indices; nothing off-palette can be drawn.
- **Transactions** wrap a whole drawing step into one undo.
- **You watch live:** when the editor window is open, MCP commands
  act on the open document; you see each stroke land and can take
  over with the mouse at any moment.

## Not doing

Full RGB colour modes beyond the palette, 3D layers, shader effects, audio,
video export, a separate scripting language (MCP and the command file
replace it), a pixel-art-styled interface, and importing PyxelEdit's `.pyxel`
files.

## Technology

Set by [ADR-0001](decisions/ADR-0001-build-our-own-editor.md) (accepted);
which libraries we use and which we write ourselves is
[ADR-0003](decisions/ADR-0003-dependencies-for-core-and-mcp.md) (accepted).

- Rust on the GNU toolchain, as a Cargo workspace: a core library, an MCP
  server and a window app.
- Interface: egui (MIT or Apache-2.0), an immediate-mode toolkit that is
  fast and clean by default.

## Installing

Ochre installs and uninstalls itself, with no installer tool.

- One setup file installs Ochre for the person signed in, with no
  administrator prompt: a Start menu entry, `.ochre` files opening in
  Ochre, and Ochre offered under Open with for PNG files (Windows lets
  only the person make it the PNG default).
- Uninstalling, from Settings > Apps > Installed apps, removes the program
  and everything it registered, asks each time whether to delete Ochre's
  settings too, and never touches documents.
- A file opened while Ochre is open comes up as a new tab in that window.
- The window opens with no console window beside it; `ochre` in a terminal
  and `ochre mcp` for agents work as before.
