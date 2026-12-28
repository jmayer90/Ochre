# The .ochre File Format

This document owns the layout of an `.ochre` file. Why it is a zip of JSON
and indexed PNGs is [ADR-0002](decisions/ADR-0002-document-file-format.md);
the code is `crates/ochre-core/src/file.rs` and `zip.rs`.

## The container

An `.ochre` file is an ordinary zip archive. Rename it to `.zip`, or open it
with any unzip tool, and the pictures open in any image viewer and the
description in any text editor.

| Entry | What it holds |
| --- | --- |
| `document.json` | The description, below. Always present. |
| `layers/<n>.png` | One picture per layer, as named by the layer's `image` field. Ochre writes `layers/0.png` for the bottom layer, `layers/1.png` above it, and so on. |
| `preview.png` | The visible layers flattened into one picture, for file browsers and quick looks. Ochre never reads it. |
| `tileset.png` | The tileset, on a tiled document with any tiles: an indexed PNG like the layers, the tiles in rows of up to 16, left to right, as named by `tiles.image`. Optional. |
| `reference.png` | The reference picture, if the document has one: an ordinary RGBA PNG in full colour, as named by `reference.image`. Optional. |

Ochre writes entries uncompressed (the PNGs are compressed already), with
UTF-8 names and a fixed date of 1 January 1980, so the same document always
produces the same bytes. It reads stored and deflated entries, so a file
re-zipped by another tool still opens. Every entry's checksum is checked on
reading.

## document.json

Format version 2 (written as 1 when the document has no layer groups, so
older Ochre still reads it). An example:

```json
{
  "current_layer": 1,
  "format": "ochre",
  "height": 16,
  "layers": [
    { "blend": "normal", "image": "layers/0.png", "name": "Glow", "opacity": 255, "visible": true },
    { "blend": "multiply", "image": "layers/1.png", "name": "Metal", "opacity": 255, "visible": true }
  ],
  "palette": ["#00000000", "#1e1a24", "#3d3542"],
  "ramps": [[1, 2]],
  "version": 1,
  "width": 16
}
```

Keys are written in alphabetical order. Readers must ignore keys they do not
know; later versions add keys rather than change these.

| Field | Type | Meaning |
| --- | --- | --- |
| `format` | text | Always `"ochre"`. A file without it is not an Ochre document. |
| `version` | whole number | The format version: `2` when the document has layer groups, else `1`. Ochre refuses a file with a higher version than it knows, saying it was made by a newer Ochre. |
| `width`, `height` | whole numbers, 1 to 4096 | The canvas size in pixels. Every layer picture has this size. |
| `palette` | list of 1 to 256 colours | Colour `i` of the document is entry `i`. Each is `#rrggbb` (opaque) or `#rrggbbaa`. This list, not the PNGs' own palettes, is what Ochre uses. |
| `ramps` | list of `[start, end]` pairs | Runs of palette colours marked as ramps, dark to light, for the shading pen: colours `start` to `end` inclusive, `start` below `end`. Optional; none if missing. A ramp past the palette's end, backwards, or overlapping an earlier one is left out rather than refused. |
| `layers` | list of 1 to 256 layers | Bottom first. |
| `layers[].name` | text | The layer's name. Optional; `"Layer"` if missing. |
| `layers[].visible` | true or false | Whether it shows. Optional; `true` if missing. |
| `layers[].opacity` | whole number, 0 to 255 | 255 is opaque. Optional; `255` if missing. |
| `layers[].blend` | text | How the layer mixes with what is below it: `normal`, `multiply`, `screen`, `add`, `darken`, `lighten` or `difference`. Optional; a missing or unknown value reads as `normal`. |
| `layers[].image` | text | The zip entry holding the layer's pixels. |
| `layers[].group` | whole number | The group the layer belongs to, counted from 0 in `groups`. Optional; in no group if missing. A number past the groups reads as none. A group's layers sit together in the stack. |
| `groups` | list | Layer groups, one level deep, in the order they were made. Optional; none if missing. Written only when there are groups, which makes the file version 2. |
| `groups[].name` | text | The group's name. |
| `groups[].visible` | true or false | Whether its layers show. Optional; `true` if missing. |
| `groups[].opacity` | whole number, 0 to 255 | Multiplies each of its layers' own opacity. Optional; `255` if missing. |
| `groups[].open` | true or false | Whether the layers panel shows its layers unfolded. Optional; `true` if missing. |
| `layers[].slots` | list of whole numbers | On a tiled document, each slot's link to a tile, along rows from the top left: `-1` for free pixels, otherwise the tile's number times 8 plus its orientation (below). Optional; all free if missing. A link to a tile that does not exist, or in an orientation the tiles cannot take, reads as free. |
| `current_layer` | whole number | The layer drawing acts on, counted from 0 at the bottom. Optional; `0` if missing. |
| `tiles` | object | The tile grid, on a tiled document. Optional; a plain image if missing. |
| `tiles.tile_width`, `tiles.tile_height` | whole numbers, 1 to 512 | The tile size. The canvas is a whole number of tiles; a file where it is not is unreadable. |
| `tiles.count` | whole number, 0 to 4096 | How many tiles the tileset has. |
| `tiles.image`, `tiles.columns` | text, whole number | The zip entry holding the tileset and how many tiles each of its rows holds. Present when `count` is above 0. |
| `reference` | object | A picture to trace or compare against, shown with the drawing but never part of it: not in the layers, the preview or any export. Optional; none if missing. |
| `reference.image` | text | The zip entry holding it, a PNG of up to 8192 pixels a side. Ochre writes `reference.png`. A missing or unreadable entry makes the file unreadable. |
| `reference.x`, `reference.y` | whole numbers | Where its top-left corner sits, in canvas pixels; may be negative or past the canvas. Optional; `0` if missing. |
| `reference.scale` | whole number, 1 to 6400 | Its size in percent: 100 is one of its pixels per canvas pixel. Optional; `100` if missing; out-of-range values are clamped. |
| `reference.opacity` | whole number, 0 to 255 | How solid it is drawn. Optional; `128` if missing. |
| `reference.above` | true or false | Shown over the drawing rather than under it. Optional; `false` if missing. |
| `reference.visible` | true or false | Whether it shows. Optional; `true` if missing. |
| `symmetry` | object | The mirror axes drawing follows. Optional; written only when something is set, and no axes if missing. Nothing in it is damage: odd values are left out. |
| `symmetry.left_right`, `symmetry.top_bottom`, `symmetry.diagonal`, `symmetry.antidiagonal` | true or false | Which axes are on: vertical, horizontal, down to the right, up to the right. Optional; `false` if missing. |
| `symmetry.x`, `symmetry.y` | numbers in steps of 0.5 | Where the axes cross, in pixels from the top-left of the canvas (or of each tile): a whole number is a pixel edge, a half a pixel's middle. Optional, both or neither; the middle if missing, or if they do not fit the canvas. |
| `symmetry.per_tile` | true or false | The axes repeat in every tile. Optional; `false` if missing. |
| `animations` | list | On a tiled document, named runs of slots played as frames, in the order they were made. Optional; none if missing. Nothing in it is damage: an animation with odd values, a repeated name, or slots past the canvas is left out. |
| `animations[].name` | text, 1 to 64 characters | Unique in the document. |
| `animations[].column`, `animations[].row` | whole numbers | The slot of the first frame. Later frames are the slots after it, left to right and on along the next row. |
| `animations[].times` | list of whole numbers, 1 to 60000 | Each frame's time in milliseconds; as many as there are frames, at least one. |
| `animations[].speed` | whole number, 1 to 1000 | Playing speed in percent: 200 shows each frame for half its time. Optional; `100` if missing. |
| `animations[].direction` | text | `forward`, `reverse` or `ping_pong` (forward, then back without showing the end frames twice). Optional; `forward` if missing. |
| `terrains` | list | On a tiled document, terrain sets (Tiled's Wang sets), in the order they were made. Optional; none if missing. Nothing in it is damage: a set with a bad or repeated name or an unknown kind is left out, and so is a tile entry naming a tile the tileset lacks or a terrain the set lacks. |
| `terrains[].name` | text, 1 to 64 characters, no commas | Unique in the document. |
| `terrains[].kind` | text | `corner` (terrain at the corners only, painted where slots meet), `edge` (edges only) or `mixed` (both, and the centre). |
| `terrains[].terrains` | list of 1 to 16 texts | The terrains' names, each 1 to 64 characters without commas; the first is terrain 1. |
| `terrains[].tiles` | list | The tiles in the set. |
| `terrains[].tiles[].tile` | whole number | The tile's number in the tileset. |
| `terrains[].tiles[].wang` | list of 9 whole numbers | The terrain number (0 for none) at the top, top right, right, bottom right, bottom, bottom left, left and top left of the tile, as Tiled orders them, then its centre (the slot's own terrain, which Tiled has no place for). Places the kind does not use are 0. |
| `tile_mix` | object | On a tiled document, the random stamp's mix. Optional; none if missing. A mix whose tiles do not parse or name tiles the tileset lacks is left out, not called damage. |
| `tile_mix.tiles` | text | Tiles and weights, such as `"0:3, 1, 5:2"` (a weight is 1 if not given, at most 1000). |
| `tile_mix.turn` | true or false | Each tile is turned at random. False if missing. |
| `tile_mix.mirror` | true or false | Each tile is mirrored at random. False if missing. |

## Layer pictures

Each layer is a PNG with 8-bit indexed colour (PNG colour type 3), exactly
`width` by `height`. Each pixel's value is the document's palette index.
Ochre also writes the palette into the PNG (its `PLTE` and `tRNS` chunks), so
an image viewer shows the layer in its real colours, transparency included.
A layer picture of another size or kind, or one using an index past the
palette, makes the file unreadable, with a message saying which layer and
why.

## Tiles

A tiled document's canvas is a grid of slots, one tile each, numbered
along rows from the top left. On each layer a slot is either free pixels or
linked to a tile of the tileset, which all layers share. The layer pictures
always hold every pixel, linked slots included, so a program that ignores
`tiles` and `slots` still sees the whole picture.

A link's orientation is a number from 0 to 7: the number of clockwise
quarter turns (0 to 3), plus 4 when the tile is mirrored left to right
before turning. Tiles that are not square take only 0, 2, 4 and 6.

When Ochre opens a file, a linked slot whose pixels do not show its tile
(its layer picture was changed by another program) is read as free pixels:
the pixels count, not the link.

## The preview

`preview.png` is the visible layers flattened, with each layer's opacity
and blend mode (and its group's visibility and opacity), at one screen
pixel per canvas pixel. Solo and mute (of layers and of groups) are
settings of the open window, not of the file: they are never saved and do
not change the preview. When the flattened picture is still made only of
palette colours (every visible layer fully opaque and blending normally,
every colour solid or fully transparent), it is an indexed PNG like the layers, which is
much smaller and faster to write; otherwise it is an RGBA PNG.

## Changing the format

- Adding a key that older Ochre can safely ignore keeps version 1.
- Anything an older Ochre would misread (a new meaning for an existing key,
  a new kind of layer it would draw wrongly) raises `version`, and is
  recorded here.
- Version 2 (layer groups): an Ochre that ignored `group` would
  show a hidden group's layers. Ochre writes 2 only when there are groups.
