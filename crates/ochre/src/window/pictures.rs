//! The README's pictures of the window, made without opening
//! one: the real window app runs headless, as in the tests, and what it
//! would paint is drawn into a PNG here. Run it after the window's look
//! changes, from the repository root:
//!
//! ```text
//! cargo test --release -p ochre --bin ochre-app readme_pictures -- --ignored
//! ```

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use eframe::egui::epaint::{ImageData, Primitive, Vertex};
use eframe::egui::{
    Color32, ColorImage, Pos2, Rect, TextureFilter, TextureId, TextureOptions, TextureWrapMode,
    TexturesDelta, vec2,
};
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, TestRenderer};
use ochre_core::Session;
use serde_json::Value;

use super::App;
use crate::link::{self, Dirty, Shared};

/// Picture pixels to a point: 2, so text stays sharp on dense screens.
const DENSITY: f32 = 2.0;

type Textures = Rc<RefCell<HashMap<TextureId, (ColorImage, TextureOptions)>>>;

/// Keeps the textures the window uploads.
struct Keeper {
    textures: Textures,
    /// Freed in the last frame, which still shows them.
    freed: Vec<TextureId>,
}

impl TestRenderer for Keeper {
    fn handle_delta(&mut self, delta: &mut TexturesDelta) {
        let mut textures = self.textures.borrow_mut();
        for id in self.freed.drain(..) {
            textures.remove(&id);
        }
        let mut delta = std::mem::take(delta);
        for (id, images) in delta.set.drain() {
            for change in images {
                let ImageData::Color(image) = change.image;
                match change.pos {
                    None => {
                        textures.insert(id, ((*image).clone(), change.options));
                    }
                    Some([left, top]) => {
                        let (whole, _) = textures.get_mut(&id).unwrap();
                        let [width, height] = image.resolution();
                        for y in 0..height {
                            for x in 0..width {
                                whole[(left + x, top + y)] = image[(x, y)];
                            }
                        }
                    }
                }
            }
        }
        self.freed.extend(delta.free.drain());
    }
}

/// A texture's colour at `uv`, as the graphics card would look it up.
fn sample((image, options): &(ColorImage, TextureOptions), uv: Pos2) -> [f32; 4] {
    let [width, height] = image.resolution();
    let texel = |x: f32, y: f32| {
        let wrap = |v: f32, size: usize| match options.wrap_mode {
            TextureWrapMode::Repeat => (v as i64).rem_euclid(size as i64) as usize,
            _ => (v.max(0.0) as usize).min(size - 1),
        };
        image[(wrap(x, width), wrap(y, height))]
            .to_array()
            .map(f32::from)
    };
    let (x, y) = (uv.x * width as f32, uv.y * height as f32);
    if options.magnification == TextureFilter::Nearest {
        return texel(x.floor(), y.floor());
    }
    let (x, y) = (x - 0.5, y - 0.5);
    let (left, top) = (x.floor(), y.floor());
    let mix = |a: [f32; 4], b: [f32; 4], t: f32| std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
    mix(
        mix(texel(left, top), texel(left + 1.0, top), x - left),
        mix(
            texel(left, top + 1.0),
            texel(left + 1.0, top + 1.0),
            x - left,
        ),
        y - top,
    )
}

/// The picture being drawn: premultiplied colours, 0 to 255.
struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<[f32; 4]>,
}

impl Picture {
    /// Blends one triangle in, inside `clip` (in picture pixels).
    fn triangle(
        &mut self,
        clip: Rect,
        corners: [Vertex; 3],
        texture: &(ColorImage, TextureOptions),
    ) {
        let [a, mut b, mut c] = corners.map(|v| Vertex {
            pos: (v.pos.to_vec2() * DENSITY).to_pos2(),
            ..v
        });
        let side = |p: Pos2, q: Pos2, at: Pos2| (q - p).x * (at - p).y - (q - p).y * (at - p).x;
        let mut area = side(a.pos, b.pos, c.pos);
        if area == 0.0 {
            return;
        }
        if area < 0.0 {
            (b, c, area) = (c, b, -area);
        }
        // A pixel centre on an edge two triangles share belongs to one.
        let owns = |p: Pos2, q: Pos2| (q.y < p.y) || (q.y == p.y && q.x > p.x);
        let inside = |w: f32, p: Pos2, q: Pos2| w > 0.0 || (w == 0.0 && owns(p, q));
        let bounds = Rect::from_points(&[a.pos, b.pos, c.pos]).intersect(clip);
        let columns = bounds.left().max(0.0) as usize
            ..(bounds.right().ceil().max(0.0) as usize).min(self.width);
        for y in bounds.top().max(0.0) as usize
            ..(bounds.bottom().ceil().max(0.0) as usize).min(self.height)
        {
            for x in columns.clone() {
                let at = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                let (wa, wb, wc) = (
                    side(b.pos, c.pos, at),
                    side(c.pos, a.pos, at),
                    side(a.pos, b.pos, at),
                );
                if !(clip.contains(at)
                    && inside(wa, b.pos, c.pos)
                    && inside(wb, c.pos, a.pos)
                    && inside(wc, a.pos, b.pos))
                {
                    continue;
                }
                let (wa, wb, wc) = (wa / area, wb / area, wc / area);
                let uv =
                    (a.uv.to_vec2() * wa + b.uv.to_vec2() * wb + c.uv.to_vec2() * wc).to_pos2();
                let texel = sample(texture, uv);
                let [ca, cb, cc] = [a, b, c].map(|v| v.color.to_array().map(f32::from));
                let color: [f32; 4] = std::array::from_fn(|k| {
                    (ca[k] * wa + cb[k] * wb + cc[k] * wc) * texel[k] / 255.0
                });
                let under = &mut self.pixels[y * self.width + x];
                for k in 0..4 {
                    under[k] = color[k] + under[k] * (1.0 - color[3] / 255.0);
                }
            }
        }
    }
}

/// The window as it stands, as a picture.
fn picture(harness: &Harness<'static, App>, textures: &Textures) -> ochre_core::render::Image {
    let size = harness.ctx.content_rect().size() * DENSITY;
    let (width, height) = (size.x as usize, size.y as usize);
    let mut picture = Picture {
        width,
        height,
        pixels: vec![[0.0, 0.0, 0.0, 255.0]; width * height],
    };
    let textures = textures.borrow();
    let shapes = harness.output().shapes.clone();
    for part in harness.ctx.tessellate(shapes, DENSITY) {
        let Primitive::Mesh(mesh) = part.primitive else {
            panic!("the window paints only meshes");
        };
        let clip = Rect::from_min_max(
            (part.clip_rect.min.to_vec2() * DENSITY).round().to_pos2(),
            (part.clip_rect.max.to_vec2() * DENSITY).round().to_pos2(),
        );
        for corners in mesh.indices.as_chunks::<3>().0 {
            let corners = corners.map(|i| mesh.vertices[i as usize]);
            picture.triangle(clip, corners, &textures[&mesh.texture_id]);
        }
    }
    ochre_core::render::Image {
        width: width as u32,
        height: height as u32,
        rgba: picture
            .pixels
            .iter()
            .flat_map(|p| {
                let [r, g, b, _] = p.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8);
                Color32::from_rgb(r, g, b).to_array()
            })
            .collect(),
    }
}

/// A window with a sample drawn in it. The sample's own looks and exports
/// are left out.
fn sample_window(sample: &str) -> (Harness<'static, App>, Textures) {
    let textures = Textures::default();
    let keeper = Keeper {
        textures: textures.clone(),
        freed: Vec::new(),
    };
    let listen_at =
        std::env::temp_dir().join(format!("ochre-pictures-{}.json", std::process::id()));
    let mut harness = Harness::builder()
        .with_size(vec2(1360.0, 860.0))
        .with_pixels_per_point(DENSITY)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(30)
        .renderer(keeper)
        .build_eframe(move |cc| {
            let shared = Shared::new(Session::default());
            let listener = link::listen(shared.clone(), &listen_at, || {});
            App::new(&cc.egui_ctx, shared, listener)
        });
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples")
        .join(sample);
    for line in std::fs::read_to_string(file).unwrap().lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut args: Value = serde_json::from_str(line).unwrap();
        let args = args.as_object_mut().unwrap();
        let name = args.remove("cmd").unwrap();
        let name = name.as_str().unwrap();
        if !(name.starts_with("view") || name.starts_with("export") || name == "save") {
            command(&mut harness, name, Value::Object(args.clone()));
        }
    }
    harness.state_mut().fit = true;
    harness.run_steps(5);
    // The layer's thumbnail is drawn again only after 0.15 s of real time.
    std::thread::sleep(std::time::Duration::from_millis(300));
    harness.run_steps(5);
    (harness, textures)
}

fn command(harness: &mut Harness<'static, App>, name: &str, args: Value) {
    let mut state = link::lock(&harness.state().shared);
    state.session.run(name, args.as_object().unwrap()).unwrap();
    state.dirty.add(Dirty::All);
    state.revision += 1;
}

fn write(harness: &Harness<'static, App>, textures: &Textures, name: &str) {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/images");
    std::fs::create_dir_all(&folder).unwrap();
    let png = ochre_core::render::encode_png(&picture(harness, textures)).unwrap();
    std::fs::write(folder.join(name), png).unwrap();
}

#[test]
#[ignore = "writes the README's pictures into docs/images"]
fn readme_pictures() {
    let (harness, textures) = sample_window("night-street.jsonl");
    write(&harness, &textures, "window.png");

    let (mut harness, textures) = sample_window("terrain.jsonl");
    harness.state_mut().prefs.dock.tiles_tab = 1;
    harness.run();
    write(&harness, &textures, "terrain.png");

    let (mut harness, textures) = sample_window("animation.jsonl");
    for label in ["Go to frame 2 (90 ms)", "Frame view"] {
        harness.get_by_label(label).click();
        harness.run();
    }
    write(&harness, &textures, "animation.png");
}
