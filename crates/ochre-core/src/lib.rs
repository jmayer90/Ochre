//! Ochre's core: indexed-colour documents, drawing commands, undo with
//! transactions, and the command registry every interface shares.
//!
//! Start with [`Session`]: it holds a [`Document`] and runs [`Command`]s,
//! parsed from JSON by name through the registry in [`command`].

// The registry's test lists a sample of every command in one `json!`.
#![recursion_limit = "256"]

pub mod animation;
pub mod color;
pub mod command;
pub mod document;
mod error;
pub mod file;
mod history;
pub mod palette_file;
pub mod render;
pub mod scene;
pub mod selection;
pub mod session;
pub mod settings;
pub mod shapes;
pub mod symmetry;
pub mod terrain;
pub mod texture;
pub mod tiles;
pub mod transform;
mod zip;

pub use animation::{Animation, Direction, encode_gif};
pub use color::{MAX_COLORS, MAX_GRADIENT_STEPS, Oklab, PRESETS, Palette, Ramp, Rgba, gradient};
pub use command::{COMMANDS, Command, CommandSpec, Effect, Ink, ParamKind, ParamSpec};
pub use document::{
    ANCHORS, Blend, Bounds, Document, Layer, LayerProps, LayerView, MAX_LAYERS,
    MAX_REFERENCE_SCALE, MAX_REFERENCE_SIDE, MAX_SIDE, Reference,
};
pub use error::Error;
pub use history::History;
pub use render::{Image, RenderOptions};
pub use selection::{Clip, Mask};
pub use session::{Change, Clipboards, FrameClip, Outcome, Session};
pub use shapes::TipShape;
pub use symmetry::{Mirror, Symmetry};
pub use texture::{Dither, Pattern, Texture};
pub use tiles::{Grid, MAX_TILES, Orient, RandomMix, Rng, Tile, TileMix, TileMode, TileRef};
pub use transform::FreeTransform;
