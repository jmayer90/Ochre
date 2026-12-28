# ADR-0002: A document is one file: a zip of JSON and indexed images

**Status:** Accepted, 2026-12-05. Whether the zip is read and written by the `zip` crate or by our own
code is part of [ADR-0003](ADR-0003-dependencies-for-core-and-mcp.md).

## Context

What we want from the file: fast and efficient first, open and portable where
that costs nothing, one file per document, and no feature held back for the
sake of openness. It need not follow any existing format.

A document holds much more than pictures:
- layers with opacity, blend mode and visibility;
- a tileset, and a canvas of slots that are either free pixels or references
  to tiles in one of eight orientations;
- animations with frame times, speed and playback direction;
- the palette with its ramps;
- symmetry axes, and the editor's view state.

Openness and features are not in tension. A JSON description can say
anything Ochre can do, and Ochre always reads all of it. "Open" only means
that other programs can see inside: unzip the file and the pictures open in
any image viewer and the description in any text editor. What other programs
cannot do is understand the parts only Ochre knows (tile references, ramps);
for them, Ochre exports plain PNG, GIF and Tiled files.

## How other editors do it

| Editor | Document file | Notes |
| --- | --- | --- |
| Aseprite, LibreSprite | `.aseprite`: one binary file, made of chunks for layers, cels, tags, palette, tilesets | The specification is published, but only code written for it can read it. Fast and compact. |
| Krita | `.kra`: a zip holding an XML layer stack, one image per layer, and a preview | One file; unzip to see inside. |
| OpenRaster | `.ora`: a zip of an XML stack and PNG layers | An open standard for exchanging layered images; GIMP, Krita and MyPaint read it. |
| Pixelorama | `.pxo`: a zip holding a JSON description and each cel's image data | *From memory, to confirm.* |
| Piskel | `.piskel`: one JSON file with layers stored as embedded PNG text (base64) | Simple, but embedded images make files larger and slower. |
| PyxelEdit | `.pyxel`: reported to be a zip of a JSON description and PNG images | *Commonly reported; we did not open one (clean room).* |
| Tiled | `.tmx` (XML) or `.tmj` (JSON) maps and `.tsx` tilesets, separate PNG images | Text files; easy to compare in Git. |

The common answer for a single, open, layered file is a zip with a
description and images inside. Microsoft Word and LibreOffice documents work
the same way.

## Options

1. **A folder per document** (JSON plus PNGs). Most open, and Git shows
   readable changes, but it is not a single file.
2. **A single JSON file with embedded images** (Piskel's way). One file, but
   base64 images are a third larger and slower to read.
3. **Our own binary format** (Aseprite's way). One file and the fastest, but
   nothing can look inside without our code, and we must write and maintain a
   specification.
4. **A zip of JSON and indexed images** (Krita's and OpenRaster's way). One
   file; any unzip tool shows the description and the pictures; fast for art
   this small.

## Decision

Option 4: an `.ochre` file is a zip holding:
- `document.json`: the description (layers, tiles, slots and orientations,
  animations, palette and ramps, symmetry, view state), with a format version
  number;
- the pixel data as indexed PNGs, one per layer and tileset;
- `preview.png`, a flattened picture for file browsers and quick looks.

Speed:
- Our art is tiny (a 16 px tileset is a few kilobytes), so opening means
  reading a handful of small entries and should take milliseconds.
- The editor works in memory and writes the file in the background. Saving
  never pauses a stroke.
- The benchmark measures open and save times on a large document. If PNG encoding is
  ever the slow part, the pixel entries can switch to raw compressed indexed
  bytes inside the same zip without changing anything else.

The format is documented in [the file format](../file-format.md), with the
JSON described field by field.

## Consequences

- One file per document. Copying, sending and backing
  up are simple.
- Git stores `.ochre` files as binary, so a change shows as "file changed",
  not as readable lines. The game itself loads Ochre's exports (PNG sheets,
  Tiled files), which stay readable. If readable history of documents
  matters later, Ochre can write a text summary alongside, or offer the
  folder form as an export.
- Adds a zip dependency (the `zip` crate, MIT; named before it is added).
- A format version number from day one lets later versions add fields without
  breaking older files.
