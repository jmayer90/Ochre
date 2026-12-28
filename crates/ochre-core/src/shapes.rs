//! Which pixels a line, stroke, rectangle or ellipse covers.
//!
//! These functions only compute points; they may lie outside the canvas,
//! and the caller clips them. Each returns every covered pixel once, except
//! that a stroke which crosses itself covers the crossing twice.

/// A pixel position. May be negative or past the canvas edge.
pub type Point = (i32, i32);

/// A straight line from one pixel to another, both ends included
/// (Bresenham's algorithm).
pub fn line(from: Point, to: Point) -> Vec<Point> {
    let (mut x, mut y) = from;
    let dx = (to.0 - x).abs();
    let dy = -(to.1 - y).abs();
    let sx = if x < to.0 { 1 } else { -1 };
    let sy = if y < to.1 { 1 } else { -1 };
    let mut err = dx + dy;
    let mut out = Vec::with_capacity(dx.max(-dy) as usize + 1);
    loop {
        out.push((x, y));
        if (x, y) == to {
            return out;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// A freehand stroke through `points`, joined by straight lines.
///
/// With `pixel_perfect`, the corner pixel of every L-shaped step is
/// dropped, leaving a clean one-pixel line.
pub fn stroke(points: &[Point], pixel_perfect: bool) -> Vec<Point> {
    let mut path = PixelPath::new(pixel_perfect);
    for &p in points {
        path.extend_to(p, |_| {});
    }
    path.points
}

/// What [`PixelPath::extend_to`] did to the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathEvent {
    /// A pixel was added at the end.
    Added(Point),
    /// A pixel already in the path was dropped as an L-corner.
    Removed(Point),
}

/// A freehand path built a point at a time, as a hand draws it: each new
/// point is joined to the last by a straight line, and with pixel-perfect
/// on, L-corners are dropped as soon as the next pixel shows them to be
/// corners. Feeding it a stroke's points one by one gives exactly
/// [`stroke`] of all of them.
#[derive(Clone, Debug)]
pub struct PixelPath {
    pixel_perfect: bool,
    points: Vec<Point>,
}

impl PixelPath {
    pub fn new(pixel_perfect: bool) -> Self {
        Self {
            pixel_perfect,
            points: Vec::new(),
        }
    }

    /// The pixels of the path so far, in order.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    pub fn last(&self) -> Option<Point> {
        self.points.last().copied()
    }

    /// Extends the path to `to`, telling `on` about every pixel added or
    /// dropped, in order.
    pub fn extend_to(&mut self, to: Point, mut on: impl FnMut(PathEvent)) {
        let from = self.last().unwrap_or(to);
        for p in line(from, to) {
            if self.last() == Some(p) {
                continue;
            }
            self.points.push(p);
            on(PathEvent::Added(p));
            if self.pixel_perfect
                && let [.., a, b, c] = self.points[..]
                && is_l_corner(a, b, c)
            {
                let n = self.points.len();
                self.points.remove(n - 2);
                on(PathEvent::Removed(b));
            }
        }
    }
}

/// Whether `b` is the corner of an L-shaped step from `a` to `c`.
fn is_l_corner(a: Point, b: Point, c: Point) -> bool {
    let side_by_side = |p: Point, q: Point| (p.0 - q.0).abs() + (p.1 - q.1).abs() == 1;
    side_by_side(a, b) && side_by_side(b, c) && (a.0 - c.0).abs() == 1 && (a.1 - c.1).abs() == 1
}

/// The largest brush, in pixels across.
pub const MAX_BRUSH: u32 = 64;

/// The shape of a brush tip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TipShape {
    #[default]
    Round,
    Square,
}

impl TipShape {
    pub const NAMES: &[&str] = &["round", "square"];

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "round" => Some(Self::Round),
            "square" => Some(Self::Square),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::Square => "square",
        }
    }
}

/// The pixels a brush tip `size` pixels across covers, as offsets from the
/// pixel under the pointer. Odd sizes are centred; even sizes put the extra
/// pixel right and below. A round tip keeps the pixels whose centres lie
/// within a circle a quarter pixel smaller than the tip, which gives a 2x2
/// square, a plus at 3, and rounded blocks from 4 up.
pub fn tip(size: u32, shape: TipShape) -> Vec<Point> {
    let n = size.clamp(1, MAX_BRUSH) as i32;
    let start = -(n - 1) / 2;
    let half = n as f64 / 2.0;
    let radius = half - 0.25;
    let mut out = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let (dx, dy) = (i as f64 + 0.5 - half, j as f64 + 0.5 - half);
            if shape == TipShape::Square || dx * dx + dy * dy <= radius * radius {
                out.push((start + i, start + j));
            }
        }
    }
    out
}

/// Every pixel a brush `size` across covers when stamped at each of
/// `points`, each once, in the order first reached. Size 1 returns the
/// points unchanged.
pub fn brush(points: Vec<Point>, size: u32, shape: TipShape) -> Vec<Point> {
    if size <= 1 {
        return points;
    }
    let tip = tip(size, shape);
    let mut seen = std::collections::HashSet::with_capacity(points.len() * size as usize);
    let mut out = Vec::new();
    for (x, y) in points {
        for &(dx, dy) in &tip {
            let p = (x + dx, y + dy);
            if seen.insert(p) {
                out.push(p);
            }
        }
    }
    out
}

/// The end of a line from `from` towards `to`, snapped to the nearest clean
/// pixel angle: level, upright, 45°, or even steps of two by one either way.
pub fn snap_line(from: Point, to: Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if (dx, dy) == (0, 0) {
        return to;
    }
    let (sx, sy) = (if dx < 0 { -1 } else { 1 }, if dy < 0 { -1 } else { 1 });
    let angle = |x: f64, y: f64| y.atan2(x);
    let want = angle(dx.abs() as f64, dy.abs() as f64);
    let (ux, uy) = [(1, 0), (0, 1), (1, 1), (2, 1), (1, 2)]
        .into_iter()
        .min_by(|a, b| {
            let da = (angle(a.0 as f64, a.1 as f64) - want).abs();
            let db = (angle(b.0 as f64, b.1 as f64) - want).abs();
            da.total_cmp(&db)
        })
        .expect("candidates");
    let along = (dx.abs() * ux + dy.abs() * uy) as f64 / (ux * ux + uy * uy) as f64;
    let k = along.round() as i32;
    // Two-by-one lines end a pixel short each way, so every step is exactly
    // two pixels: (0, 0) to (5, 2) is three clean steps.
    let short = if ux + uy == 3 && k > 0 { 1 } else { 0 };
    (
        from.0 + sx * (ux * k - short),
        from.1 + sy * (uy * k - short),
    )
}

/// The box a shape tool draws when dragged from `from` to `to`, as
/// `(x, y, width, height)`: both pixels included; with `square`, as wide as
/// it is high (the longer side wins); with `centred`, `from` is the middle.
pub fn drag_box(from: Point, to: Point, square: bool, centred: bool) -> (i32, i32, u32, u32) {
    let (mut dx, mut dy) = (to.0 - from.0, to.1 - from.1);
    if square {
        let m = dx.abs().max(dy.abs());
        dx = if dx < 0 { -m } else { m };
        dy = if dy < 0 { -m } else { m };
    }
    let span = |start: i32, d: i32| {
        if centred {
            (start - d.abs(), 2 * d.unsigned_abs() + 1)
        } else {
            (start.min(start + d), d.unsigned_abs() + 1)
        }
    };
    let ((x, w), (y, h)) = (span(from.0, dx), span(from.1, dy));
    (x, y, w, h)
}

/// A shape drawn with a brush: the brush stamped along `outline`, plus
/// every pixel of `inside` when the shape is filled. Size 1 gives the shape
/// itself. Each pixel once.
pub fn brushed(
    outline: Vec<Point>,
    inside: Option<Vec<Point>>,
    size: u32,
    shape: TipShape,
) -> Vec<Point> {
    if size <= 1 {
        return inside.unwrap_or(outline);
    }
    let mut out = brush(outline, size, shape);
    if let Some(inside) = inside {
        let seen: std::collections::HashSet<Point> = out.iter().copied().collect();
        out.extend(inside.into_iter().filter(|p| !seen.contains(p)));
    }
    out
}

/// A rectangle `width` by `height` with its top-left corner at `(x, y)`.
pub fn rect(x: i32, y: i32, width: i32, height: i32, filled: bool) -> Vec<Point> {
    let (right, bottom) = (x + width - 1, y + height - 1);
    if filled || width <= 2 || height <= 2 {
        return (y..=bottom)
            .flat_map(|py| (x..=right).map(move |px| (px, py)))
            .collect();
    }
    let mut out = Vec::with_capacity(2 * (width + height) as usize);
    out.extend((x..=right).map(|px| (px, y)));
    for py in y + 1..bottom {
        out.push((x, py));
        out.push((right, py));
    }
    out.extend((x..=right).map(|px| (px, bottom)));
    out
}

/// The ellipse that fits a `width` by `height` box at `(x, y)`.
///
/// A pixel is inside when its centre is inside the ellipse. Every row and
/// column of the box gets at least its middle pixel, so thin ellipses still
/// reach the box's edges. The outline is the inside pixels that touch the
/// outside on a side, which gives a clean one-pixel edge.
pub fn ellipse(x: i32, y: i32, width: i32, height: i32, filled: bool) -> Vec<Point> {
    let spans = ellipse_spans(width.max(1) as usize, height.max(1) as usize);
    let mut out = Vec::new();
    for (r, &(left, right)) in spans.iter().enumerate() {
        let py = y + r as i32;
        // Pixels inside the row above and the row below, and not at this
        // row's ends, are not on the outline.
        let (mut lo, mut hi) = (left + 1, right - 1);
        for n in [r.wrapping_sub(1), r + 1] {
            match spans.get(n) {
                Some(&(l, rr)) => {
                    lo = lo.max(l);
                    hi = hi.min(rr);
                }
                None => (lo, hi) = (1, 0),
            }
        }
        for c in left..=right {
            if filled || c < lo || c > hi {
                out.push((x + c, py));
            }
        }
    }
    out
}

/// Each row's run of pixels, first and last column. Inside pixels of a row
/// form one run centred in the box, widest in the middle rows, so the
/// "middle pixel" rules come down to: the middle rows run the full width,
/// and a row with nothing inside gets its middle pixel or two.
fn ellipse_spans(w: usize, h: usize) -> Vec<(i32, i32)> {
    let (rx, ry) = (w as f64 / 2.0, h as f64 / 2.0);
    let inside = |c: usize, r: usize| {
        let dx = (c as f64 + 0.5 - rx) / rx;
        let dy = (r as f64 + 0.5 - ry) / ry;
        dx * dx + dy * dy <= 1.0 + 1e-9
    };
    let middle = |n: usize| {
        if n % 2 == 1 {
            (n / 2, n / 2)
        } else {
            (n / 2 - 1, n / 2)
        }
    };
    let (mid_c, mid_r) = (middle(w), middle(h));
    (0..h)
        .map(|r| {
            if r == mid_r.0 || r == mid_r.1 {
                return (0, w as i32 - 1);
            }
            // The leftmost inside column, by binary search over the left
            // half: inside is a run, so columns left of it are outside.
            let (mut lo, mut hi) = (0, mid_c.0 + 1);
            while lo < hi {
                let m = (lo + hi) / 2;
                if inside(m, r) {
                    hi = m;
                } else {
                    lo = m + 1;
                }
            }
            if lo > mid_c.0 || !inside(lo, r) {
                (mid_c.0 as i32, mid_c.1 as i32)
            } else {
                (lo as i32, (w - 1 - lo) as i32)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws points into a `w` by `h` picture of `#` and `.` for comparing
    /// against an expected picture. Panics on a point drawn twice.
    fn picture(points: &[Point], w: i32, h: i32) -> String {
        let mut grid = vec![vec!['.'; w as usize]; h as usize];
        for &(x, y) in points {
            let cell = &mut grid[y as usize][x as usize];
            assert_eq!(*cell, '.', "({x}, {y}) drawn twice");
            *cell = '#';
        }
        grid.into_iter()
            .map(|row| row.into_iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn expect(points: &[Point], w: i32, h: i32, expected: &str) {
        let expected: Vec<&str> = expected.split_whitespace().collect();
        assert_eq!(picture(points, w, h), expected.join("\n"));
    }

    #[test]
    fn single_point_line() {
        assert_eq!(line((2, 3), (2, 3)), vec![(2, 3)]);
    }

    #[test]
    fn two_to_one_line_has_even_steps() {
        expect(&line((0, 0), (5, 2)), 6, 3, "##.... ..##.. ....##");
        // Drawn backwards it covers the same pixels.
        let mut back = line((5, 2), (0, 0));
        back.sort();
        let mut fwd = line((0, 0), (5, 2));
        fwd.sort();
        assert_eq!(back, fwd);
    }

    #[test]
    fn steep_and_diagonal_lines() {
        expect(&line((0, 0), (1, 3)), 2, 4, "#. #. .# .#");
        expect(&line((3, 0), (0, 3)), 4, 4, "...# ..#. .#.. #...");
    }

    #[test]
    fn stroke_joins_without_repeating_corners() {
        expect(
            &stroke(&[(0, 0), (3, 0), (3, 2)], false),
            4,
            3,
            "#### ...# ...#",
        );
    }

    #[test]
    fn pixel_perfect_drops_l_corners() {
        // A hand-drawn staircase: right, down, right, down.
        let steps = [(0, 0), (1, 0), (1, 1), (2, 1), (2, 2)];
        expect(&stroke(&steps, false), 3, 3, "##. .## ..#");
        expect(&stroke(&steps, true), 3, 3, "#.. .#. ..#");
    }

    #[test]
    fn pixel_perfect_keeps_straight_runs() {
        let flat = [(0, 0), (4, 0)];
        assert_eq!(stroke(&flat, true).len(), 5);
    }

    #[test]
    fn a_path_fed_point_by_point_matches_the_stroke() {
        let samples = [
            (0, 0),
            (3, 1),
            (3, 1),
            (4, 4),
            (1, 6),
            (0, 6),
            (6, 0),
            (2, 3),
        ];
        for pp in [false, true] {
            let mut path = PixelPath::new(pp);
            let mut live: Vec<Point> = Vec::new();
            for &s in &samples {
                path.extend_to(s, |e| match e {
                    PathEvent::Added(p) => live.push(p),
                    PathEvent::Removed(p) => {
                        let at = live.iter().rposition(|&q| q == p).unwrap();
                        live.remove(at);
                    }
                });
            }
            assert_eq!(path.points(), &stroke(&samples, pp)[..]);
            assert_eq!(live, path.points());
        }
    }

    #[test]
    fn pixel_perfect_drops_corners_as_the_hand_moves() {
        let mut path = PixelPath::new(true);
        let mut events = Vec::new();
        for p in [(0, 0), (1, 0), (1, 1)] {
            path.extend_to(p, |e| events.push(e));
        }
        assert_eq!(
            events,
            [
                PathEvent::Added((0, 0)),
                PathEvent::Added((1, 0)),
                PathEvent::Added((1, 1)),
                PathEvent::Removed((1, 0)),
            ]
        );
    }

    #[test]
    fn round_tips() {
        let at = |size| {
            let t = tip(size, TipShape::Round);
            let o = -((size as i32 - 1) / 2);
            t.into_iter()
                .map(|(x, y)| (x - o, y - o))
                .collect::<Vec<_>>()
        };
        expect(&at(1), 1, 1, "#");
        expect(&at(2), 2, 2, "## ##");
        expect(&at(3), 3, 3, ".#. ### .#.");
        expect(&at(4), 4, 4, ".##. #### #### .##.");
        expect(&at(5), 5, 5, ".###. ##### ##### ##### .###.");
    }

    #[test]
    fn tips_centre_on_the_pointer() {
        assert!(tip(3, TipShape::Square).contains(&(-1, -1)));
        assert!(tip(3, TipShape::Square).contains(&(1, 1)));
        // Even sizes put the extra pixel right and below.
        assert_eq!(
            tip(2, TipShape::Square),
            vec![(0, 0), (1, 0), (0, 1), (1, 1)]
        );
        assert_eq!(tip(32, TipShape::Square).len(), 32 * 32);
        let round = tip(32, TipShape::Round);
        assert!(round.contains(&(-15, 0)) && round.contains(&(16, 0)));
        assert!(!round.contains(&(-15, -15)));
    }

    #[test]
    fn a_brush_covers_each_pixel_once() {
        let pts = brush(line((1, 1), (3, 1)), 3, TipShape::Square);
        expect(&pts, 5, 3, "##### ##### #####");
        let dot = brush(vec![(0, 0)], 1, TipShape::Round);
        assert_eq!(dot, vec![(0, 0)]);
    }

    #[test]
    fn lines_snap_to_clean_angles() {
        assert_eq!(snap_line((0, 0), (10, 1)), (10, 0));
        assert_eq!(snap_line((0, 0), (1, -9)), (0, -9));
        assert_eq!(
            snap_line((0, 0), (9, 8)),
            (9, 9),
            "45 degrees, the length kept"
        );
        assert_eq!(snap_line((5, 5), (-5, -4)), (-5, -5));
        assert_eq!(snap_line((0, 0), (10, 6)), (9, 4), "two across, one down");
        assert_eq!(snap_line((0, 0), (-3, 7)), (-2, 5), "one across, two down");
        assert_eq!(snap_line((2, 2), (2, 2)), (2, 2));
        expect(
            &line((0, 0), snap_line((0, 0), (5, 3))),
            6,
            3,
            "##.... ..##.. ....##",
        );
    }

    #[test]
    fn dragged_boxes() {
        assert_eq!(drag_box((5, 5), (2, 9), false, false), (2, 5, 4, 5));
        assert_eq!(drag_box((5, 5), (2, 9), true, false), (1, 5, 5, 5));
        assert_eq!(drag_box((5, 5), (7, 6), false, true), (3, 4, 5, 3));
        assert_eq!(drag_box((5, 5), (7, 6), true, true), (3, 3, 5, 5));
        assert_eq!(drag_box((5, 5), (5, 5), true, true), (5, 5, 1, 1));
    }

    #[test]
    fn rect_outline_and_fill() {
        expect(&rect(0, 0, 4, 3, false), 4, 3, "#### #..# ####");
        expect(&rect(1, 0, 2, 2, false), 4, 2, ".##. .##.");
        expect(&rect(0, 0, 3, 2, true), 3, 2, "### ###");
    }

    /// The first way Ochre drew ellipses, pixel by pixel: the reference
    /// the row-by-row way must match exactly.
    fn ellipse_by_pixels(w: i32, h: i32, filled: bool) -> Vec<Point> {
        let (w, h) = (w as usize, h as usize);
        let (rx, ry) = (w as f64 / 2.0, h as f64 / 2.0);
        let inside = |c: usize, r: usize| {
            let dx = (c as f64 + 0.5 - rx) / rx;
            let dy = (r as f64 + 0.5 - ry) / ry;
            dx * dx + dy * dy <= 1.0 + 1e-9
        };
        let middle = |n: usize| {
            if n % 2 == 1 {
                n / 2..=n / 2
            } else {
                n / 2 - 1..=n / 2
            }
        };
        let mut mask = vec![false; w * h];
        for r in 0..h {
            let mut any = false;
            for c in 0..w {
                if inside(c, r) {
                    mask[r * w + c] = true;
                    any = true;
                }
            }
            if !any {
                for c in middle(w) {
                    mask[r * w + c] = true;
                }
            }
        }
        for c in 0..w {
            if !(0..h).any(|r| inside(c, r)) {
                for r in middle(h) {
                    mask[r * w + c] = true;
                }
            }
        }
        let at = |c: isize, r: isize| {
            c >= 0
                && r >= 0
                && (c as usize) < w
                && (r as usize) < h
                && mask[r as usize * w + c as usize]
        };
        let mut out = Vec::new();
        for r in 0..h {
            for c in 0..w {
                if !mask[r * w + c] {
                    continue;
                }
                let (ci, ri) = (c as isize, r as isize);
                let edge = !at(ci - 1, ri) || !at(ci + 1, ri) || !at(ci, ri - 1) || !at(ci, ri + 1);
                if filled || edge {
                    out.push((c as i32, r as i32));
                }
            }
        }
        out
    }

    #[test]
    fn ellipses_match_the_pixel_by_pixel_reference() {
        let mut sizes: Vec<(i32, i32)> = (1..=40)
            .flat_map(|w| (1..=40).map(move |h| (w, h)))
            .collect();
        sizes.extend([(100, 3), (3, 100), (257, 129), (500, 500), (1000, 999)]);
        for (w, h) in sizes {
            for filled in [false, true] {
                assert_eq!(
                    ellipse(0, 0, w, h, filled),
                    ellipse_by_pixels(w, h, filled),
                    "{w}x{h} filled {filled}"
                );
            }
        }
    }

    #[test]
    fn small_circles() {
        expect(&ellipse(0, 0, 1, 1, false), 1, 1, "#");
        expect(&ellipse(0, 0, 2, 2, false), 2, 2, "## ##");
        expect(&ellipse(0, 0, 4, 4, true), 4, 4, ".##. #### #### .##.");
        expect(
            &ellipse(0, 0, 5, 5, true),
            5,
            5,
            ".###. ##### ##### ##### .###.",
        );
    }

    #[test]
    fn eight_pixel_circle_outline() {
        expect(
            &ellipse(0, 0, 8, 8, false),
            8,
            8,
            "..####.. .#....#. #......# #......# #......# #......# .#....#. ..####..",
        );
    }

    #[test]
    fn thin_ellipses_reach_their_box() {
        expect(
            &ellipse(0, 0, 2, 9, true),
            2,
            9,
            "## ## ## ## ## ## ## ## ##",
        );
        let wide = ellipse(0, 0, 12, 2, true);
        assert!(wide.contains(&(0, 0)) || wide.contains(&(0, 1)));
        assert!(wide.contains(&(11, 0)) || wide.contains(&(11, 1)));
    }

    #[test]
    fn ellipses_are_symmetric() {
        for (w, h) in [(7, 5), (10, 6), (16, 16), (3, 11)] {
            let pts = ellipse(0, 0, w, h, false);
            for &(x, y) in &pts {
                assert!(pts.contains(&(w - 1 - x, y)), "{w}x{h} mirror x");
                assert!(pts.contains(&(x, h - 1 - y)), "{w}x{h} mirror y");
            }
        }
    }
}
