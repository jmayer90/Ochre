//! Symmetry drawing: up to four mirror axes, so whatever is drawn
//! on one side appears mirrored on the others, in the same undo step.
//!
//! The axes are a vertical one (mirroring left and right), a horizontal one
//! (top and bottom) and the two diagonals, all crossing at one centre. The
//! centre is kept in half pixels, so an axis lies on a pixel edge (an even
//! number) or through the middle of a pixel (odd): even and odd widths both
//! mirror cleanly. Axes belong to the canvas, or to each tile of a tiled
//! document, where they mirror within the tile a pixel is in.
//!
//! The mirror images of a pixel come from the group the chosen reflections
//! make: one axis gives two images, two crossing axes four, a straight and
//! a diagonal axis (or all four) eight.

use crate::Error;
use crate::shapes::Point;
use crate::tiles::Grid;

/// The document's symmetry settings, saved with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Symmetry {
    /// Mirrors left and right, across a vertical axis.
    pub left_right: bool,
    /// Mirrors top and bottom, across a horizontal axis.
    pub top_bottom: bool,
    /// Mirrors across the diagonal running down to the right, like "\".
    pub diagonal: bool,
    /// Mirrors across the diagonal running up to the right, like "/".
    pub antidiagonal: bool,
    /// Where the axes cross, in half pixels from the region's top-left
    /// corner (`2x`, `2y`); `None` is the region's middle.
    pub centre: Option<(i32, i32)>,
    /// The axes are repeated in every tile instead of across the canvas.
    pub per_tile: bool,
}

/// A reflection or turn of the plane about the centre, as a matrix on
/// (x, y) measured from it: `(a x + b y, c x + d y)`.
type Map = [i32; 4];

const IDENTITY: Map = [1, 0, 0, 1];

fn compose(m: Map, n: Map) -> Map {
    // m after n.
    [
        m[0] * n[0] + m[1] * n[2],
        m[0] * n[1] + m[1] * n[3],
        m[2] * n[0] + m[3] * n[2],
        m[2] * n[1] + m[3] * n[3],
    ]
}

impl Symmetry {
    /// Whether any axis is on.
    pub fn is_on(&self) -> bool {
        self.left_right || self.top_bottom || self.diagonal || self.antidiagonal
    }

    /// The size of the region the axes belong to: the canvas, or one tile.
    pub fn region(&self, width: u32, height: u32, grid: Option<Grid>) -> Option<(u32, u32)> {
        if self.per_tile {
            grid.map(|g| (g.tile_width, g.tile_height))
        } else {
            Some((width, height))
        }
    }

    /// Where the axes cross in `region`, in half pixels: the chosen centre,
    /// or the middle when none was chosen or it no longer fits.
    pub fn centre_in(&self, (w, h): (u32, u32)) -> (i32, i32) {
        let middle = (w as i32, h as i32);
        match self.centre {
            Some((x, y)) if (0..=w as i32 * 2).contains(&x) && (0..=h as i32 * 2).contains(&y) => {
                (x, y)
            }
            _ => middle,
        }
    }

    /// Checks the settings suit a canvas of `width` by `height` with this
    /// grid.
    pub fn check(&self, width: u32, height: u32, grid: Option<Grid>) -> Result<(), Error> {
        let Some((w, h)) = self.region(width, height, grid) else {
            return Err(Error::state(
                "symmetry per tile needs a tiled document; set_tile_grid makes one",
            ));
        };
        if let Some((x, y)) = self.centre
            && (!(0..=w as i32 * 2).contains(&x) || !(0..=h as i32 * 2).contains(&y))
        {
            return Err(Error::invalid(format!(
                "the axes must cross inside the {w}x{h} {}, not at ({}, {})",
                if self.per_tile { "tile" } else { "canvas" },
                half(x),
                half(y)
            )));
        }
        let (x, y) = self.centre_in((w, h));
        if (self.diagonal || self.antidiagonal) && (x - y) % 2 != 0 {
            return Err(Error::invalid(format!(
                "diagonal axes need x and y both on pixel edges or both through pixel middles, not ({}, {})",
                half(x),
                half(y)
            )));
        }
        Ok(())
    }

    /// What drawing does under these settings, or `None` when no axis is
    /// on (or they cannot apply to this canvas).
    pub fn mirror(&self, width: u32, height: u32, grid: Option<Grid>) -> Option<Mirror> {
        if !self.is_on() || self.check(width, height, grid).is_err() {
            return None;
        }
        let region = self.region(width, height, grid)?;
        let (cx, cy) = self.centre_in(region);
        let mut generators = Vec::new();
        if self.left_right {
            generators.push([-1, 0, 0, 1]);
        }
        if self.top_bottom {
            generators.push([1, 0, 0, -1]);
        }
        if self.diagonal {
            generators.push([0, 1, 1, 0]);
        }
        if self.antidiagonal {
            generators.push([0, -1, -1, 0]);
        }
        // Everything the reflections make together, identity first.
        let mut maps = vec![IDENTITY];
        let mut i = 0;
        while i < maps.len() {
            for &g in &generators {
                let m = compose(g, maps[i]);
                if !maps.contains(&m) {
                    maps.push(m);
                }
            }
            i += 1;
        }
        Some(Mirror {
            maps,
            centre: (cx, cy),
            tile: self.per_tile.then_some(region),
            width: width as i32,
            height: height as i32,
        })
    }

    /// In words, for summaries: "left-right and top-bottom, crossing at
    /// (16, 16)".
    pub fn describe(&self, width: u32, height: u32, grid: Option<Grid>) -> String {
        let mut axes = Vec::new();
        for (on, name) in [
            (self.left_right, "left-right"),
            (self.top_bottom, "top-bottom"),
            (self.diagonal, "diagonal \\"),
            (self.antidiagonal, "diagonal /"),
        ] {
            if on {
                axes.push(name);
            }
        }
        if axes.is_empty() {
            return "off".into();
        }
        let list = match axes.as_slice() {
            [one] => one.to_string(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => unreachable!("not empty"),
        };
        let place = match self.region(width, height, grid) {
            Some(region) => {
                let (x, y) = self.centre_in(region);
                format!(", crossing at ({}, {})", half(x), half(y))
            }
            None => String::new(),
        };
        let scope = if self.per_tile { " in every tile" } else { "" };
        format!("{list}{place}{scope}")
    }
}

/// A position in half pixels as a number: 7 is "3.5".
pub fn half(n: i32) -> String {
    if n % 2 == 0 {
        (n / 2).to_string()
    } else {
        format!("{}", n as f64 / 2.0)
    }
}

/// Symmetry ready to draw with: where each pixel's mirror images go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mirror {
    /// The reflections and turns, identity first.
    maps: Vec<Map>,
    /// Where the axes cross, in half pixels from the region's corner.
    centre: (i32, i32),
    /// The tile size, when the axes repeat in every tile.
    tile: Option<(u32, u32)>,
    width: i32,
    height: i32,
}

/// Up to eight places one pixel is drawn, with which reflection put each
/// there (0 is the pixel itself).
pub struct Images {
    items: [(usize, Point); 8],
    len: usize,
}

impl Images {
    pub fn iter(&self) -> impl Iterator<Item = (usize, Point)> + '_ {
        self.items[..self.len].iter().copied()
    }
}

impl Mirror {
    /// How many reflections there are, the pixel itself included.
    pub fn count(&self) -> usize {
        self.maps.len()
    }

    /// Where `k`-th reflection puts `p`, if on the canvas (and, per tile,
    /// in the same tile).
    pub fn image(&self, k: usize, (x, y): Point) -> Option<Point> {
        let (ox, oy, w, h) = match self.tile {
            Some((tw, th)) => {
                let (tw, th) = (tw as i32, th as i32);
                (x - x.rem_euclid(tw), y - y.rem_euclid(th), tw, th)
            }
            None => (0, 0, self.width, self.height),
        };
        let (cx, cy) = self.centre;
        // Pixel centres, doubled, from the centre.
        let u = 2 * (x - ox) + 1 - cx;
        let v = 2 * (y - oy) + 1 - cy;
        let m = self.maps[k];
        let (u, v) = (m[0] * u + m[1] * v, m[2] * u + m[3] * v);
        let (px, py) = (u + cx - 1, v + cy - 1);
        if px % 2 != 0 || py % 2 != 0 {
            return None;
        }
        let (lx, ly) = (px / 2, py / 2);
        if px < 0 || py < 0 || lx >= w || ly >= h {
            return None;
        }
        let (nx, ny) = (ox + lx, oy + ly);
        (nx < self.width && ny < self.height).then_some((nx, ny))
    }

    /// Every place `p` is drawn: `p` itself first, then its mirror images
    /// on the canvas, each place once.
    pub fn images(&self, p: Point) -> Images {
        let mut images = Images {
            items: [(0, p); 8],
            len: 1,
        };
        let on_canvas = p.0 >= 0 && p.1 >= 0 && p.0 < self.width && p.1 < self.height;
        if !on_canvas {
            return images;
        }
        for k in 1..self.maps.len() {
            if let Some(q) = self.image(k, p)
                && !images.items[..images.len].iter().any(|&(_, r)| r == q)
            {
                images.items[images.len] = (k, q);
                images.len += 1;
            }
        }
        images
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(s: Symmetry, w: u32, h: u32, p: Point) -> Vec<Point> {
        let m = s.mirror(w, h, None).unwrap();
        let mut v: Vec<Point> = m.images(p).iter().map(|(_, q)| q).collect();
        v.sort();
        v
    }

    #[test]
    fn one_axis_mirrors_across_the_middle() {
        let lr = Symmetry {
            left_right: true,
            ..Symmetry::default()
        };
        // Even width: the axis is the edge between 3 and 4.
        assert_eq!(places(lr, 8, 8, (1, 2)), vec![(1, 2), (6, 2)]);
        assert_eq!(places(lr, 8, 8, (3, 0)), vec![(3, 0), (4, 0)]);
        // Odd width: the axis runs through pixel 3, which maps to itself.
        assert_eq!(places(lr, 7, 7, (3, 5)), vec![(3, 5)]);
        assert_eq!(places(lr, 7, 7, (0, 5)), vec![(0, 5), (6, 5)]);
        let tb = Symmetry {
            top_bottom: true,
            ..Symmetry::default()
        };
        assert_eq!(places(tb, 8, 6, (2, 0)), vec![(2, 0), (2, 5)]);
    }

    #[test]
    fn axes_together_give_four_and_eight_places() {
        let both = Symmetry {
            left_right: true,
            top_bottom: true,
            ..Symmetry::default()
        };
        assert_eq!(
            places(both, 8, 8, (1, 2)),
            vec![(1, 2), (1, 5), (6, 2), (6, 5)]
        );
        let all = Symmetry {
            left_right: true,
            top_bottom: true,
            diagonal: true,
            antidiagonal: true,
            ..Symmetry::default()
        };
        assert_eq!(all.mirror(8, 8, None).unwrap().count(), 8);
        assert_eq!(places(all, 8, 8, (1, 2)).len(), 8);
        // One straight and one diagonal axis make all eight too.
        let two = Symmetry {
            left_right: true,
            diagonal: true,
            ..Symmetry::default()
        };
        assert_eq!(places(two, 8, 8, (1, 2)), places(all, 8, 8, (1, 2)));
        // On the diagonal, a pixel is its own image.
        let diag = Symmetry {
            diagonal: true,
            ..Symmetry::default()
        };
        assert_eq!(places(diag, 8, 8, (3, 3)), vec![(3, 3)]);
        assert_eq!(places(diag, 8, 8, (1, 5)), vec![(1, 5), (5, 1)]);
        let anti = Symmetry {
            antidiagonal: true,
            ..Symmetry::default()
        };
        assert_eq!(places(anti, 8, 8, (0, 0)), vec![(0, 0), (7, 7)]);
    }

    #[test]
    fn a_moved_centre_and_images_off_the_canvas() {
        let lr = Symmetry {
            left_right: true,
            centre: Some((4, 8)),
            ..Symmetry::default()
        };
        // The axis on the edge at x = 2.
        assert_eq!(places(lr, 8, 8, (0, 0)), vec![(0, 0), (3, 0)]);
        assert_eq!(places(lr, 8, 8, (6, 0)), vec![(6, 0)], "its image is off");
        // A centre too far out falls back to the middle.
        let far = Symmetry {
            centre: Some((40, 0)),
            ..lr
        };
        assert_eq!(far.centre_in((8, 8)), (8, 8));
        assert!(far.check(8, 8, None).is_err());
    }

    #[test]
    fn diagonals_need_matching_halves_and_per_tile_needs_tiles() {
        let wide = Symmetry {
            diagonal: true,
            ..Symmetry::default()
        };
        // 8 x 5: the middle is (4, 2.5), an edge and a pixel middle.
        assert!(wide.check(8, 5, None).is_err());
        assert!(wide.mirror(8, 5, None).is_none());
        assert!(wide.check(8, 6, None).is_ok());
        let tiles = Symmetry {
            left_right: true,
            per_tile: true,
            ..Symmetry::default()
        };
        assert!(tiles.check(16, 16, None).is_err());
        let grid = Grid {
            tile_width: 8,
            tile_height: 8,
        };
        let m = tiles.mirror(16, 16, Some(grid)).unwrap();
        let v: Vec<Point> = m.images((9, 3)).iter().map(|(_, q)| q).collect();
        assert_eq!(v, vec![(9, 3), (14, 3)], "mirrored inside its own tile");
    }

    #[test]
    fn descriptions_name_the_axes() {
        let s = Symmetry {
            left_right: true,
            top_bottom: true,
            centre: Some((7, 8)),
            ..Symmetry::default()
        };
        assert_eq!(
            s.describe(8, 8, None),
            "left-right and top-bottom, crossing at (3.5, 4)"
        );
        assert_eq!(Symmetry::default().describe(8, 8, None), "off");
    }
}
