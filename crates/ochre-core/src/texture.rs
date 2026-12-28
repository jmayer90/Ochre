//! Texture for drawing: density (a share of the pixels),
//! scatter (dabs moved a little) and dither (an ordered pattern of two
//! colours). Every choice is worked out from the pixel's place and a seed,
//! never from the order pixels are drawn in, so a command repeats exactly,
//! a stroke by hand looks the same as the same stroke sent as a command,
//! and dither patterns line up with the canvas so separate strokes join
//! without a seam.

use crate::shapes::Point;

/// The most a dab may be moved by scatter, in pixels either way.
pub const MAX_SCATTER: u32 = 32;

/// A dither pattern: which pixels take the drawing colour; the rest take
/// the other colour, or are left alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pattern {
    /// Every other pixel, like a chessboard: half and half.
    #[default]
    Checker,
    /// One pixel in four, staggered row to row.
    Quarter,
    /// Three pixels in four: the quarter pattern the other way round.
    ThreeQuarters,
    /// One pixel in eight, staggered.
    Eighth,
    /// Every other row.
    Rows,
    /// Every other column.
    Columns,
    /// Diagonal lines, one pixel in four, running down to the right.
    Diagonal,
}

impl Pattern {
    pub const NAMES: &'static [&'static str] = &[
        "checker",
        "quarter",
        "three_quarters",
        "eighth",
        "rows",
        "columns",
        "diagonal",
    ];
    const ALL: [Pattern; 7] = [
        Pattern::Checker,
        Pattern::Quarter,
        Pattern::ThreeQuarters,
        Pattern::Eighth,
        Pattern::Rows,
        Pattern::Columns,
        Pattern::Diagonal,
    ];

    pub fn parse(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .position(|n| *n == name)
            .map(|i| Self::ALL[i])
    }

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    /// Every pattern, in the order of [`Self::NAMES`].
    pub fn all() -> [Pattern; 7] {
        Self::ALL
    }

    /// Whether canvas pixel (x, y) takes the drawing colour.
    pub fn on(self, x: i32, y: i32) -> bool {
        let (x, y) = (x.rem_euclid(8), y.rem_euclid(8));
        match self {
            Pattern::Checker => (x + y) % 2 == 0,
            Pattern::Quarter => y % 2 == 0 && (x + y / 2) % 2 == 0,
            Pattern::ThreeQuarters => !(y % 2 == 0 && (x + y / 2) % 2 == 0),
            Pattern::Eighth => y % 2 == 0 && (x + y) % 4 == 0,
            Pattern::Rows => y % 2 == 0,
            Pattern::Columns => x % 2 == 0,
            Pattern::Diagonal => (x - y).rem_euclid(4) == 0,
        }
    }
}

/// A dither: the pattern, and the colour its other pixels take (`None`
/// leaves them as they are).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dither {
    pub pattern: Pattern,
    pub other: Option<u8>,
}

/// How a drawing is broken up. The default draws every pixel, as before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texture {
    /// In percent, 1 to 100: the share of pixels drawn.
    pub density: u32,
    /// In pixels, 0 to [`MAX_SCATTER`]: how far each dab may wander.
    pub scatter: u32,
    /// Picks which pixels density keeps and where scatter moves each dab;
    /// the same seed gives the same result.
    pub seed: u32,
    pub dither: Option<Dither>,
}

impl Default for Texture {
    fn default() -> Self {
        Self {
            density: 100,
            scatter: 0,
            seed: 0,
            dither: None,
        }
    }
}

impl Texture {
    /// Whether this texture changes anything.
    pub fn is_plain(&self) -> bool {
        self.density >= 100 && self.scatter == 0 && self.dither.is_none()
    }

    /// The colour pixel (x, y) takes when drawn in `color`, or `None` to
    /// leave it alone.
    pub fn color_at(&self, x: i32, y: i32, color: u8) -> Option<u8> {
        if self.density < 100 && hash(x, y, self.seed) % 100 >= self.density {
            return None;
        }
        match self.dither {
            Some(d) if !d.pattern.on(x, y) => d.other,
            _ => Some(color),
        }
    }

    /// Whether pixel (x, y) is drawn at all: kept by density and, with a
    /// dither, on the pattern or given the other colour. For shading,
    /// which has no colour of its own.
    pub fn keeps(&self, x: i32, y: i32) -> bool {
        self.color_at(x, y, 0).is_some()
    }

    /// Where a dab meant for `p` lands.
    pub fn scattered(&self, p: Point) -> Point {
        if self.scatter == 0 {
            return p;
        }
        let span = self.scatter * 2 + 1;
        let h = hash(p.0, p.1, self.seed ^ 0x5bd1_e995);
        let dx = (h % span) as i32 - self.scatter as i32;
        let dy = ((h / span) % span) as i32 - self.scatter as i32;
        (p.0 + dx, p.1 + dy)
    }

    /// Every dab of a path moved by scatter.
    pub fn scatter_all(&self, points: Vec<Point>) -> Vec<Point> {
        if self.scatter == 0 {
            return points;
        }
        points.into_iter().map(|p| self.scattered(p)).collect()
    }

    /// The texture's settings in words, or nothing when plain.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.density < 100 {
            parts.push(format!("density {}%", self.density));
        }
        if self.scatter > 0 {
            parts.push(format!("scatter {}", self.scatter));
        }
        if let Some(d) = self.dither {
            parts.push(format!(
                "dither {}{}",
                d.pattern.name().replace('_', " "),
                match d.other {
                    Some(c) => format!(" with colour {c}"),
                    None => String::new(),
                }
            ));
        }
        parts.join(", ")
    }
}

/// A well-mixed number from a pixel's place and a seed.
fn hash(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32 as u64) | ((y as u32 as u64) << 32);
    h ^= (seed as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    // splitmix64's finaliser.
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (h ^ (h >> 31)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(p: Pattern) -> usize {
        (0..8)
            .flat_map(|y| (0..8).map(move |x| (x, y)))
            .filter(|&(x, y)| p.on(x, y))
            .count()
    }

    #[test]
    fn patterns_cover_their_share() {
        assert_eq!(share(Pattern::Checker), 32);
        assert_eq!(share(Pattern::Quarter), 16);
        assert_eq!(share(Pattern::ThreeQuarters), 48);
        assert_eq!(share(Pattern::Eighth), 8);
        assert_eq!(share(Pattern::Rows), 32);
        assert_eq!(share(Pattern::Columns), 32);
        assert_eq!(share(Pattern::Diagonal), 16);
        for p in Pattern::all() {
            assert_eq!(Pattern::parse(p.name()), Some(p));
        }
    }

    #[test]
    fn patterns_repeat_across_the_canvas_and_below_zero() {
        for p in Pattern::all() {
            for (x, y) in [(0, 0), (3, 5), (7, 1)] {
                assert_eq!(p.on(x, y), p.on(x + 8, y + 16), "{p:?}");
                assert_eq!(p.on(x, y), p.on(x - 8, y - 8), "{p:?}");
            }
        }
    }

    #[test]
    fn density_keeps_about_its_share_and_repeats() {
        let t = Texture {
            density: 30,
            seed: 7,
            ..Texture::default()
        };
        let kept = (0..100)
            .flat_map(|y| (0..100).map(move |x| (x, y)))
            .filter(|&(x, y)| t.keeps(x, y))
            .count();
        assert!((2700..3300).contains(&kept), "{kept}");
        assert_eq!(t.color_at(12, 34, 5), t.color_at(12, 34, 5));
        let other = Texture { seed: 8, ..t };
        let same = (0..100)
            .filter(|&x| t.keeps(x, 0) == other.keeps(x, 0))
            .count();
        assert!(same < 90, "another seed picks other pixels");
    }

    #[test]
    fn scatter_stays_within_reach() {
        let t = Texture {
            scatter: 3,
            seed: 1,
            ..Texture::default()
        };
        let mut moved = 0;
        for x in 0..200 {
            let (nx, ny) = t.scattered((x, 10));
            assert!((nx - x).abs() <= 3 && (ny - 10).abs() <= 3);
            moved += usize::from((nx, ny) != (x, 10));
        }
        assert!(moved > 150);
        assert_eq!(Texture::default().scattered((4, 4)), (4, 4));
    }

    #[test]
    fn dither_gives_the_other_colour_or_leaves_pixels() {
        let mut t = Texture {
            dither: Some(Dither {
                pattern: Pattern::Checker,
                other: Some(9),
            }),
            ..Texture::default()
        };
        assert_eq!(t.color_at(0, 0, 3), Some(3));
        assert_eq!(t.color_at(1, 0, 3), Some(9));
        t.dither = Some(Dither {
            pattern: Pattern::Checker,
            other: None,
        });
        assert_eq!(t.color_at(1, 0, 3), None);
        assert_eq!(t.describe(), "dither checker");
    }
}
