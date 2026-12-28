# Roadmap

Ochre was built in this order, each part usable on its own. What each feature
must do is in the [requirements](requirements.md).

| Part | What it brought |
| --- | --- |
| **Headless core and MCP** | The core library (indexed colour on a locked palette, drawing commands, undo with transactions, one command registry), a runner for command files, the MCP server whose tools draw and return pictures, layers and the `.ochre` file. |
| **The window** | A window that shows the open document and updates live as an agent draws. |
| **Drawing by hand** | Pen, eraser, shapes, fill, picker, selection and move; palette and layer panels; shortcuts; named undo. |
| **Tiles, animation and symmetry** | Tiles in eight orientations that update everywhere, frames with onion skins and playback, sprite sheets, symmetry drawing. |
| **Imports and terrain** | Pictures and mock-ups split into unique tiles with flip-aware matching; terrain sets; weighted random painting; Tiled export; the mock scene view. |
| **Everyday use** | A dark theme; every panel in view and the timeline along the bottom; frame-by-frame animation on the canvas; free transform, tile resizing that keeps tiles, texture brushes, layer groups, document tabs; settings as commands; a Windows installer. |

All of it is built. Known gaps:

- Unlinking tiles, the mock scene view and changing keys are commands only:
  the window has no button for them (keys can also be changed in a file).
- Ochre is built and tested on Windows only.
- The installer is not signed.
