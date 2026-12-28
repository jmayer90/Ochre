//! A mock scene at the game's zoom under the project's lighting:
//! what `view_scene` shows an agent.
//!
//! The lighting is a project setting, not part of each call: a small file,
//! `ochre-scene.json`, in the document's folder or any folder above it. It
//! names the game's zoom, how much of the map one screen shows, the colour
//! behind transparent pixels, and each lighting condition (day, night...):
//! a tint mixed over everything, colour swaps, and colours that are lights,
//! which keep their colour and glow on what is round them. Without a file,
//! placeholder values stand in, and the summary says so.
//!
//! The file, with every field optional:
//!
//! ```json
//! {
//!   "zoom": 4,
//!   "screen": [480, 270],
//!   "background": "#000000",
//!   "default": "day",
//!   "conditions": {
//!     "day": {},
//!     "night": {
//!       "tint": "#2a2f6e", "amount": 0.65,
//!       "swap": {"#e8c170": "#a08040"},
//!       "lights": ["#ffd27a"], "glow_radius": 6, "glow_strength": 0.8
//!     }
//!   }
//! }
//! ```

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::color::Rgba;
use crate::error::Error;
use crate::render::Image;

/// The project setting's file name.
pub const SCENE_FILE: &str = "ochre-scene.json";
/// How far up from the document's folder the file is looked for.
const SEARCH_UP: usize = 6;
/// The largest zoom, and the largest picture side, a scene view gives.
pub const MAX_SCENE_ZOOM: u32 = 16;
pub const MAX_SCENE_SIDE: u32 = 4096;
const MAX_GLOW_RADIUS: u32 = 64;

/// One lighting condition.
#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub name: String,
    /// Multiplied over every colour, mixed in by `amount` (0 to 1).
    pub tint: Rgba,
    pub amount: f32,
    /// Colours shown as others under this light, before tinting.
    pub swap: Vec<(Rgba, Rgba)>,
    /// Colours that are lights: they keep their colour, untinted, and glow
    /// on what lies within `glow_radius` pixels, by `glow_strength`.
    pub lights: Vec<Rgba>,
    pub glow_radius: u32,
    pub glow_strength: f32,
}

impl Condition {
    fn plain(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            tint: Rgba::new(255, 255, 255, 255),
            amount: 0.0,
            swap: Vec::new(),
            lights: Vec::new(),
            glow_radius: 6,
            glow_strength: 0.8,
        }
    }
}

/// The project's scene settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// Screen pixels per game pixel.
    pub zoom: u32,
    /// How many game pixels one screen shows, across and down.
    pub screen: (u32, u32),
    pub background: Rgba,
    pub conditions: Vec<Condition>,
    /// The condition used when a call names none.
    pub default: String,
    /// The file these came from; `None` for the placeholders.
    pub source: Option<PathBuf>,
}

impl Scene {
    /// Stand-ins until the project sets its own: zoom 4 on a 480 by 270
    /// screen (1920 by 1080), day as drawn, dusk warm, and night a cool
    /// indigo with no lights named.
    pub fn placeholder() -> Self {
        let mut dusk = Condition::plain("dusk");
        dusk.tint = Rgba::new(255, 178, 122, 255);
        dusk.amount = 0.35;
        let mut night = Condition::plain("night");
        night.tint = Rgba::new(42, 47, 110, 255);
        night.amount = 0.65;
        Self {
            zoom: 4,
            screen: (480, 270),
            background: Rgba::new(0, 0, 0, 255),
            conditions: vec![Condition::plain("day"), dusk, night],
            default: "day".to_owned(),
            source: None,
        }
    }

    /// The project's file in `folder` or the nearest folder above it; the
    /// placeholders if there is none. A file that cannot be read is an
    /// error, so a mistake in it is never silently ignored.
    pub fn find(folder: &Path) -> Result<Self, Error> {
        for dir in folder.ancestors().take(SEARCH_UP) {
            let file = dir.join(SCENE_FILE);
            if file.is_file() {
                let text = std::fs::read_to_string(&file).map_err(|e| {
                    Error::invalid(format!("could not read {}: {e}", file.display()))
                })?;
                return Self::parse(text.trim_start_matches('\u{feff}'), Some(file));
            }
        }
        Ok(Self::placeholder())
    }

    /// Reads the file's text; anything missing keeps its placeholder.
    pub fn parse(text: &str, source: Option<PathBuf>) -> Result<Self, Error> {
        let name = source
            .as_ref()
            .map_or_else(|| SCENE_FILE.to_owned(), |p| p.display().to_string());
        let bad = |what: String| Error::invalid(format!("{name}: {what}"));
        let v: Value =
            serde_json::from_str(text).map_err(|e| bad(format!("not valid JSON: {e}")))?;
        let mut scene = Self::placeholder();
        scene.source = source.clone();
        if let Some(z) = v.get("zoom") {
            scene.zoom = z
                .as_u64()
                .filter(|z| (1..=MAX_SCENE_ZOOM as u64).contains(z))
                .ok_or_else(|| bad(format!("\"zoom\" must be 1 to {MAX_SCENE_ZOOM}")))?
                as u32;
        }
        if let Some(s) = v.get("screen") {
            let pair = s.as_array().and_then(|a| match a.as_slice() {
                [w, h] => Some((w.as_u64()?, h.as_u64()?)),
                _ => None,
            });
            scene.screen = pair
                .filter(|&(w, h)| (1..=4096).contains(&w) && (1..=4096).contains(&h))
                .map(|(w, h)| (w as u32, h as u32))
                .ok_or_else(|| bad("\"screen\" must be [width, height] in game pixels".into()))?;
        }
        let hex = |v: &Value, what: &str| -> Result<Rgba, Error> {
            v.as_str()
                .ok_or_else(|| bad(format!("{what} must be a colour such as \"#2a2f6e\"")))
                .and_then(|s| Rgba::parse_hex(s).map_err(|e| bad(format!("{what}: {e}"))))
        };
        if let Some(b) = v.get("background") {
            scene.background = hex(b, "\"background\"")?;
        }
        if let Some(c) = v.get("conditions") {
            let map = c.as_object().ok_or_else(|| {
                bad("\"conditions\" must be an object of named conditions".into())
            })?;
            if map.is_empty() {
                return Err(bad("\"conditions\" names none".into()));
            }
            scene.conditions = Vec::new();
            for (cname, c) in map {
                let mut cond = Condition::plain(cname);
                let at = |field: &str| format!("conditions.{cname}.{field}");
                if let Some(t) = c.get("tint") {
                    cond.tint = hex(t, &at("tint"))?;
                    cond.amount = 0.5;
                }
                if let Some(a) = c.get("amount") {
                    cond.amount = a
                        .as_f64()
                        .filter(|a| (0.0..=1.0).contains(a))
                        .ok_or_else(|| bad(format!("{} must be 0 to 1", at("amount"))))?
                        as f32;
                }
                if let Some(s) = c.get("swap") {
                    let pairs = s.as_object().ok_or_else(|| {
                        bad(format!("{} must map colours to colours", at("swap")))
                    })?;
                    for (from, to) in pairs {
                        let from = Rgba::parse_hex(from)
                            .map_err(|e| bad(format!("{}: {e}", at("swap"))))?;
                        cond.swap.push((from, hex(to, &at("swap"))?));
                    }
                }
                if let Some(l) = c.get("lights") {
                    let list = l.as_array().ok_or_else(|| {
                        bad(format!("{} must be a list of colours", at("lights")))
                    })?;
                    for c in list {
                        cond.lights.push(hex(c, &at("lights"))?);
                    }
                }
                if let Some(r) = c.get("glow_radius") {
                    cond.glow_radius = r
                        .as_u64()
                        .filter(|&r| r <= MAX_GLOW_RADIUS as u64)
                        .ok_or_else(|| {
                            bad(format!(
                                "{} must be 0 to {MAX_GLOW_RADIUS}",
                                at("glow_radius")
                            ))
                        })? as u32;
                }
                if let Some(g) = c.get("glow_strength") {
                    cond.glow_strength = g
                        .as_f64()
                        .filter(|g| (0.0..=4.0).contains(g))
                        .ok_or_else(|| bad(format!("{} must be 0 to 4", at("glow_strength"))))?
                        as f32;
                }
                scene.conditions.push(cond);
            }
            scene.default = scene.conditions[0].name.clone();
        }
        if let Some(d) = v.get("default") {
            let d = d
                .as_str()
                .ok_or_else(|| bad("\"default\" must name a condition".into()))?;
            if scene.condition(d).is_none() {
                return Err(bad(format!(
                    "\"default\" is \"{d}\", which is not among the conditions ({})",
                    scene.names()
                )));
            }
            scene.default = d.to_owned();
        }
        Ok(scene)
    }

    pub fn condition(&self, name: &str) -> Option<&Condition> {
        self.conditions.iter().find(|c| c.name == name)
    }

    /// The conditions' names, joined for messages.
    pub fn names(&self) -> String {
        self.conditions
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// `image` (one pixel per game pixel, unmultiplied RGBA) over the
/// background, lit by `cond`.
pub fn light(image: &Image, background: Rgba, cond: &Condition) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let n = w * h;
    let bg = [background.r, background.g, background.b].map(|c| c as f32 / 255.0);
    // Over the background, then swapped; and which pixels are lights.
    let mut rgb = vec![[0f32; 3]; n];
    let mut is_light = vec![false; n];
    for (i, px) in image.rgba.as_chunks::<4>().0.iter().enumerate() {
        let a = px[3] as f32 / 255.0;
        let mut c = [0f32; 3];
        for k in 0..3 {
            c[k] = px[k] as f32 / 255.0 * a + bg[k] * (1.0 - a);
        }
        let as_rgba = Rgba::new(
            (c[0] * 255.0).round() as u8,
            (c[1] * 255.0).round() as u8,
            (c[2] * 255.0).round() as u8,
            255,
        );
        let swapped = cond
            .swap
            .iter()
            .find(|(from, _)| from.r == as_rgba.r && from.g == as_rgba.g && from.b == as_rgba.b)
            .map(|(_, to)| *to);
        if let Some(to) = swapped {
            c = [to.r, to.g, to.b].map(|v| v as f32 / 255.0);
        }
        let shown = swapped.unwrap_or(as_rgba);
        is_light[i] = px[3] > 0
            && cond
                .lights
                .iter()
                .any(|l| l.r == shown.r && l.g == shown.g && l.b == shown.b);
        rgb[i] = c;
    }
    // The glow: round each light pixel, its colour falling off softly
    // with distance; where lights overlap, the strongest shows.
    let glow =
        (!cond.lights.is_empty() && cond.glow_radius > 0 && cond.glow_strength > 0.0).then(|| {
            let mut strength = vec![0f32; n];
            let mut colour = vec![[0f32; 3]; n];
            let r = cond.glow_radius as i64;
            let reach = (r + 1) as f32;
            for (i, _) in is_light.iter().enumerate().filter(|(_, l)| **l) {
                let (lx, ly) = ((i % w) as i64, (i / w) as i64);
                for y in (ly - r).max(0)..=(ly + r).min(h as i64 - 1) {
                    for x in (lx - r).max(0)..=(lx + r).min(w as i64 - 1) {
                        let d = (((x - lx).pow(2) + (y - ly).pow(2)) as f32).sqrt();
                        if d > r as f32 {
                            continue;
                        }
                        let f = (1.0 - d / reach).powi(2) * cond.glow_strength;
                        let at = y as usize * w + x as usize;
                        if f > strength[at] {
                            strength[at] = f;
                            colour[at] = rgb[i];
                        }
                    }
                }
            }
            (strength, colour)
        });
    let tint = [cond.tint.r, cond.tint.g, cond.tint.b].map(|c| c as f32 / 255.0);
    let mut out = Vec::with_capacity(n * 4);
    for i in 0..n {
        let mut c = rgb[i];
        if !is_light[i] {
            for k in 0..3 {
                c[k] *= 1.0 - cond.amount + cond.amount * tint[k];
            }
            if let Some((strength, colour)) = &glow
                && strength[i] > 0.0
            {
                let s = strength[i].min(1.0);
                for k in 0..3 {
                    // Screen: light adds, never darkens.
                    c[k] = 1.0 - (1.0 - c[k]) * (1.0 - colour[i][k] * s);
                }
            }
        }
        out.extend(c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        out.push(255);
    }
    Image {
        width: image.width,
        height: image.height,
        rgba: out,
    }
}

/// `image` made `zoom` times larger, each pixel a square.
pub fn upscale(image: &Image, zoom: u32) -> Image {
    if zoom <= 1 {
        return image.clone();
    }
    let (w, z) = (image.width as usize, zoom as usize);
    let mut rgba = Vec::with_capacity(image.rgba.len() * z * z);
    for row in image.rgba.chunks_exact(w * 4) {
        let mut line = Vec::with_capacity(w * 4 * z);
        for px in row.as_chunks::<4>().0 {
            for _ in 0..z {
                line.extend_from_slice(px);
            }
        }
        for _ in 0..z {
            rgba.extend_from_slice(&line);
        }
    }
    Image {
        width: image.width * zoom,
        height: image.height * zoom,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(rgba: [u8; 4]) -> Image {
        Image {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
        }
    }

    #[test]
    fn night_tints_everything_but_the_lights_which_glow() {
        let night = Scene::placeholder().condition("night").unwrap().clone();
        let lit = light(&one([200, 200, 200, 255]), Rgba::new(0, 0, 0, 255), &night);
        // 200 * (1 - 0.65 + 0.65 * 42/255) and so on: darker and bluer.
        assert!(
            lit.rgba[0] < 100 && lit.rgba[2] > lit.rgba[0],
            "{:?}",
            lit.rgba
        );

        // A lamp in the middle of a dark row lights its neighbours warmly.
        let mut cond = night.clone();
        cond.lights = vec![Rgba::new(255, 210, 120, 255)];
        cond.glow_radius = 4;
        let row: Vec<u8> = (0..9)
            .flat_map(|i| {
                if i == 4 {
                    [255, 210, 120, 255]
                } else {
                    [60, 60, 60, 255]
                }
            })
            .collect();
        let image = Image {
            width: 9,
            height: 1,
            rgba: row,
        };
        let lit = light(&image, Rgba::new(0, 0, 0, 255), &cond);
        let px = |i: usize| &lit.rgba[i * 4..i * 4 + 3];
        assert_eq!(px(4), &[255, 210, 120], "the lamp keeps its colour");
        assert!(
            px(3)[0] > px(1)[0],
            "nearer is brighter: {:?} {:?}",
            px(3),
            px(1)
        );
        let dark = light(&image, Rgba::new(0, 0, 0, 255), &night);
        assert!(
            px(3)[0] > dark.rgba[3 * 4],
            "the glow lights the wall beside it"
        );
    }

    #[test]
    fn day_is_as_drawn_over_the_background_and_swaps_apply() {
        let scene = Scene::placeholder();
        let day = scene.condition("day").unwrap();
        let lit = light(&one([10, 20, 30, 255]), scene.background, day);
        assert_eq!(lit.rgba, vec![10, 20, 30, 255]);
        let lit = light(&one([0, 0, 0, 0]), Rgba::new(5, 6, 7, 255), day);
        assert_eq!(
            lit.rgba,
            vec![5, 6, 7, 255],
            "transparent shows the background"
        );
        let mut swapped = day.clone();
        swapped.swap = vec![(Rgba::new(10, 20, 30, 255), Rgba::new(1, 2, 3, 255))];
        assert_eq!(
            light(&one([10, 20, 30, 255]), scene.background, &swapped).rgba,
            vec![1, 2, 3, 255]
        );
        assert_eq!(upscale(&one([1, 2, 3, 4]), 2).rgba, [1, 2, 3, 4].repeat(4));
    }

    #[test]
    fn the_project_file_is_read_and_its_mistakes_are_named() {
        let scene = Scene::parse(
            r##"{"zoom": 3, "screen": [320, 180], "default": "night",
                "conditions": {"day": {}, "night": {"tint": "#202040", "lights": ["#ffcc66"]}}}"##,
            None,
        )
        .unwrap();
        assert_eq!((scene.zoom, scene.screen), (3, (320, 180)));
        assert_eq!(scene.default, "night");
        assert_eq!(scene.names(), "day, night");
        let night = scene.condition("night").unwrap();
        assert_eq!(night.amount, 0.5, "a tint alone mixes in halfway");
        assert_eq!(night.lights.len(), 1);
        for (text, says) in [
            ("{\"zoom\": 0}", "\"zoom\" must be 1 to 16"),
            ("{\"default\": \"noon\"}", "not among the conditions"),
            (
                "{\"conditions\": {\"x\": {\"amount\": 2}}}",
                "conditions.x.amount",
            ),
            (
                "{\"conditions\": {\"x\": {\"tint\": \"blue\"}}}",
                "conditions.x.tint",
            ),
            ("not json", "not valid JSON"),
        ] {
            let e = Scene::parse(text, None).unwrap_err().to_string();
            assert!(e.contains(says), "{text}: {e}");
        }
    }
}
