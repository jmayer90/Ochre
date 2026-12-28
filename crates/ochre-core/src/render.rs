//! Turning a document into an RGBA picture, and pictures into PNG bytes.

use crate::document::Blend;
use crate::{Bounds, Document, Error, Rgba};

/// The largest picture a view or export may produce, per side.
pub const MAX_OUTPUT_SIDE: u32 = 4096;
/// The largest zoom or export scale.
pub const MAX_ZOOM: u32 = 64;

/// An RGBA picture, 4 bytes per pixel, row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What lies behind transparent pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    /// Left transparent, as in an exported file.
    None,
    /// A light grey checkerboard, as in an editor.
    Checkerboard,
}

/// How to render a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderOptions {
    /// Screen pixels per document pixel.
    pub zoom: u32,
    /// The part of the canvas to show; `None` for all of it.
    pub region: Option<Bounds>,
    /// Draw faint lines between document pixels.
    pub grid: bool,
    pub backdrop: Backdrop,
    /// Show the document's reference picture, if it has a visible one,
    /// sampled once per canvas pixel. Exports never do.
    pub reference: bool,
}

impl RenderOptions {
    /// The largest zoom (up to 16) at which `width` by `height` fits in
    /// `fit` screen pixels.
    pub fn auto_zoom(width: u32, height: u32, fit: u32) -> u32 {
        (fit / width.max(height)).clamp(1, 16)
    }
}

const CHECKER_LIGHT: [u8; 3] = [0xe8, 0xe8, 0xe8];
const CHECKER_DARK: [u8; 3] = [0xc8, 0xc8, 0xc8];
/// Checker squares are at least this many screen pixels, and never smaller
/// than one canvas pixel, so the checkerboard never fights the grid.
const CHECKER_MIN_CELL: u32 = 8;
const GRID_LINE: [u8; 3] = [0x60, 0x60, 0x60];
const GRID_ALPHA: u32 = 72;

/// Renders a document, or a region of it, at a zoom.
pub fn render(doc: &Document, options: &RenderOptions) -> Result<Image, Error> {
    render_with(doc, None, options)
}

/// Renders as [`render`] does, but with `colors` in place of the palette's
/// (as many of them, or more): a palette swap preview.
pub fn render_with(
    doc: &Document,
    colors: Option<&[Rgba]>,
    options: &RenderOptions,
) -> Result<Image, Error> {
    if let Some(c) = colors
        && c.len() < doc.palette().len()
    {
        return Err(Error::invalid(format!(
            "the palette has {} colours; a swap needs as many, not {}",
            doc.palette().len(),
            c.len()
        )));
    }
    let zoom = options.zoom;
    if !(1..=MAX_ZOOM).contains(&zoom) {
        return Err(Error::invalid(format!(
            "zoom must be 1 to {MAX_ZOOM}, not {zoom}"
        )));
    }
    let region = match options.region {
        Some(r) => clip_region(doc, r)?,
        None => Bounds {
            x: 0,
            y: 0,
            width: doc.width(),
            height: doc.height(),
        },
    };
    let (out_w, out_h) = (region.width * zoom, region.height * zoom);
    if out_w > MAX_OUTPUT_SIDE || out_h > MAX_OUTPUT_SIDE {
        return Err(Error::invalid(format!(
            "a {}x{} region at zoom {zoom} would be {out_w}x{out_h} pixels; the most is \
             {MAX_OUTPUT_SIDE} per side, so lower the zoom or view a smaller region",
            region.width, region.height
        )));
    }

    let layers = visible_layers(doc, colors);
    let reference = doc
        .reference()
        .filter(|r| options.reference && r.visible && r.opacity > 0);
    let grid = options.grid && zoom >= 4;
    // A whole number of zoomed pixels per checker square, so each canvas
    // pixel's block has one backdrop colour and can be filled in one go.
    let cell_blocks = CHECKER_MIN_CELL.div_ceil(zoom) as usize;
    let (zoom, out_w_us) = (zoom as usize, out_w as usize);
    let row_bytes = out_w_us * 4;
    let mut rgba = vec![0u8; row_bytes * out_h as usize];
    let doc_w = doc.width() as usize;
    let mut colors = vec![Rgba::TRANSPARENT; region.width as usize];
    // One screen row for the inside of a canvas row's blocks, one for the
    // grid line along their top.
    let mut body = vec![0u8; row_bytes];
    let mut line = vec![0u8; row_bytes];

    for ry in 0..region.height as usize {
        let start = (region.y as usize + ry) * doc_w + region.x as usize;
        composite_row(&layers, start, &mut colors);
        if let Some(r) = reference {
            let y = region.y + ry as i32;
            for (rx, c) in colors.iter_mut().enumerate() {
                if let Some(s) = r.sample(region.x + rx as i32, y) {
                    *c = if r.above { over(s, *c) } else { over(*c, s) };
                }
            }
        }
        for (rx, &c) in colors.iter().enumerate() {
            let base = match options.backdrop {
                Backdrop::None => [c.r, c.g, c.b, c.a],
                Backdrop::Checkerboard => {
                    let light = (rx / cell_blocks + ry / cell_blocks).is_multiple_of(2);
                    let bg = if light { CHECKER_LIGHT } else { CHECKER_DARK };
                    let [r, g, b] = blend(bg, [c.r, c.g, c.b], c.a as u32);
                    [r, g, b, 255]
                }
            };
            let edge = if grid {
                let [r, g, b] = blend([base[0], base[1], base[2]], GRID_LINE, GRID_ALPHA);
                [r, g, b, base[3].max(GRID_ALPHA as u8)]
            } else {
                base
            };
            let block = rx * zoom * 4;
            for k in 0..zoom {
                let at = block + k * 4;
                body[at..at + 4].copy_from_slice(if k == 0 { &edge } else { &base });
                line[at..at + 4].copy_from_slice(&edge);
            }
        }
        for k in 0..zoom {
            let src = if k == 0 { &line } else { &body };
            rgba[(ry * zoom + k) * row_bytes..][..row_bytes].copy_from_slice(src);
        }
    }
    Ok(Image {
        width: out_w,
        height: out_h,
        rgba,
    })
}

/// One layer as a small picture, at most `side` pixels on its longer side
/// and never larger than the canvas: the nearest pixel, in the palette's
/// colours, ignoring the layer's opacity and visibility.
pub fn thumbnail(doc: &Document, layer: usize, side: u32) -> Image {
    let (w, h) = (doc.width(), doc.height());
    let longer = w.max(h);
    let (tw, th) = if longer <= side {
        (w, h)
    } else {
        let size =
            |n: u32| ((n as u64 * side as u64 + longer as u64 / 2) / longer as u64).max(1) as u32;
        (size(w), size(h))
    };
    let pixels = doc.layers()[layer].pixels();
    let colors = doc.palette().colors();
    let mut rgba = Vec::with_capacity(tw as usize * th as usize * 4);
    for ty in 0..th as u64 {
        let y = (ty * h as u64 / th as u64) as usize;
        for tx in 0..tw as u64 {
            let x = (tx * w as u64 / tw as u64) as usize;
            let c = colors
                .get(pixels[y * w as usize + x] as usize)
                .copied()
                .unwrap_or(Rgba::TRANSPARENT);
            rgba.extend_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }
    Image {
        width: tw,
        height: th,
        rgba,
    }
}

/// A shown layer's pixels, and the palette as that layer shows it (with
/// its opacity folded into each colour's alpha).
struct VisibleLayer<'a> {
    pixels: &'a [u8],
    colors: Vec<Rgba>,
    blend: Blend,
}

fn visible_layers<'a>(doc: &'a Document, colors: Option<&[Rgba]>) -> Vec<VisibleLayer<'a>> {
    let colors = colors.unwrap_or(doc.palette().colors());
    doc.shown_layers()
        .into_iter()
        .map(|i| (&doc.layers()[i], doc.layer_opacity(i)))
        .map(|(l, opacity)| VisibleLayer {
            pixels: l.pixels(),
            blend: l.props.blend,
            colors: colors
                .iter()
                .map(|&c| Rgba {
                    a: ((c.a as u32 * opacity as u32 + 127) / 255) as u8,
                    ..c
                })
                .collect(),
        })
        .collect()
}

/// The composited colours of `out.len()` pixels starting at `start`.
fn composite_row(layers: &[VisibleLayer], start: usize, out: &mut [Rgba]) {
    match layers {
        [] => out.fill(Rgba::TRANSPARENT),
        [only] => {
            let n = out.len();
            for (o, &i) in out.iter_mut().zip(&only.pixels[start..start + n]) {
                *o = only.colors[i as usize];
            }
        }
        // All normal: plain `over`, without asking each pixel.
        [bottom, rest @ ..] if rest.iter().all(|l| l.blend == Blend::Normal) => {
            for (k, o) in out.iter_mut().enumerate() {
                let mut c = bottom.colors[bottom.pixels[start + k] as usize];
                for layer in rest {
                    c = over(layer.colors[layer.pixels[start + k] as usize], c);
                }
                *o = c;
            }
        }
        [bottom, rest @ ..] => {
            for (k, o) in out.iter_mut().enumerate() {
                let mut c = bottom.colors[bottom.pixels[start + k] as usize];
                for layer in rest {
                    c = mix(
                        layer.blend,
                        layer.colors[layer.pixels[start + k] as usize],
                        c,
                    );
                }
                *o = c;
            }
        }
    }
}

/// `src` drawn over `dst` with a blend mode. Where `dst` is solid the
/// blended colour shows; where it is clear, `src` itself; in between, a
/// mix of the two.
pub fn mix(blend: Blend, src: Rgba, dst: Rgba) -> Rgba {
    if blend == Blend::Normal || src.a == 0 || dst.a == 0 {
        return over(src, dst);
    }
    let t = dst.a as u32;
    let channel = |d: u8, s: u8| {
        let m = blend.channel(d, s) as u32;
        ((s as u32 * (255 - t) + m * t + 127) / 255) as u8
    };
    let blended = Rgba {
        r: channel(dst.r, src.r),
        g: channel(dst.g, src.g),
        b: channel(dst.b, src.b),
        a: src.a,
    };
    over(blended, dst)
}

/// `src` drawn over `dst`, both with straight (not premultiplied) alpha.
pub fn over(src: Rgba, dst: Rgba) -> Rgba {
    if src.a == 255 || dst.a == 0 {
        return src;
    }
    if src.a == 0 {
        return dst;
    }
    let sa = src.a as u32;
    let da = (dst.a as u32 * (255 - sa) + 127) / 255;
    let oa = sa + da;
    let mix = |s: u8, d: u8| ((s as u32 * sa + d as u32 * da + oa / 2) / oa) as u8;
    Rgba::new(
        mix(src.r, dst.r),
        mix(src.g, dst.g),
        mix(src.b, dst.b),
        oa as u8,
    )
}

/// `top` over `bottom` at `alpha` out of 255.
fn blend(bottom: [u8; 3], top: [u8; 3], alpha: u32) -> [u8; 3] {
    let mix = |b: u8, t: u8| ((t as u32 * alpha + b as u32 * (255 - alpha) + 127) / 255) as u8;
    [
        mix(bottom[0], top[0]),
        mix(bottom[1], top[1]),
        mix(bottom[2], top[2]),
    ]
}

/// Checks that a region lies on the canvas.
pub fn clip_region(doc: &Document, r: Bounds) -> Result<Bounds, Error> {
    let fits = r.x >= 0
        && r.y >= 0
        && r.width >= 1
        && r.height >= 1
        && r.x as u64 + r.width as u64 <= doc.width() as u64
        && r.y as u64 + r.height as u64 <= doc.height() as u64;
    if fits {
        Ok(r)
    } else {
        Err(Error::invalid(format!(
            "the region {}x{} at ({}, {}) is not inside the {}x{} canvas",
            r.width,
            r.height,
            r.x,
            r.y,
            doc.width(),
            doc.height()
        )))
    }
}

/// Encodes a picture as an RGBA PNG.
pub fn encode_png(image: &Image) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let fail = |e: png::EncodingError| Error::Io(format!("could not encode the PNG: {e}"));
    let mut writer = encoder.write_header().map_err(fail)?;
    writer.write_image_data(&image.rgba).map_err(fail)?;
    writer.finish().map_err(fail)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Palette;

    fn doc() -> Document {
        Document::new(2, 1, Palette::starter()).unwrap()
    }

    #[test]
    fn zoom_repeats_pixels() {
        let mut d = doc();
        d.layer_mut(0).pixels_mut()[1] = 5; // white
        let img = render(
            &d,
            &RenderOptions {
                zoom: 2,
                region: None,
                grid: false,
                backdrop: Backdrop::None,
                reference: false,
            },
        )
        .unwrap();
        assert_eq!((img.width, img.height), (4, 2));
        let px = |x: usize, y: usize| &img.rgba[(y * 4 + x) * 4..][..4];
        assert_eq!(px(0, 0), &[0, 0, 0, 0]);
        assert_eq!(px(2, 1), &[255, 255, 255, 255]);
    }

    #[test]
    fn checkerboard_shows_behind_transparent() {
        let img = render(
            &doc(),
            &RenderOptions {
                zoom: 1,
                region: None,
                grid: false,
                backdrop: Backdrop::Checkerboard,
                reference: false,
            },
        )
        .unwrap();
        assert_eq!(&img.rgba[..4], &[0xe8, 0xe8, 0xe8, 255]);
    }

    /// The renderer must match the plain definition, screen pixel by screen
    /// pixel, at every zoom, with and without grid and backdrop.
    #[test]
    fn matches_reference_renderer() {
        let mut d = Document::new(7, 5, Palette::starter()).unwrap();
        for (i, px) in d.layer_mut(0).pixels_mut().iter_mut().enumerate() {
            *px = (i * 7 % 16) as u8; // a mix of transparent and colours
        }
        let region = Bounds {
            x: 1,
            y: 1,
            width: 5,
            height: 3,
        };
        for zoom in [1, 2, 3, 4, 5, 9, 16] {
            for grid in [false, true] {
                for backdrop in [Backdrop::None, Backdrop::Checkerboard] {
                    let opts = RenderOptions {
                        zoom,
                        region: Some(region),
                        grid,
                        backdrop,
                        reference: false,
                    };
                    let fast = render(&d, &opts).unwrap();
                    assert_eq!(
                        fast,
                        reference(&d, &opts, region),
                        "zoom {zoom} grid {grid}"
                    );
                }
            }
        }
    }

    fn reference(d: &Document, o: &RenderOptions, r: Bounds) -> Image {
        let z = o.zoom;
        let cell_blocks = CHECKER_MIN_CELL.div_ceil(z);
        let (w, h) = (r.width * z, r.height * z);
        let mut rgba = Vec::new();
        for oy in 0..h {
            for ox in 0..w {
                let index = d.get(r.x + (ox / z) as i32, r.y + (oy / z) as i32).unwrap();
                let c = d.palette().get(index).unwrap();
                let mut px = match o.backdrop {
                    Backdrop::None => [c.r, c.g, c.b, c.a],
                    Backdrop::Checkerboard => {
                        let light =
                            ((ox / z) / cell_blocks + (oy / z) / cell_blocks).is_multiple_of(2);
                        let bg = if light { CHECKER_LIGHT } else { CHECKER_DARK };
                        let [r, g, b] = blend(bg, [c.r, c.g, c.b], c.a as u32);
                        [r, g, b, 255]
                    }
                };
                if o.grid && z >= 4 && (ox % z == 0 || oy % z == 0) {
                    let [r, g, b] = blend([px[0], px[1], px[2]], GRID_LINE, GRID_ALPHA);
                    px = [r, g, b, px[3].max(GRID_ALPHA as u8)];
                }
                rgba.extend_from_slice(&px);
            }
        }
        Image {
            width: w,
            height: h,
            rgba,
        }
    }

    #[test]
    fn over_blends_straight_alpha() {
        let red = Rgba::opaque(255, 0, 0);
        let half_blue = Rgba::new(0, 0, 255, 128);
        assert_eq!(over(red, half_blue), red);
        assert_eq!(over(Rgba::TRANSPARENT, red), red);
        assert_eq!(over(half_blue, Rgba::TRANSPARENT), half_blue);
        let mixed = over(half_blue, red);
        assert_eq!(mixed.a, 255);
        assert!((126..=129).contains(&mixed.r) && (126..=129).contains(&mixed.b));
        assert_eq!(mixed.g, 0);
    }

    #[test]
    fn layers_composite_with_visibility_and_opacity() {
        use crate::document::{Layer, LayerProps};
        let props = |opacity, visible| LayerProps {
            opacity,
            visible,
            ..LayerProps::named("L")
        };
        let p = Palette::starter(); // 0 transparent, 1 black, 5 white
        let bottom = Layer::from_parts(props(255, true), vec![5, 5, 5]);
        let top = Layer::from_parts(props(255, true), vec![0, 1, 1]);
        let opts = RenderOptions {
            zoom: 1,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        };
        let px = |img: &Image, x: usize| img.rgba[x * 4..x * 4 + 4].to_vec();

        let d =
            Document::from_parts(3, 1, p.clone(), vec![bottom.clone(), top.clone()], 0).unwrap();
        let img = render(&d, &opts).unwrap();
        assert_eq!(
            px(&img, 0),
            [255, 255, 255, 255],
            "transparent top shows bottom"
        );
        assert_eq!(px(&img, 1), [0, 0, 0, 255], "opaque top covers bottom");

        let mut half = top.clone();
        half.props.opacity = 128;
        let d = Document::from_parts(3, 1, p.clone(), vec![bottom.clone(), half], 0).unwrap();
        let grey = px(&render(&d, &opts).unwrap(), 1);
        assert!(
            (126..=129).contains(&grey[0]),
            "half-opaque black over white is grey: {grey:?}"
        );

        let mut hidden = top;
        hidden.props.visible = false;
        let d = Document::from_parts(3, 1, p, vec![bottom, hidden], 0).unwrap();
        assert_eq!(px(&render(&d, &opts).unwrap(), 1), [255, 255, 255, 255]);
    }

    #[test]
    fn blend_modes_mix_channels() {
        let all = |b: Blend| (b.channel(200, 100), b.channel(0, 255), b.channel(255, 0));
        assert_eq!(all(Blend::Normal), (100, 255, 0));
        assert_eq!(all(Blend::Multiply), (78, 0, 0));
        assert_eq!(all(Blend::Screen), (222, 255, 255));
        assert_eq!(all(Blend::Add), (255, 255, 255));
        assert_eq!(all(Blend::Darken), (100, 0, 0));
        assert_eq!(all(Blend::Lighten), (200, 255, 255));
        assert_eq!(all(Blend::Difference), (100, 255, 255));
        for (b, name) in Blend::ALL.iter().zip(Blend::NAMES) {
            assert_eq!(b.name(), name);
            assert_eq!(Blend::from_name(name), Some(*b));
        }
        assert_eq!(Blend::from_name("overlay"), None);
    }

    #[test]
    fn layers_blend_solo_and_mute() {
        use crate::document::{Layer, LayerProps};
        // 1 black, 3 #808080, 5 white, 6 #c8382c red.
        let p = Palette::starter();
        let bottom = Layer::from_parts(LayerProps::named("B"), vec![3, 6, 0]);
        let mut top = Layer::from_parts(LayerProps::named("T"), vec![5, 5, 3]);
        top.props.blend = Blend::Multiply;
        let opts = RenderOptions {
            zoom: 1,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        };
        let px = |d: &Document, x: usize| render(d, &opts).unwrap().rgba[x * 4..x * 4 + 4].to_vec();
        let mut d = Document::from_parts(3, 1, p, vec![bottom, top], 0).unwrap();
        assert_eq!(
            px(&d, 0),
            [0x80, 0x80, 0x80, 255],
            "white multiplies to nothing"
        );
        assert_eq!(px(&d, 1), [0xc8, 0x38, 0x2c, 255]);
        assert_eq!(px(&d, 2), [0x80, 0x80, 0x80, 255], "over nothing: itself");
        d.layer_mut(1).props.blend = Blend::Difference;
        assert_eq!(px(&d, 0), [0x7f, 0x7f, 0x7f, 255]);

        // Mute hides; solo shows only soloed layers.
        d.layer_mut(1).view.mute = true;
        assert_eq!(d.shown_layers(), [0]);
        assert_eq!(px(&d, 0), [0x80, 0x80, 0x80, 255]);
        d.layer_mut(1).view.mute = false;
        d.layer_mut(1).view.solo = true;
        assert_eq!(d.shown_layers(), [1]);
        assert_eq!(px(&d, 1), [255, 255, 255, 255]);
        assert!(matches!(d.without_view(), std::borrow::Cow::Owned(_)));
        assert_eq!(d.without_view().shown_layers(), [0, 1]);
    }

    #[test]
    fn thumbnails_are_small_and_keep_the_shape() {
        let mut d = Document::new(100, 50, Palette::starter()).unwrap();
        d.layer_mut(0).pixels_mut()[0] = 1;
        let t = thumbnail(&d, 0, 20);
        assert_eq!((t.width, t.height), (20, 10));
        assert_eq!(&t.rgba[..4], &[0, 0, 0, 255], "the top-left pixel");
        assert_eq!(&t.rgba[4..8], &[0, 0, 0, 0]);
        let small = Document::new(8, 4, Palette::starter()).unwrap();
        let t = thumbnail(&small, 0, 20);
        assert_eq!((t.width, t.height), (8, 4), "never larger than the canvas");
    }

    #[test]
    fn oversized_output_is_refused() {
        let d = Document::new(1024, 1024, Palette::starter()).unwrap();
        let opts = RenderOptions {
            zoom: 8,
            region: None,
            grid: false,
            backdrop: Backdrop::None,
            reference: false,
        };
        assert!(render(&d, &opts).is_err());
    }

    #[test]
    fn png_has_signature() {
        let img = render(
            &doc(),
            &RenderOptions {
                zoom: 1,
                region: None,
                grid: true,
                backdrop: Backdrop::None,
                reference: false,
            },
        )
        .unwrap();
        let bytes = encode_png(&img).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn auto_zoom_fits() {
        assert_eq!(RenderOptions::auto_zoom(16, 16, 512), 16);
        assert_eq!(RenderOptions::auto_zoom(100, 50, 512), 5);
        assert_eq!(RenderOptions::auto_zoom(4096, 10, 512), 1);
    }
}
