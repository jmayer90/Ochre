//! Selections, and pixels lifted off a layer.
//!
//! A [`Mask`] says which canvas pixels are selected; while one exists,
//! drawing changes only those. A [`Clip`] holds pixels taken from a layer
//! (to move, flip, rotate, copy or paste them), with a hole wherever
//! nothing was taken.

use crate::Bounds;

/// A straight run of pixel edges, from one canvas corner to another.
pub type Run = ((i32, i32), (i32, i32));

/// A set of canvas pixels, one bit each, row by row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    width: u32,
    height: u32,
    bits: Vec<u64>,
}

impl Mask {
    pub fn empty(width: u32, height: u32) -> Self {
        let cells = width as usize * height as usize;
        Self {
            width,
            height,
            bits: vec![0; cells.div_ceil(64)],
        }
    }

    /// Every pixel of the canvas.
    pub fn full(width: u32, height: u32) -> Self {
        let mut mask = Self::empty(width, height);
        mask.bits.fill(u64::MAX);
        mask.trim();
        mask
    }

    /// The pixels of `rect` that lie on the canvas.
    pub fn rect(width: u32, height: u32, rect: Bounds) -> Self {
        let mut mask = Self::empty(width, height);
        let x0 = rect.x.max(0);
        let y0 = rect.y.max(0);
        let x1 = (rect.x + rect.width as i32).min(width as i32);
        let y1 = (rect.y + rect.height as i32).min(height as i32);
        for y in y0..y1 {
            for x in x0..x1 {
                mask.set(mask.index(x, y), true);
            }
        }
        mask
    }

    /// The pixels for which `selected(index)` is true.
    pub fn from_fn(width: u32, height: u32, selected: impl Fn(usize) -> bool) -> Self {
        let mut mask = Self::empty(width, height);
        for i in 0..width as usize * height as usize {
            if selected(i) {
                mask.set(i, true);
            }
        }
        mask
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn index(&self, x: i32, y: i32) -> usize {
        y as usize * self.width as usize + x as usize
    }

    /// Whether the pixel at this row-major index is selected.
    pub fn has(&self, i: usize) -> bool {
        self.bits[i / 64] & (1 << (i % 64)) != 0
    }

    /// Whether the pixel at (x, y) is selected; nothing off the canvas is.
    pub fn get(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && (x as u32) < self.width
            && (y as u32) < self.height
            && self.has(self.index(x, y))
    }

    pub fn set(&mut self, i: usize, on: bool) {
        if on {
            self.bits[i / 64] |= 1 << (i % 64);
        } else {
            self.bits[i / 64] &= !(1 << (i % 64));
        }
    }

    /// How many pixels are selected.
    pub fn count(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|&w| w == 0)
    }

    /// The smallest rectangle around the selected pixels.
    pub fn bounds(&self) -> Option<Bounds> {
        let w = self.width as usize;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for (word, &bits) in self.bits.iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let first = word * 64 + bits.trailing_zeros() as usize;
            let last = word * 64 + 63 - bits.leading_zeros() as usize;
            y0 = y0.min(first / w);
            y1 = y1.max(last / w);
            if first / w == last / w {
                x0 = x0.min(first % w);
                x1 = x1.max(last % w);
            } else {
                // The word runs over a row's end: check each bit.
                let mut b = bits;
                while b != 0 {
                    let i = word * 64 + b.trailing_zeros() as usize;
                    x0 = x0.min(i % w);
                    x1 = x1.max(i % w);
                    b &= b - 1;
                }
            }
        }
        (y0 != usize::MAX).then(|| Bounds {
            x: x0 as i32,
            y: y0 as i32,
            width: (x1 - x0 + 1) as u32,
            height: (y1 - y0 + 1) as u32,
        })
    }

    /// Whether the selected pixels fill their bounding rectangle exactly.
    pub fn is_rectangle(&self) -> bool {
        self.bounds()
            .is_some_and(|b| b.width as usize * b.height as usize == self.count())
    }

    /// The selected pixels' indices, in order.
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits.iter().enumerate().flat_map(|(word, &bits)| {
            let mut b = bits;
            std::iter::from_fn(move || {
                (b != 0).then(|| {
                    let i = word * 64 + b.trailing_zeros() as usize;
                    b &= b - 1;
                    i
                })
            })
        })
    }

    pub fn add(&mut self, other: &Mask) {
        for (a, b) in self.bits.iter_mut().zip(&other.bits) {
            *a |= b;
        }
    }

    pub fn subtract(&mut self, other: &Mask) {
        for (a, b) in self.bits.iter_mut().zip(&other.bits) {
            *a &= !b;
        }
    }

    pub fn invert(&mut self) {
        for a in &mut self.bits {
            *a = !*a;
        }
        self.trim();
    }

    /// Clears the bits past the last pixel.
    fn trim(&mut self) {
        let cells = self.width as usize * self.height as usize;
        if !cells.is_multiple_of(64)
            && let Some(last) = self.bits.last_mut()
        {
            *last &= (1u64 << (cells % 64)) - 1;
        }
    }

    /// The outline of the selection, as runs of pixel edges: each is a
    /// start and end corner, in canvas pixels. Level runs come first.
    pub fn outline(&self) -> Vec<Run> {
        let Some(b) = self.bounds() else {
            return Vec::new();
        };
        let (x0, y0) = (b.x, b.y);
        let (x1, y1) = (b.x + b.width as i32, b.y + b.height as i32);
        if self.is_rectangle() {
            return vec![
                ((x0, y0), (x1, y0)),
                ((x0, y1), (x1, y1)),
                ((x0, y0), (x0, y1)),
                ((x1, y0), (x1, y1)),
            ];
        }
        // The bounding box's rows as words, with an empty column either
        // side and an empty row above and below, so every edge is a change
        // between neighbouring bits or rows.
        let (bx, by) = (b.x as usize, b.y as usize);
        let (bw, bh) = (b.width as usize, b.height as usize);
        let words = (bw + 2).div_ceil(64);
        let mut rows = vec![0u64; words * (bh + 2)];
        for j in 0..bh {
            let row = &mut rows[(j + 1) * words..(j + 2) * words];
            let start = (by + j) * self.width as usize + bx;
            for k in 0..bw.div_ceil(64) {
                let mut word = self.word_at(start + 64 * k);
                let left = bw - 64 * k;
                if left < 64 {
                    word &= (1 << left) - 1;
                }
                // One column to the right, for the empty column on the left.
                row[k] |= word << 1;
                if k + 1 < words {
                    row[k + 1] |= word >> 63;
                }
            }
        }
        let row = |j: usize| &rows[j * words..(j + 1) * words];
        let x_of = |i: usize| (bx + i) as i32 - 1;
        let mut runs = Vec::new();
        let mut edges = vec![0u64; words];
        // Edges along the top of each row: where the row above differs.
        for j in 0..=bh {
            for (e, (a, b)) in edges.iter_mut().zip(row(j).iter().zip(row(j + 1))) {
                *e = a ^ b;
            }
            let y = (by + j) as i32;
            let mut start = 0;
            changes(&edges, |i, on| {
                if on {
                    start = i;
                } else {
                    runs.push(((x_of(start), y), (x_of(i), y)));
                }
            });
        }
        // Edges along the left of each pixel: where the pixel to its left
        // differs. A column's run starts where such an edge appears going
        // down and ends where it goes.
        let mut above = vec![0u64; words];
        let mut open = vec![0i32; bw + 2];
        for j in 1..=bh + 1 {
            let mut carry = 0;
            for (e, &w) in edges.iter_mut().zip(row(j)) {
                *e = w ^ ((w << 1) | carry);
                carry = w >> 63;
            }
            let y = (by + j) as i32 - 1;
            for k in 0..words {
                let (now, before) = (edges[k], above[k]);
                each_bit(now & !before, |b| open[64 * k + b] = y);
                each_bit(before & !now, |b| {
                    let i = 64 * k + b;
                    runs.push(((x_of(i), open[i]), (x_of(i), y)));
                });
            }
            std::mem::swap(&mut above, &mut edges);
        }
        runs
    }

    /// The 64 bits from bit `start` on (zeros past the end).
    fn word_at(&self, start: usize) -> u64 {
        let (q, r) = (start / 64, start % 64);
        let low = self.bits.get(q).copied().unwrap_or(0) >> r;
        if r == 0 {
            return low;
        }
        low | (self.bits.get(q + 1).copied().unwrap_or(0) << (64 - r))
    }
}

/// Calls `f` with each set bit's position in `word`, lowest first.
fn each_bit(mut word: u64, mut f: impl FnMut(usize)) {
    while word != 0 {
        f(word.trailing_zeros() as usize);
        word &= word - 1;
    }
}

/// Walks the bits of `words` (which start and end with a clear bit) and
/// calls `f(i, true)` where a run of set bits starts and `f(i, false)`
/// just past where it ends, in order.
fn changes(words: &[u64], mut f: impl FnMut(usize, bool)) {
    let mut carry = 0;
    for (k, &w) in words.iter().enumerate() {
        let before = (w << 1) | carry;
        carry = w >> 63;
        let (starts, ends) = (w & !before, before & !w);
        let mut both = starts | ends;
        while both != 0 {
            let b = both.trailing_zeros() as usize;
            f(64 * k + b, starts & (1 << b) != 0);
            both &= both - 1;
        }
    }
}

/// Pixels taken from a layer: a rectangle placed on the canvas, with
/// `None` wherever nothing was taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Option<u8>>,
}

impl Clip {
    /// The pixel at canvas point (x, y), if the clip has one there.
    pub fn at(&self, x: i32, y: i32) -> Option<u8> {
        let (cx, cy) = (x - self.x, y - self.y);
        if cx < 0 || cy < 0 || cx >= self.width as i32 || cy >= self.height as i32 {
            return None;
        }
        self.pixels[cy as usize * self.width as usize + cx as usize]
    }

    /// The taken pixels as canvas points with their values.
    pub fn points(&self) -> impl Iterator<Item = (i32, i32, u8)> + '_ {
        let w = self.width as usize;
        self.pixels.iter().enumerate().filter_map(move |(i, p)| {
            p.map(|v| (self.x + (i % w) as i32, self.y + (i / w) as i32, v))
        })
    }

    pub fn flip_horizontal(&mut self) {
        let w = self.width as usize;
        for row in self.pixels.chunks_mut(w) {
            row.reverse();
        }
    }

    pub fn flip_vertical(&mut self) {
        let w = self.width as usize;
        let h = self.height as usize;
        for y in 0..h / 2 {
            let (top, bottom) = self.pixels.split_at_mut((h - 1 - y) * w);
            top[y * w..(y + 1) * w].swap_with_slice(&mut bottom[..w]);
        }
    }

    /// A quarter turn clockwise about the clip's middle. When the sides
    /// differ by an odd number the middle is half a pixel out, rounded
    /// towards the old corner, so that four turns come back exactly.
    pub fn rotate_clockwise(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = vec![None; w * h];
        // The new clip is h wide and w high; old (x, y) goes to (h-1-y, x).
        for y in 0..h {
            for x in 0..w {
                out[x * h + (h - 1 - y)] = self.pixels[y * w + x];
            }
        }
        self.x += (w as i32 - h as i32) / 2;
        self.y += (h as i32 - w as i32) / 2;
        self.width = h as u32;
        self.height = w as u32;
        self.pixels = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Bounds {
        Bounds {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn masks_count_bound_and_combine() {
        let mut m = Mask::rect(10, 7, rect(2, 1, 3, 2));
        assert_eq!(m.count(), 6);
        assert_eq!(m.bounds(), Some(rect(2, 1, 3, 2)));
        assert!(m.is_rectangle());
        m.add(&Mask::rect(10, 7, rect(8, 5, 5, 5)));
        assert_eq!(m.count(), 6 + 4, "clipped to the canvas");
        assert_eq!(m.bounds(), Some(rect(2, 1, 8, 6)));
        assert!(!m.is_rectangle());
        m.subtract(&Mask::rect(10, 7, rect(0, 0, 10, 4)));
        assert_eq!(m.bounds(), Some(rect(8, 5, 2, 2)));
        m.invert();
        assert_eq!(m.count(), 70 - 4);
        assert!(!m.get(8, 5) && m.get(0, 0) && !m.get(-1, 0) && !m.get(10, 0));
        assert_eq!(Mask::full(10, 7).count(), 70);
        assert!(Mask::empty(3, 3).bounds().is_none());
        let idx: Vec<usize> = Mask::rect(4, 4, rect(1, 1, 2, 1)).indices().collect();
        assert_eq!(idx, [5, 6]);
    }

    #[test]
    fn bounds_across_word_ends() {
        // 7 wide: words of 64 bits run over many rows.
        let m = Mask::from_fn(7, 20, |i| i == 62 || i == 65 || i == 130);
        // (6, 8), (2, 9) and (4, 18).
        assert_eq!(m.bounds(), Some(rect(2, 8, 5, 11)));
    }

    /// The outline worked out pixel by pixel, to check the fast one.
    fn slow_outline(m: &Mask) -> Vec<Run> {
        let b = m.bounds().unwrap();
        let (x0, y0) = (b.x, b.y);
        let (x1, y1) = (b.x + b.width as i32, b.y + b.height as i32);
        let this = m;
        let mut runs = Vec::new();
        // Edges along the top of row y: where the pixel above differs.
        for y in y0..=y1 {
            let mut start = None;
            for x in x0..=x1 {
                let edge = x < x1 && this.get(x, y) != this.get(x, y - 1);
                match (edge, start) {
                    (true, None) => start = Some(x),
                    (false, Some(s)) => {
                        runs.push(((s, y), (x, y)));
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        // Edges along the left of column x.
        for x in x0..=x1 {
            let mut start = None;
            for y in y0..=y1 {
                let edge = y < y1 && this.get(x, y) != this.get(x - 1, y);
                match (edge, start) {
                    (true, None) => start = Some(y),
                    (false, Some(s)) => {
                        runs.push(((x, s), (x, y)));
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        runs
    }

    #[test]
    fn fast_outlines_match_slow_ones() {
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 16
        };
        for (w, h, density) in [
            (5, 4, 2),
            (63, 3, 3),
            (64, 5, 2),
            (65, 7, 4),
            (130, 9, 3),
            (200, 3, 9),
        ] {
            for _ in 0..20 {
                let bits: Vec<bool> = (0..w * h).map(|_| next() % density == 0).collect();
                let m = Mask::from_fn(w, h, |i| bits[i]);
                if m.is_empty() || m.is_rectangle() {
                    continue;
                }
                let mut fast = m.outline();
                let mut slow = slow_outline(&m);
                fast.sort_unstable();
                slow.sort_unstable();
                assert_eq!(fast, slow, "{w}x{h}");
            }
        }
    }

    #[test]
    fn outlines() {
        let square = Mask::rect(5, 5, rect(1, 1, 2, 2));
        assert_eq!(square.outline().len(), 4);
        // An L of three pixels: (0,0), (0,1), (1,1).
        let l = Mask::from_fn(3, 3, |i| [0, 3, 4].contains(&i));
        let runs = l.outline();
        let length: i32 = runs
            .iter()
            .map(|((x0, y0), (x1, y1))| (x1 - x0).abs() + (y1 - y0).abs())
            .sum();
        assert_eq!(length, 8, "the L's perimeter");
    }

    fn clip() -> Clip {
        // 3 wide, 2 high: 1 2 3 / 4 5 _
        Clip {
            x: 10,
            y: 20,
            width: 3,
            height: 2,
            pixels: vec![Some(1), Some(2), Some(3), Some(4), Some(5), None],
        }
    }

    #[test]
    fn clips_flip_and_turn() {
        let mut c = clip();
        c.flip_horizontal();
        assert_eq!(
            c.pixels,
            [Some(3), Some(2), Some(1), None, Some(5), Some(4)]
        );
        let mut c = clip();
        c.flip_vertical();
        assert_eq!(
            c.pixels,
            [Some(4), Some(5), None, Some(1), Some(2), Some(3)]
        );
        let mut c = clip();
        c.rotate_clockwise();
        assert_eq!((c.width, c.height), (2, 3));
        // Rows of the turned clip: 4 1 / 5 2 / _ 3.
        assert_eq!(
            c.pixels,
            [Some(4), Some(1), Some(5), Some(2), None, Some(3)]
        );
        assert_eq!((c.x, c.y), (10, 20), "turned about its middle");
        assert_eq!(c.at(11, 20), Some(1));
        let mut wide = Clip {
            x: 0,
            y: 0,
            width: 6,
            height: 2,
            pixels: vec![None; 12],
        };
        wide.rotate_clockwise();
        assert_eq!((wide.x, wide.y, wide.width, wide.height), (2, -2, 2, 6));
        assert_eq!(c.points().count(), 5);
        for _ in 0..3 {
            c.rotate_clockwise();
        }
        assert_eq!(c, clip(), "four turns come back");
    }
}
