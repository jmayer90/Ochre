//! Free transform: scaling and turning pixels by any amount
//! without adding colours.
//!
//! A [`FreeTransform`] maps the pixels as they were lifted: scaled about a
//! pivot, turned about it, then shifted. Each pixel of the result looks up
//! the one pixel it came from, so every colour is a colour that was
//! already there. Scaling alone looks up the nearest pixel. Turning by any
//! angle that is not a right angle looks up a copy enlarged with Scale2x
//! three times, which rounds the steps of diagonal edges before they are
//! turned, so lines stay clean (the idea RotSprite uses; Scale2x is a
//! public, unpatented algorithm, and this is our own code).

use crate::selection::Clip;

/// The most pixels the enlarged copy for turning may have; larger
/// selections are enlarged less.
const MAX_SMOOTH: u64 = 16 << 20;

/// Scale, angle, pivot and shift, in canvas pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreeTransform {
    /// How much wider and taller; negative mirrors.
    pub scale_x: f64,
    pub scale_y: f64,
    /// Degrees clockwise.
    pub angle: f64,
    /// The point that stays put while scaling and turning (on pixel
    /// edges: the middle of a 4 × 4 clip at (0, 0) is (2, 2)).
    pub pivot: (f64, f64),
    /// Moved by this much afterwards.
    pub shift: (f64, f64),
}

impl FreeTransform {
    /// Nothing changed, about `pivot`.
    pub fn identity(pivot: (f64, f64)) -> Self {
        Self {
            scale_x: 1.0,
            scale_y: 1.0,
            angle: 0.0,
            pivot,
            shift: (0.0, 0.0),
        }
    }

    /// Where canvas point `p` of the original goes.
    pub fn map(&self, p: (f64, f64)) -> (f64, f64) {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let v = (
            (p.0 - self.pivot.0) * self.scale_x,
            (p.1 - self.pivot.1) * self.scale_y,
        );
        (
            self.pivot.0 + cos * v.0 - sin * v.1 + self.shift.0,
            self.pivot.1 + sin * v.0 + cos * v.1 + self.shift.1,
        )
    }

    /// Where canvas point `q` of the result came from.
    pub fn unmap(&self, q: (f64, f64)) -> (f64, f64) {
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let r = (
            q.0 - self.shift.0 - self.pivot.0,
            q.1 - self.shift.1 - self.pivot.1,
        );
        let v = (cos * r.0 + sin * r.1, -sin * r.0 + cos * r.1);
        (
            self.pivot.0 + v.0 / self.scale_x,
            self.pivot.1 + v.1 / self.scale_y,
        )
    }

    /// Whether the angle is a whole number of quarter turns, which needs
    /// no smoothing.
    pub fn right_angle(&self) -> bool {
        let r = self.angle.rem_euclid(90.0);
        r < 1e-9 || r > 90.0 - 1e-9
    }

    /// The four corners of the clip's rectangle, transformed, clockwise
    /// from the top left.
    pub fn corners(&self, clip: &Clip) -> [(f64, f64); 4] {
        let (x0, y0) = (clip.x as f64, clip.y as f64);
        let (x1, y1) = (x0 + clip.width as f64, y0 + clip.height as f64);
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|p| self.map(p))
    }
}

/// A clip enlarged with Scale2x, for turning.
#[derive(Clone, Debug)]
pub struct Smooth {
    /// How many times wider and taller than the clip: 1, 2, 4 or 8.
    pub factor: u32,
    width: u32,
    pixels: Vec<Option<u8>>,
}

impl Smooth {
    /// `clip` enlarged eight times, or less for large clips.
    pub fn new(clip: &Clip) -> Self {
        let mut s = Self {
            factor: 1,
            width: clip.width,
            pixels: clip.pixels.clone(),
        };
        let area = clip.width as u64 * clip.height as u64;
        while s.factor < 8 && area * (s.factor as u64 * 2).pow(2) <= MAX_SMOOTH {
            let height = s.pixels.len() as u32 / s.width.max(1);
            s.pixels = scale2x(&s.pixels, s.width, height);
            s.width *= 2;
            s.factor *= 2;
        }
        s
    }

    fn at(&self, x: u32, y: u32) -> Option<u8> {
        self.pixels[(y * self.width + x) as usize]
    }
}

/// Doubles a picture's size, rounding the corners of diagonal edges:
/// each pixel becomes four, and a quarter takes a neighbour's colour where
/// two neighbours on that side agree and the other two do not.
pub fn scale2x(src: &[Option<u8>], width: u32, height: u32) -> Vec<Option<u8>> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![None; w * h * 4];
    let at = |x: usize, y: usize| src[y * w + x];
    for y in 0..h {
        for x in 0..w {
            let e = at(x, y);
            let b = if y > 0 { at(x, y - 1) } else { e };
            let h_ = if y + 1 < h { at(x, y + 1) } else { e };
            let d = if x > 0 { at(x - 1, y) } else { e };
            let f = if x + 1 < w { at(x + 1, y) } else { e };
            let (e0, e1, e2, e3) = if b != h_ && d != f {
                (
                    if d == b { d } else { e },
                    if b == f { f } else { e },
                    if d == h_ { d } else { e },
                    if h_ == f { f } else { e },
                )
            } else {
                (e, e, e, e)
            };
            let (ox, oy) = (2 * x, 2 * y);
            out[oy * 2 * w + ox] = e0;
            out[oy * 2 * w + ox + 1] = e1;
            out[(oy + 1) * 2 * w + ox] = e2;
            out[(oy + 1) * 2 * w + ox + 1] = e3;
        }
    }
    out
}

/// `clip` transformed: a new clip covering where it lands, each pixel
/// taken from the pixel it came from, or from `smooth` (made from the
/// same clip) when turning by an angle that is not a right angle.
pub fn apply(clip: &Clip, smooth: Option<&Smooth>, t: &FreeTransform) -> Clip {
    let corners = t.corners(clip);
    let min_x = corners.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
    let max_x = corners
        .iter()
        .map(|c| c.0)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_y = corners.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
    let max_y = corners
        .iter()
        .map(|c| c.1)
        .fold(f64::NEG_INFINITY, f64::max);
    // A right angle keeps the pixel grid: the result is placed on whole
    // pixels (half a pixel out when the sides differ by an odd number, as
    // with a quarter turn). Any other angle covers every pixel it touches,
    // less a hair, so a side exactly on a pixel edge adds no empty row.
    let (x0, y0, width, height) = if t.right_angle() {
        let (x0, y0) = (min_x.round(), min_y.round());
        let w = (max_x - min_x).round().max(1.0);
        let h = (max_y - min_y).round().max(1.0);
        (x0, y0, w as u32, h as u32)
    } else {
        let (x0, y0) = ((min_x + 1e-6).floor(), (min_y + 1e-6).floor());
        let (x1, y1) = ((max_x - 1e-6).ceil(), (max_y - 1e-6).ceil());
        (x0, y0, (x1 - x0).max(1.0) as u32, (y1 - y0).max(1.0) as u32)
    };
    let smooth = smooth.filter(|_| !t.right_angle());
    let (cw, ch) = (clip.width as f64, clip.height as f64);
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        for x in 0..width {
            let q = (x0 + x as f64 + 0.5, y0 + y as f64 + 0.5);
            let (px, py) = t.unmap(q);
            // A hair across, so a point exactly on a pixel edge falls the
            // same way however the sums round.
            let (u, v) = (px - clip.x as f64 + 1e-7, py - clip.y as f64 + 1e-7);
            if u < 0.0 || v < 0.0 || u >= cw || v >= ch {
                pixels.push(None);
                continue;
            }
            pixels.push(match smooth {
                Some(s) => {
                    let f = s.factor as f64;
                    let sx = ((u * f) as u32).min(clip.width * s.factor - 1);
                    let sy = ((v * f) as u32).min(clip.height * s.factor - 1);
                    s.at(sx, sy)
                }
                None => {
                    let (sx, sy) = (u as u32, v as u32);
                    clip.pixels[(sy * clip.width + sx) as usize]
                }
            });
        }
    }
    Clip {
        x: x0 as i32,
        y: y0 as i32,
        width,
        height,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(width: u32, rows: &[&str]) -> Clip {
        let pixels = rows
            .concat()
            .bytes()
            .map(|b| (b != b'.').then(|| b - b'0'))
            .collect();
        Clip {
            x: 0,
            y: 0,
            width,
            height: rows.len() as u32,
            pixels,
        }
    }

    fn rows(c: &Clip) -> Vec<String> {
        c.pixels
            .chunks(c.width as usize)
            .map(|r| {
                r.iter()
                    .map(|p| p.map_or('.', |v| char::from(b'0' + v)))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn nothing_changed_gives_the_same_clip() {
        let c = clip(3, &["12.", "3.4"]);
        let t = FreeTransform::identity((1.5, 1.0));
        assert_eq!(apply(&c, None, &t), c);
    }

    #[test]
    fn scaling_repeats_or_drops_pixels() {
        let c = clip(2, &["12", "34"]);
        let mut t = FreeTransform::identity((0.0, 0.0));
        t.scale_x = 2.0;
        t.scale_y = 1.5;
        let out = apply(&c, None, &t);
        assert_eq!((out.x, out.y, out.width, out.height), (0, 0, 4, 3));
        assert_eq!(rows(&out), ["1122", "3344", "3344"]);
        t.scale_x = -1.0;
        t.scale_y = 1.0;
        t.pivot = (1.0, 1.0);
        assert_eq!(rows(&apply(&c, None, &t)), ["21", "43"], "mirrored");
    }

    #[test]
    fn a_quarter_turn_matches_the_exact_turn() {
        let c = clip(3, &["123", "456"]);
        let mut t = FreeTransform::identity((1.5, 1.0));
        t.angle = 90.0;
        let out = apply(&c, Some(&Smooth::new(&c)), &t);
        let mut exact = c.clone();
        exact.rotate_clockwise();
        assert_eq!(rows(&out), rows(&exact));
    }

    #[test]
    fn turning_keeps_to_the_colours_there_were() {
        let c = clip(4, &["1111", "1221", "1221", "1111"]);
        let mut t = FreeTransform::identity((2.0, 2.0));
        t.angle = 30.0;
        let out = apply(&c, Some(&Smooth::new(&c)), &t);
        assert!(out.width > 4 && out.height > 4, "a turned square is wider");
        assert!(out.pixels.iter().flatten().all(|&v| v == 1 || v == 2));
        assert!(out.pixels.iter().flatten().any(|&v| v == 2));
    }

    #[test]
    fn scale2x_rounds_a_diagonal() {
        // A diagonal step: the corner quarters take the neighbours' colour.
        let src = [Some(1), None, None, Some(1)];
        let out = scale2x(&src, 2, 2);
        assert_eq!(out.len(), 16);
        assert_eq!(out[0], Some(1));
        assert_eq!(out[15], Some(1));
    }

    #[test]
    fn large_clips_are_enlarged_less() {
        let c = Clip {
            x: 0,
            y: 0,
            width: 1024,
            height: 1024,
            pixels: vec![Some(1); 1024 * 1024],
        };
        assert_eq!(Smooth::new(&c).factor, 4);
        assert_eq!(Smooth::new(&clip(2, &["12"])).factor, 8);
    }

    #[test]
    fn map_and_unmap_undo_each_other() {
        let t = FreeTransform {
            scale_x: 1.5,
            scale_y: -0.5,
            angle: 33.0,
            pivot: (3.0, 4.0),
            shift: (2.0, -1.0),
        };
        let p = (7.25, -2.5);
        let back = t.unmap(t.map(p));
        assert!((back.0 - p.0).abs() < 1e-9 && (back.1 - p.1).abs() < 1e-9);
    }
}
