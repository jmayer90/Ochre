# Architecture

How Ochre's code is organised. What it must do is in the
[requirements](requirements.md); the choices behind it are in the
[decisions](decisions/README.md).

## Workspace

| Path | What it is |
| --- | --- |
| `crates/ochre-core` | The library: documents, palettes, drawing, undo, rendering and the command registry. No interface code. The MCP server, and the window build on it, and a game's own tools can too. |
| `crates/ochre` | Two programs. `ochre-app` (`src/main.rs`) is Ochre, built as a Windows program, so its window opens without a console window; `ochre` (`src/front.rs`) is a small console program that runs `ochre-app` beside it with the same arguments, waits, and passes terminal input and output through by copying (pipes, as for `ochre mcp`, are handed over untouched). `build.rs` packs the icon from `assets/` (`icon.jsonl` draws it with `ochre run`; `build/icon.rs`, shared with the setup, does the packing) into `ochre.ico` and, on Windows, a resource file per program with the icon, name, version and manifest, linked in. `src/install.rs` is `ochre install` and `ochre uninstall`. Ochre itself: `ochre [file.ochre]` opens the window (`src/window.rs`), `ochre run` replays command files headless, `ochre export` writes a document's pictures, GIFs, sheets, tilesets and Tiled files for build scripts (`src/export.rs`, through the same export commands), `ochre mcp` serves every command as an MCP tool over stdio (`src/mcp.rs`), `ochre commands` lists them. `src/link.rs` connects `ochre mcp` to an open window; `src/keymap.rs` holds the window's shortcuts, `src/tools.rs` its drawing tools and their options, `src/window/menus.rs` the menu bar and the window's dialogs, `src/window/selection.rs` the selection tools, marching ants and clipboard, `src/window/dock.rs` the workspace: the right dock's tabbed groups (Preview, Palette, Tiles | Terrain, Layers | History, Info | Agent | Reference), each resizable, and the Animation timeline along the bottom, `src/window/icons.rs` Ochre's own icons, drawn as shapes so they stay crisp at any scale, for the tool bar and the panels' buttons, `src/window/panels.rs` the preview, info and history panels, notices, the Settings window and the recovery offer, `src/window/reference.rs` the reference picture's panel, texture and dragging, `src/window/tiles.rs` the Tiles panel, the tile stamp and offset tools, tile lines and numbers and the seamless preview, `src/window/tile_editor.rs` the window that draws on one tile with copies round it, `src/window/free.rs` the free transform's box, handles, dragging and options, `src/window/symmetry.rs` the Mirror menu, the axes' guides and moving them, `src/window/animation.rs` the Animation timeline's contents and menu, playback, onion skins, frame view and animation exports, `src/window/terrain.rs` the Terrain panel, its dialogs and the terrain brush, `src/prefs.rs` what the window remembers between runs (its theme too: dark unless View > Theme says light or the system's; and the dock's open tabs and group heights, dropped when the dock's arrangement changes), `src/recovery.rs` autosave copies, and `src/files.rs` the system file dialogs (`rfd`), recent documents and the settings file. |
| `crates/ochre-setup` | `Ochre-setup-<version>.exe`: carries `ochre-app.exe` and `ochre.exe` compressed (packed by `build.rs` from the folder `OCHRE_SETUP_FROM` names), unpacks them into a temporary folder and runs `ochre-app install` there. Without `OCHRE_SETUP_FROM` it builds empty and says how to make a real one. |
| `scripts/build-setup.ps1` | Builds the setup in `target\setup`, apart from `target\release`, so a running Ochre or agent does not block it. |
| `.mcp.json` | Lets Claude Code start `target/release/ochre.exe mcp` for this repository. |
| `samples/` | Command files that draw example pictures; run by the tests. |

Dependencies: the core has `serde_json` and `png`, plus `miniz_oxide` and
`crc32fast`, which png already brings and our zip code uses directly
([ADR-0003](decisions/ADR-0003-dependencies-for-core-and-mcp.md)). The
`ochre` program adds `eframe` (egui) with only its OpenGL renderer,
built-in fonts and clipboard (pictures through `arboard`), for the window,
and `rfd` for the system's file dialogs and the installer's message boxes.
The core writes animated GIFs with `gif` (MIT or Apache-2.0; one crate more,
as its `weezl` was already there). The setup uses `miniz_oxide` and `rfd`,
and the build scripts `png` and `miniz_oxide`, all already in the workspace.

## The core, module by module

| Module | Owns |
| --- | --- |
| `color` | `Rgba`, hex parsing, hue, saturation and value, lightness; `Oklab` and `gradient` (in-between colours, mixed in OKLab, optionally hue shifted); `Palette` (1 to 256 colours, and its `Ramp`s: runs of colours, dark to light, with each colour's next step along them for the shading pen); the presets, all made by Ochre itself. |
| `palette_file` | Palettes as files: a picture (`.png`), a `.hex` list and a GIMP `.gpl`, read and written. A list with no transparent colour gets one first, so colour 0 stays clear. |
| `document` | `Document`: width, height, palette, and a stack of `Layer`s (bottom first), an optional tile `Grid` with the tileset, an optional `Reference` (a full-colour picture with its place, size in percent, opacity, and whether it shows over or under the drawing; never part of the layers), each layer with `LayerProps` (name, visibility, opacity, `Blend` mode, its
`Group`), the `Group`s (name, visibility, opacity, folded or open, and a
`LayerView` of their own), a `LayerView` (solo and mute: shown in the window and its exports, but neither saved nor undone) and one byte per pixel holding a palette index and, on a tiled document, each slot's link to a tile (kept equal to that tile's pixels); the current layer. `shown_layers` says which layers show. `Bounds`. |
| `tiles` | The tile grid (`Grid`), the eight orientations (`Orient`: quarter turns after an optional mirror, with composition and inverse), a slot's link (`TileRef`), tiles as shared pixel arrays, the edit modes (`TileMode`), and `TileIndex`, which finds a picture in a tileset in any allowed orientation by its smallest orientation. |
| `symmetry` | `Symmetry`, the document's mirror axes (left-right, top-bottom and the two diagonals, crossing at one centre kept in half pixels, for the canvas or every tile), and `Mirror`, which lists where a pixel's mirror images go: the group the chosen reflections make, so one axis gives two images and a straight axis with a diagonal gives eight. |
| `animation` | `Animation`: a named run of slots, each a frame, with a time per frame in milliseconds, a speed in percent and a `Direction` (forward, reverse, ping-pong), its play order and times; and `encode_gif`, frames to a looping GIF (one palette of the commonest 255 colours, one transparent colour, times in hundredths), and `decode_gif`, a GIF's frames as they show (earlier frames kept, cleared or restored as each frame says). |
| `selection` | `Mask`, the selection: one bit per canvas pixel, with adding, taking away, inverting, its bounds, and its outline as runs of pixel edges (worked out a word at a time) for the marching ants. `Clip`, pixels taken from a layer with holes where nothing was taken, which flips and turns. |
| `texture` | `Texture`: density (a share of pixels, chosen by a hash of the pixel's place and a seed), scatter (each dab moved by up to `MAX_SCATTER` pixels, by the same hash) and `Dither` (an ordered `Pattern` lined up with the canvas, its other pixels in a second colour or left alone). |
| `transform` | `FreeTransform` (scale x and y, angle, a pivot and a shift; a point maps to pivot + turn(scale(point − pivot)) + shift) and `apply`, which draws a `Clip` through it: each new pixel's centre is mapped back into the source and takes the nearest pixel, so no colour is invented. Any angle other than a right angle samples `Smooth`, the source enlarged up to three times by Scale2x (at most 8 times, 16 million pixels), so diagonals stay clean, as RotSprite does. |
| `shapes` | Which pixels a line, stroke, rectangle or ellipse covers, brush tips (1 to 64 pixels, round or square) and shapes drawn with them, and `PixelPath`, a stroke built a point at a time with pixel-perfect corners dropped as it goes. Also the geometry of dragging: lines snapped to clean angles, boxes kept square or drawn from the middle. Pure; points may lie off the canvas. |
| `history` | Undo and redo stacks of steps. A step is an ordered list of operations (pixels with their layer and before and after index, palette, layer insert, remove, move, settings, current layer, the whole canvas (grid, tileset and slot links included) for resizing, cropping, recolouring and tidying tiles, the selection, the reference, tile pixels, slot links, a tile added, and renumbering every pixel through a map when palette colours move, with the map back for undo); undo reverts them last to first. A transaction gathers edits into one step. |
| `render` | A document, or a region, to an RGBA image at a zoom: the shown layers composited with their opacity and blend mode (`mix`; plain `over` when every layer blends normally), on a checkerboard, with a grid, and with the reference under or over them when asked (`RenderOptions.reference`, for the agent's `view`; exports never ask); layer thumbnails; PNG encoding. |
| `settings` | The editor's settings as commands: `SETTINGS`, the list of every setting with its kind and range, which is `set_settings`'s parameters (so the registry checks values and MCP's schema documents them), and their defaults. `fit_brushes` refuses a brush size over `brush_limit`. |
| `scene` | The mock scene: `Scene`, the project's game zoom, screen size, background and lighting `Condition`s (a tint mixed over everything, colour swaps, and light colours that keep their colour and glow on what is round them), read from `ochre-scene.json` in the document's folder or a folder above it, with placeholder values when there is none; `light`, which lights a rendered picture under one condition, and `upscale`. |
| `command` | The registry: `COMMANDS`, one `CommandSpec` per command (name, summary, typed parameters, and its `Effect`: read-only, edits the document, or other), JSON argument checking, and JSON Schema generation for MCP. |
| `file` | `.ochre` files: `save` (to a temporary file, then renamed over the old one), `open`, and the bytes in between. See [the file format](file-format.md). |
| `zip` | Our small zip reader and writer. |
| `session` | `Session`: one document and its history, (`session/tiles.rs`) the tile commands, (`session/animation.rs`) the animation commands and exports, (`session/import.rs`) importing pictures, mock-ups and GIFs as tiles and animations, (`session/tiled.rs`) the tileset picture and Tiled export, and (`session/terrain.rs`) the terrain commands, and (`session/groups.rs`) layer groups: adding, changing and deleting them, and keeping each group's layers together when a layer joins, leaves or moves. `Session::run(name, args)` parses through the registry and executes; every edit returns an `Outcome` saying what changed. Commands that edit also accept `view: true`, which puts a view of the canvas in the outcome. Also the live stroke the window draws with by hand. |

### Symmetry

Symmetry is applied where pixels are written, so every tool and command
gets it. `paint` (every drawing command), a shape's preview and a stroke by
hand turn each pixel into itself and its mirror images (each place once,
so shading on an axis steps once); a contiguous fill fills again from each
mirror image of its point. With `in_tile`, each copy stays inside the tile
its own starting point is in. The copies are part of the same change, so
one undo takes them all, and on a tiled document they reach other slots
the usual way. The axes are saved with the document but are not an undo
step: they are a guide, like the grid.

### Animations

An animation names a run of slots on a tiled canvas; it holds no pixels.
Frames are slots, so drawing on a frame is ordinary drawing, and a frame
linked to a tile changes with it. Frame commands (`insert_frame`,
`duplicate_frame`, `delete_frame`, `move_frame`) move slot contents,
pixels and tile links on every layer, with the frame times, as one
whole-canvas undo step; inserting only goes into an empty slot after the
run, so no art is covered, except that when the run already ends at the
canvas's last slot the canvas grows by one tile (wider when it is one row
of tiles, else a row taller, so every slot keeps its number) in that same
step. `new_document` with `frames` makes an animated sprite: the canvas
with an animation, "Animation 1", over its first slots. Resizing and cropping move animations with
their slots and drop those that no longer fit; a new tile size drops them
all. Exports render each frame's slot as shown (visible layers, no
backdrop): a GIF in play order, a PNG per frame, or a sheet with one row
per animation and a JSON file describing it. `view_animation` returns the
frames side by side, and the GIF itself when asked (`Outcome.gif`: MCP
sends it as an `image/gif` image, `ochre run` saves it beside the views).

### Tiles

Layers keep every pixel, and a linked slot's pixels are kept equal to its
tile. So drawing, rendering, selection, the clipboard and export know
nothing of tiles. Instead, when a step is recorded, `Session::follow_tiles`
looks at the pixels it changed: a changed pixel in a linked slot is written
to its tile (through the slot's orientation), and every other slot showing
that tile is redrawn there, as more operations in the same step, so one
undo takes it all back. The edit mode can give the slot a new tile instead.
Merging layers unlinks the lower layer's changed slots rather than change
tiles, unless `merge_down` is asked to keep the links (then the merged
pixels go into the tiles and every copy follows); flipping or turning a whole tiled layer moves and turns its links
with it; resizing and cropping go by whole tiles. While a stroke is drawn
by hand, `mirror_live` copies each changed pixel to the other slots at
once, so every copy is seen to follow. `paint_tiles` links slots to
tiles picked at random by weight (`TileMix`), with a small seeded
generator of Ochre's own (`Rng`, SplitMix64) so a seed repeats a result on
any machine; the window's stamp uses it when the Tiles panel has a random
mix. The mix is the document's (`RandomMix`): `set_tile_mix`
keeps it as an undo step, it lives in the `Canvas` snapshot so it follows
the tileset through `retile` (merged tiles add their weights, removed ones
drop out) and keeps its tiles from `remove_unused_tiles`, and it is saved;
`paint_tiles` without tiles paints from it. The Tiles panel edits a copy
and saves each change back (a weight once its drag ends), and takes the
document's mix again whenever it changes, by undo or an agent.

The tileset keeps tiles no slot shows. `new_tile`, `duplicate_tile` and
`move_tile` rebuild it through `retile_to`, the same renumbering delete and
merge use, so slots and terrain sets follow in one `Canvas` step;
`tile_pixels` changes a tile itself and redraws the slots showing it.
`place_tile` without a tile empties a slot. `import_tileset` also takes an
`.ochre` document, whose tiles are drawn in its own palette and matched to
this one's. The window's tile editor (`src/window/tile_editor.rs`) works out
a stroke, fill or pick on the tile itself and sends one `tile_pixels` on
release.

`resize_tiles` builds the whole new `Canvas` at once: each tile through
`Fit` (scaled by the pixel under each new pixel's centre, or placed by an
anchor), each linked slot drawn again from its new tile in its orientation,
and each unlinked slot's own pixels through the same `Fit`. Slot numbers do
not change, so animations and terrain sets carry over untouched. A
selection is dropped; mirror axes whose crossing no longer fits go back to
the middle.

### Terrain

`terrain.rs` holds terrain sets as Tiled has them (Wang sets): named
terrains, and for some tiles a terrain at each corner, edge or both, in
Tiled's order, plus a ninth place, the centre (the slot's own terrain),
without which a blob's lone island could not be told from the background.
Sets name tiles, so they live in the `Canvas` snapshot and follow the
tileset through `retile` (deleting, merging and removing tiles); a new tile
size drops them, and `remove_unused_tiles` keeps their tiles. Painting
reads each slot's terrain from its tile (turned with the slot's
orientation) and picks, for every slot round the painted places, the set
tile (in any allowed orientation) that misses fewest wanted places,
painted ones first, then spreads the painted terrain least, then is
unturned: so six dual-grid pieces paint like sixteen. Corner sets paint
the points where slots meet; edge and mixed sets paint whole slots, where
the lower-numbered terrain takes the border between two, so higher
terrains draw their edges inside themselves. The two generators work on
six pieces: the dual grid turns them into the 16 corner tiles; the blob
builds each of its 47 tiles and the background from quarters, each quarter
from the piece that shows its case (island, strip across, strip down,
cross, inside). Results go into the tileset (identical tiles shared) and
optionally into a block of empty slots, as one undo step. With `extend`
the tiles join an existing set of the same kind instead, the pair's names
numbered into its terrains (new ones added at the end), so a set holds
more than two terrains, generated a pair at a time; in a blob
set the pair's background must be the lower-numbered terrain, since it
takes the border. A tile where three terrains meet is never generated, so
painting there fits only roughly. `Session::preview_terrain` works out a
painting without making it (the same code as `paint_terrain`), and the
window's terrain brush draws those tiles over the slots while it is held,
working it out again when the drag reaches a new point.

### Tiled export

`export_tiled` writes three files into one folder: `<name>.tsx`, the
tileset, pointing to `<name>-tileset.png` (16 tiles a row), and
`<name>.tmx`, a map with one layer per Ochre layer (name, visibility and
opacity kept) whose CSV data holds each slot's tile as Tiled's global ID
(tile number + 1; 0 for no tile) with its orientation as Tiled's flip
flags. `tiled_flags` finds those flags by trying all eight against
`Orient::to_slot`, so the two can never disagree. A slot with pixels but no
tile is empty in the map, and the result counts them. An animation whose
frames are all unturned tiles on one layer becomes a Tiled tile animation
on its first frame's tile, frames in play order (Tiled plays forward only)
with the speed applied to the times; others are listed as skipped. Terrain
sets become `<wangsets>`, with `<transformations>` allowing Tiled's own
brush to turn tiles as Ochre's does; a tile that differs from an earlier
one only in its centre is left out, as Tiled would mix them. Tiled's own
documentation of the TMX and TSX formats is the reference.

### Mock scene

`view_scene` shows the document as the game would: a region (one screen
from the top left unless given, at most 4096 pixels a side) rendered at 1×
with no backdrop, laid over the scene's background, lit under one condition
(the file's default unless named) and enlarged by the game's zoom. The
lighting is a project setting, never part of the call: `ochre-scene.json`,
found beside the document or in up to six folders above it (or named with
`project`, a file or a folder). Lighting swaps colours first, then mixes the
tint over every pixel that is not a light (multiplied, by the condition's
amount; a tint alone means half), then adds each light's glow, falling off
as the square of the distance out to its radius, the strongest light
winning, screened over the pixel. Every field is optional; the module's
own documentation shows the file. Without a file the placeholder values
stand in (zoom 4, a 480×270 screen, day, dusk and night) and the summary
says so. `samples/ochre-scene.json` and `samples/night-street.jsonl` show
one in use. The window's link makes a relative `project` absolute, as it
does `path`.

## How a command flows

```text
JSON {"cmd": "line", ...}  ->  Command::parse (registry checks every argument)
                           ->  Session::execute
                           ->  shapes::line -> Recorder writes pixels, notes changes
                           ->  History::record (or the open transaction)
                           ->  Outcome { summary, change, data, image }
```

Every interface goes through `Session::run`, so the runner, MCP, menus and
shortcuts can never disagree about what a command does.

## The MCP server

`ochre mcp` reads one JSON-RPC message per line from standard input and
writes one reply per line to standard output. It answers `initialize`,
`ping`, `tools/list` (generated from `COMMANDS`) and `tools/call` (which is
`Session::run`). A tool result is the outcome as one line of JSON text, plus
a PNG image when the outcome has one. Command errors are tool errors
(`isError: true`); malformed messages get JSON-RPC errors. The server keeps
one session for the life of the connection, used while no window is open.

## The window and the live connection

The window (`window.rs`, eframe) owns the documents while it is open, in a
`link::Shared` behind a mutex. The document in front is `Shared.session`, so
everything that reads or edits "the document" (the window and agents alike)
works on the front tab; the other tabs wait in `Shared.others` with their
ids, and switching swaps one in (about 0.0001 ms) and carries the pixel and
frame clipboards across. `window/tabs.rs` draws the tab bar and keeps each
tab's view (zoom, scroll, frame, tile and terrain choices, last export,
recovery copy) in a `TabView` keyed by tab id; `App::sync` notices a new
front id, whoever switched, and swaps the view. `link.rs` connects agents to
it:

```text
Claude Code -> ochre mcp --(127.0.0.1, token)--> the window's link thread
                                                 -> Session::run on the shared document
                                                 -> MCP tool result back, repaint requested
```

- The window listens on 127.0.0.1 only, on a port the system picks, and
  writes the port and a random token to `ochre-window.json` in the user's
  temporary folder (`OCHRE_WINDOW_FILE` overrides the path). It removes the
  file when it closes.
- Before every tool call while it has no window, `ochre mcp` reads that file
  and connects; a client must send the token first or is disconnected. Once
  connected, tool calls go to the window, which answers with the finished
  MCP tool result. Relative paths are made absolute in the agent's folder
  first. If the window goes away, that call is a tool error and later calls
  run headless again. A file left by a crashed window is removed by the
  first client that fails to connect (about 0.3 s, once).
- `switch_document` (by index or name) is answered by the link itself, and
  `info` gets a line naming every open tab and the one in front. An agent's
  `new_document` or `open` replaces the front document, as it does headless.
- Each command records what it changed (`link::Dirty`): drawing commands
  give rectangles, which the window redraws in place; anything else that
  edits the document (layers, palette, undo, open) redraws the whole canvas
  from a copy taken outside the lock, so agents never wait on it.
- The window draws the canvas as one texture at one screen pixel per canvas
  pixel, scaled by a whole number of screen pixels per canvas pixel, with
  its own checkerboard and grid (from zoom 4) around it. F3 shows timings;
  setting `OCHRE_STATS` shows them from the start.
- **Drawing by hand** uses the session's live edits. A stroke
  (`Session::stroke_begin`, `stroke_to`) changes the canvas with each
  mouse sample; a shape being dragged is a drawing command shown with
  `Session::preview`, which puts back the last preview and draws the new
  one. Each reports only the pixels that changed, as rectangles (32-pixel
  tiles joined along each row), so a large ellipse moving by a pixel
  redraws its outline, not its whole box; they are redrawn in the same
  frame. `commit_live` makes the edit one undo step when the button is
  released, or when any other command that may change something runs
  first; `cancel_live` (Esc) puts the canvas back. A hand stroke draws
  exactly what the `stroke` command draws with the same points and brush,
  and a committed preview exactly what its command draws (tests check both).
  Drawing commands share one `Ink`: colour, brush size and shape, `only`
  (colour replace) and a `Texture` (`texture.rs`: density, scatter, dither
  and a seed); `pick` reads a colour from the current layer or the top
  visible one. A texture decides each pixel from its place and the seed,
  never from drawing order: `Recorder::set` and the live canvas ask it
  what colour a pixel takes (or to leave it), and scatter moves each dab
  of a path before the brush tip is laid down, so a hand stroke and the
  `stroke` command still draw the same pixels. A textured contiguous fill
  finds its area first, since some of it may keep its colour.
- **Selecting and moving:** the selection is a `Mask` in the document,
  shared as an `Arc`, so the window notices a new one by comparing pointers
  and works out its outline only then. Selection changes are undo steps
  (`Op::Selection`) but do not count as unsaved changes. Drawing, fill and
  clear stay inside it. Moving lifts the selected pixels (the whole layer
  when nothing is selected) into a third kind of live edit, floating pixels
  (`Session::float_begin`, `float_to`, `float_transform`): they are stamped
  on the canvas at their offset and the selection follows them; Enter or
  any other edit puts them down as one step ("Move" or "Paste"), Esc puts
  them back. Pasting floats the clipboard the same way. The `move_selection`,
  `flip`, `rotate` and `paste` commands use the same code and commit at
  once. A free transform (`Session::float_free_transform`) keeps the lifted
  pixels as its source and redraws them from it on every change, so
  shrinking then growing loses nothing; the `transform` command lifts,
  transforms and commits as one step labelled "Transform". The window's
  box, handles and options are in `window/free.rs`. Copies also go to the system clipboard as pictures, through egui's
  clipboard; Ctrl+C, X and V reach the window as clipboard events rather
  than keys. A picture pasted from another program has each colour turned
  into the nearest palette colour; Ochre's own copy, coming back, pastes
  exactly.
- **The palette panel** (`window/palette.rs`) shows the swatches with ramps
  joined into strips. Click and right-click choose the primary and
  secondary colours; double-click opens the colour editor (saturation and
  value square, hue and alpha bars, RGB and HSV numbers, hex, old and
  new); dragging a swatch moves the colour. Palette changes run registry
  commands, which renumber pixels so the picture stays the same; deleting
  a colour in use asks which colour its pixels become. While the editor is
  open, and while a palette file is previewed as a swap, the canvas is
  drawn with those colours in place of the palette's
  (`render::render_with`); the document changes only on OK or Apply. The
  pen's shade mode steps each pixel one place along its ramp, once per
  stroke, using the colour it had before the stroke.
- **The layers panel** (`window/layers.rs`) shows each layer, top first,
  with its visibility, a thumbnail, its name (with its opacity and blend
  mode when not the usual) and solo and mute buttons. Everything in it runs
  registry commands (`select_layer`, `set_layer`, `move_layer` and the
  layer actions), except the opacity slider: while it is dragged it changes
  the layer live (`Session::adjust_layer`, a fourth kind of live edit,
  `LiveKind::Props`), and letting go makes one undo step. Thumbnails are
  remade when the document changes, at most every 0.15 s while it keeps
  changing. Solo and mute change only the view, so they are not undo steps.
  A group's header row (fold arrow, visibility, name and opacity, solo and
  mute) sits above its layers, which are set in under it; dropping a
  dragged layer on a header runs `set_layer` with its `group`. With a group
  chosen, the slider below sets the group's opacity (`set_group`, one step
  on letting go).
- **Tiles in the window** (`window/tiles.rs`): on a tiled document the
  canvas shows lines between tiles and, as an option, each linked slot's
  tile number and orientation ("3 m r90"); the status bar and Info panel
  name the slot under the pointer and its tile. The Tiles section shows
  every tile as a thumbnail (remade only for tiles whose picture changed)
  with Add slot, Add all, Delete tile and the tidy commands. T adds the
  slot under the pointer. The tile stamp (S) shows the chosen tile, turned
  as it will be placed, over the slot under the pointer; Shift+H, Shift+V
  and Shift+R turn the stamp rather than the picture while it is the tool,
  and a drag places every slot passed over as one transaction on release.
  The tile offset tool (O) runs `offset_tile` at each pixel of the drag
  inside a transaction it opens, so the copies follow at once and the drag
  is one undo step. "Keep in tile" sets `in_tile` on the pen, eraser,
  shapes and fill; the edit mode is a `set_tile_mode` command from the
  options bar. The seamless preview draws the canvas texture's slot nine
  times, so it follows drawing live with no work of its own.
- **Symmetry in the window** (`window/symmetry.rs`): the options bar's
  Mirror menu turns each axis on and off, repeats them per tile, puts
  them back in the middle, and arms dragging them on the canvas, snapped to
  pixel edges and middles (and, with a diagonal on, both kinds alike); a
  drag shows the axes moving and runs one `set_symmetry` on release. An
  axis that cannot be turned on where the axes are is greyed out with the
  reason. The axes show as thin magenta lines over the canvas, or over
  every tile.
- **Animation in the window** (`window/animation.rs`): on a tiled
  document the timeline along the bottom switches between frame view and
  sheet view, chooses an animation, adds one (then a drag across slots
  names them, in reading order), renames and deletes it, plays and steps,
  toggles the onion skins, and shows the frames as a strip of thumbnails
  (drawn from the canvas texture's slots, so they follow drawing live):
  click one to go to it, drag one along the strip to run `move_frame`.
  Beside the strip are the frame tools (add at the end, duplicate, insert,
  delete, move) and the current frame's time, the speed and the direction;
  number fields change the document only when let go, so a drag is one
  undo step. Playing steps through the play order by egui's clock and asks
  to be drawn again only when the next frame is due; drawing or stepping
  pauses it. Comma and full stop step frames; Enter plays and pauses
  unless pixels are being moved, when it puts them down. In sheet view
  drawing in a frame makes it current, and the frames are outlined and
  numbered on the canvas. **Frame view** paints only the current frame's
  slot (the canvas painter clipped to it), so coordinates stay the
  document's: presses outside it are ignored and every tool keeps its
  pixels inside it (`in_tile`). Playing paints the playing frame's slot
  of the texture into the current frame's place. Stepping moves the view
  by the distance between the two slots, so the zoom and the frame's place
  on screen stay put. Onion skins show the frames before and after (tinted
  red and blue), one to four each way, farther ones fainter. Over the frame
  (the default, at 35%) each ghost is a small texture made on the CPU when
  the frame, the picture or the onion options change: the ghost frame's
  pixels that differ from the current frame and are not the ghost's own
  commonest colour (its background), so the moving shapes show on an
  opaque sky without washing it (about 1.1 ms for two 256 by 256 ghosts,
  3.8 ms for eight). Under the frame they are drawn straight from the
  canvas texture, showing where the frame is transparent. Exports (sheet, GIF or frames) run `export_sheet`,
  `export_gif` or `export_frames`, and Repeat export repeats whichever
  export was last; the folder, sheet columns and "open the folder
  afterwards" are kept in the window's settings. Copy frame and Paste frame
  run `copy_frame` and `paste_frame`; the copied frame (`FrameClip`) is
  held by the session, not saved.
- **Taking over:** when the person at the window draws or undoes while an agent's
  transaction is open, the window ends that transaction
  (`Session::take_over`) and the agent's next result carries a notice
  saying so (`link::taken_over`).
- **Keys:** `keymap.rs` holds the built-in table (`DEFAULTS`) and the
  keymap in use, which drives what a key does, what tooltips say, and what
  each menu item shows. Shortcuts need their exact modifiers, so Ctrl+Z and
  Ctrl+Shift+Z never clash. The person's own `keys.txt` in the settings folder
  (written with the built-in keys the first time) changes the table: each
  line is `keys = action` or `keys = run command {json}`, so a key can run
  any registry command; an action named there keeps only the keys given
  there. A line that cannot be read is reported (a notice and the Settings
  window) and skipped. Settings has Reload keys.
- **Panels:** the side panel's sections (Agent, Preview, Info, History,
  Layers, Palette, Tiles, Animation, Reference) collapse; which are open, the panel's width, the window's
  size, the tools' options, autosave and grid settings are kept under
  `"window"` in `settings.json` and written when the window closes. The
  history section lists the undo steps and jumps with `undo`/`redo`
  `{steps}`. The Reference section shows the reference's settings, which
  preview live while dragged and become one `set_reference` step on
  release. Notices (what the last command did) show over the bottom of the
  canvas and fade; failures stay longer.
- **The reference picture** is drawn by the window as its own GPU texture
  (nearest-neighbour when enlarged, smoothed when shrunk), under or over the
  canvas texture, so it costs the canvas redraw nothing and may reach past
  the canvas edge. Move reference turns canvas drags into moving it; the
  drag previews live and makes one `set_reference` step on release. The
  picker reads it only when its Reference option is on, and then takes the
  nearest palette colour.
- **Settings** (Ctrl+,; `prefs.rs`, in `settings.json`): autosave, the
  pixel grid; the largest brush the size bar and [ ] give (8 to 64, 32 at
  first); the other mouse button cancelling a stroke or shape while drawing
  (on); palette swatch size (12 to 32 points, 18); tile numbers in
  hexadecimal (off); a double click with the selection tool selecting the
  tile under it (on); and the keymap file. The pen's eraser end is not
  among them: winit 0.30, under egui 0.38, does not report which end of a
  pen touches the screen.
- **Settings and keys as commands:** `settings` reads and `set_settings`
  changes the tool, its options, the colours, what the view shows, the
  dock's open tabs and the Settings window's choices (core `settings`
  module). A session keeps its own copy, so a command file replays the
  same headless. With the window open, `window/settings_sync.rs` keeps the
  front session's copy equal to the window's each frame (about 0.006 ms)
  and takes in what an agent changed (`Session::settings_revision`).
  Neither is an undo step or an unsaved change. `keys` lists the shortcuts
  and `set_key` writes a line into `keys.txt` as if edited by hand; the
  `ochre` program answers them (`keymap::run_command`: `ochre run`,
  `ochre mcp`, and the link, which uses the window's own keymap file and
  tells the window to read it again).
- **Autosave and recovery:** while there are unsaved changes, every few
  minutes (Settings; 0 turns it off) the window copies the document under
  the lock (about 2 ms for 8 layers of 1024 by 1024) and writes the copy to
  `recovery/<process id>.ochre` (`<process id>-<n>.ochre` for later tabs)
  on another thread, never over the document's own file; switching away from an
  unsaved tab writes its copy at once. Saving, or closing normally, removes
  it. A copy whose window no
  longer answers on its agent port was left by a run that stopped; the next
  start offers to restore it (the restored document saves to its old path)
  or discard it.
- **Menus and files:** every menu item is a keymap action; items that change
  the document run registry commands (`new_document`, `open`, `save`,
  `export_png`, `resize_canvas`, `duplicate_document`, the layer commands),
  so the window does nothing an agent cannot. Anything that would lose
  unsaved changes (Close, closing the window) asks first; New and Open add a tab. The
  system's file dialogs open at the end of the frame, over the window;
  tests answer them from a script instead. Recent documents are kept in
  `settings.json` in `%APPDATA%\Ochre` (`$XDG_CONFIG_HOME/ochre` or
  `~/.config/ochre` elsewhere), including files an agent opened or saved.
  The settings folder also holds `keys.txt` and `recovery/`.

## Building

Rust on the GNU toolchain (`stable-x86_64-pc-windows-gnu`). eframe's
Windows crates link system libraries by name (`windows-link`), which needs a
dlltool, and the toolchain's GNU dlltool needs an assembler it does not ship.
One-time setup on a new machine, outside the repository:

1. `rustup component add llvm-tools`
2. Copy `llvm-ar.exe` from
   `~/.rustup/toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/`
   to `~/.cargo/tools/llvm-dlltool.exe` (llvm-ar acts as dlltool when its
   file name says so).
3. In `~/.cargo/config.toml` (write your own home folder in full):

   ```toml
   [target.x86_64-pc-windows-gnu]
   linker = "<home>/.rustup/toolchains/stable-x86_64-pc-windows-gnu/lib/rustlib/x86_64-pc-windows-gnu/bin/rust-lld.exe"
   rustflags = ["-C", "linker-flavor=ld.lld", "-C", "dlltool=<home>/.cargo/tools/llvm-dlltool.exe"]
   ```

   The toolchain's own `rust-lld` links, because GNU ld mislinks LLVM's
   import libraries (the program crashes before `main`).

Without this, `ochre-core` still builds and tests; the `ochre` program does
not.

The release build keeps no debug info, so `ochre-app.exe` stays small
(about 24 MB instead of 92 MB; `ochre.exe`, the console front, is about
1 MB). Panic messages still name their file and line and
backtraces name functions, but backtraces show no line numbers. For those,
build with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` set.

## Installing

`ochre install` ([`src/install.rs`](../crates/ochre/src/install.rs)) installs for the person
signed in, with no administrator rights:

- the two programs, `ochre.ico` and `THIRD-PARTY-NOTICES.txt` into `%LOCALAPPDATA%\Programs\Ochre`; a
  program in use (an agent's `ochre mcp`) is renamed aside as `.exe.old`,
  since Windows lets a running program be renamed but not replaced;
- `Ochre.lnk` in the Start menu, made by Windows' own shortcut maker
  (`WScript.Shell` through PowerShell, paths passed in environment
  variables);
- under `HKEY_CURRENT_USER`, through one `reg import`: `.ochre` as
  `Ochre.Document` (Ochre's icon, opened by `ochre-app.exe "%1"`),
  `Ochre.Image` in PNG's `OpenWithProgids`, `Applications\ochre-app.exe`
  (the name Open with shows), `Software\Ochre\Capabilities` with its entry
  in `RegisteredApplications` (Default apps), and the Installed apps entry
  under `...\CurrentVersion\Uninstall\Ochre`.

`ochre uninstall` deletes all of that, a `.png` or `.ochre` default that
names Ochre, and Explorer's remembered list for `.ochre`. The folder is
removed by a hidden `cmd` that retries once a second for half a minute,
because the uninstaller runs from it. `--quiet` asks nothing (and keeps the
settings unless `--remove-settings`). Both refuse while an Ochre window is
open. The tests install into a temporary folder and a registry key of their
own, `HKEY_CURRENT_USER\Software\OchreTest-...`, and remove it after.

[`scripts/build-setup.ps1`](../scripts/build-setup.ps1) builds the setup
file. It shortens the source paths Rust writes into programs and stops if one
still names a folder of the computer it was built on, and it writes a
SHA-256 checksum beside the setup.

A second Ochre started with a file finds the open window through the link
(`src/link.rs`) and sends it `open_in_window` with the path, then ends; the
window opens it as a tab on its next frame and asks to come forward.

## Notices, pictures and checks

- `THIRD-PARTY-NOTICES.txt` holds the licences of everything built into the
  programs. After changing a dependency, write it again with
  [`scripts/build-notices.ps1`](../scripts/build-notices.ps1); `-Check` only
  compares. A library that ships no licence file needs its text in
  `scripts/notices/`.
- The README's pictures (`docs/images/`) are made by
  [`src/window/pictures.rs`](../crates/ochre/src/window/pictures.rs), which
  runs the real window headless, so no window opens:
  `cargo test -p ochre --bin ochre-app readme_pictures -- --ignored`.
- GitHub runs formatting, clippy, the notices check, the tests and an
  installer build for each push to `main` and each pull request
  ([`checks.yml`](../.github/workflows/checks.yml)).

## Adding a command

1. Add a `CommandSpec` to `COMMANDS` in `command.rs`.
2. Add a `Command` variant, its arm in `Command::parse` and in
   `Command::name`.
3. Execute it in `Session::execute`.
4. Add it to the parse test's sample list (that test fails until you do),
   and test its behaviour in `crates/ochre-core/tests/session.rs`.

## Rules the code keeps

- Pixels are palette indices, and every drawing command checks its colour
  against the palette, so nothing off-palette can be drawn.
- An edit that changes nothing records no undo step.
- `unsafe` is forbidden in every crate (workspace lint).
- Speed is measured with `cargo run --release -p ochre-core --example
  bench`; give the numbers with a change that affects them.
- Tests never touch a window the person running them has open: they use
  their own window file.
- The window is tested headless with `egui_kittest` (tests at the end of
  `window.rs`): the real app, widgets found by their text, clicked and typed
  into, with an agent connected over the real local connection.
