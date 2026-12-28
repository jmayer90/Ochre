//! Colours and palettes.
//!
//! Every pixel in an Ochre document is an index into its palette, so a
//! picture can only ever contain palette colours.

use crate::Error;

/// An 8-bit-per-channel colour with alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Rgba = Rgba::new(0, 0, 0, 0);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn opaque(r: u8, g: u8, b: u8) -> Self {
        Self::new(r, g, b, 255)
    }

    /// Parses `#rrggbb` or `#rrggbbaa`; the `#` is optional.
    pub fn parse_hex(text: &str) -> Result<Self, Error> {
        let digits = text.strip_prefix('#').unwrap_or(text);
        let bad = || {
            Error::invalid(format!(
                "\"{text}\" is not a colour; use #rrggbb or #rrggbbaa"
            ))
        };
        if !(digits.len() == 6 || digits.len() == 8) || !digits.is_ascii() {
            return Err(bad());
        }
        let channel = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).map_err(|_| bad());
        let alpha = if digits.len() == 8 { channel(6)? } else { 255 };
        Ok(Self::new(channel(0)?, channel(2)?, channel(4)?, alpha))
    }

    /// Hue (0 to 360), saturation and value (0 to 1).
    pub fn hsv(self) -> (f32, f32, f32) {
        let [r, g, b] = [self.r, self.g, self.b].map(|c| c as f32 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let hue = if delta == 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / delta).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / delta + 2.0)
        } else {
            60.0 * ((r - g) / delta + 4.0)
        };
        let saturation = if max == 0.0 { 0.0 } else { delta / max };
        (hue, saturation, max)
    }

    /// The colour with this hue (degrees), saturation and value (0 to 1).
    pub fn from_hsv(hue: f32, saturation: f32, value: f32, alpha: u8) -> Self {
        let h = hue.rem_euclid(360.0) / 60.0;
        let (s, v) = (saturation.clamp(0.0, 1.0), value.clamp(0.0, 1.0));
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        let to = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
        Self::new(to(r), to(g), to(b), alpha)
    }

    /// How light the colour looks, 0 to 1 (Rec. 709 weights).
    pub fn lightness(self) -> f32 {
        (0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32) / 255.0
    }

    /// `#rrggbb`, or `#rrggbbaa` when not fully opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }
}

/// The most in-between colours one gradient adds.
pub const MAX_GRADIENT_STEPS: u32 = 32;

/// A colour in OKLab: perceptual lightness `l` (0 to 1) and the two colour
/// axes, so that steps of equal size look about equally far apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

fn to_linear(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

impl Oklab {
    /// Björn Ottosson's OKLab, from sRGB (alpha is left out).
    pub fn from_rgba(c: Rgba) -> Self {
        let (r, g, b) = (to_linear(c.r), to_linear(c.g), to_linear(c.b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Self {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    /// Back to sRGB with this alpha; colours outside sRGB are clamped.
    pub fn to_rgba(self, alpha: u8) -> Rgba {
        let l = (self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b).powi(3);
        let m = (self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b).powi(3);
        let s = (self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b).powi(3);
        Rgba::new(
            from_linear(4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s),
            from_linear(-1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s),
            from_linear(-0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s),
            alpha,
        )
    }

    /// Chroma (how colourful) and hue in degrees.
    fn polar(self) -> (f32, f32) {
        (
            self.a.hypot(self.b),
            self.b.atan2(self.a).to_degrees().rem_euclid(360.0),
        )
    }

    fn from_polar(l: f32, chroma: f32, hue: f32) -> Self {
        let h = hue.to_radians();
        Self {
            l,
            a: chroma * h.cos(),
            b: chroma * h.sin(),
        }
    }
}

/// OKLab hues that shadows and lights lean toward when a ramp is hue
/// shifted: blue-violet and warm yellow.
const SHADOW_HUE: f32 = 280.0;
const LIGHT_HUE: f32 = 95.0;

/// Turns `hue` toward `target` by up to `by` degrees, the short way round.
fn turn_toward(hue: f32, target: f32, by: f32) -> f32 {
    let gap = (target - hue + 540.0).rem_euclid(360.0) - 180.0;
    hue + gap.clamp(-by, by)
}

/// `steps` colours between `from` and `to` (neither included), evenly
/// spaced in OKLab, with alpha mixed in a straight line. `hue_shift`, 0 to
/// 100, bends them the way pixel artists bend ramps: colours on the darker
/// half lean toward blue-violet and those on the lighter half toward
/// yellow, most a quarter of the way in from each end (up to 45 degrees of
/// hue at 100), and a little colour of that hue is added so greys lean
/// too.
pub fn gradient(from: Rgba, to: Rgba, steps: u32, hue_shift: u32) -> Vec<Rgba> {
    let (a, b) = (Oklab::from_rgba(from), Oklab::from_rgba(to));
    let shift = hue_shift.min(100) as f32 / 100.0;
    // Which way is darker: t counts from the dark end to the light one.
    let dark_first = a.l <= b.l;
    (1..=steps)
        .map(|k| {
            let t = k as f32 / (steps + 1) as f32;
            let mix = Oklab {
                l: a.l + (b.l - a.l) * t,
                a: a.a + (b.a - a.a) * t,
                b: a.b + (b.b - a.b) * t,
            };
            let alpha = from.a as f32 + (to.a as f32 - from.a as f32) * t;
            let alpha = alpha.round().clamp(0.0, 255.0) as u8;
            if shift == 0.0 {
                return mix.to_rgba(alpha);
            }
            let up = if dark_first { t } else { 1.0 - t };
            // Positive on the dark half, negative on the light half, zero
            // at both ends and in the middle.
            let lean = (std::f32::consts::TAU * up).sin();
            let (chroma, hue) = mix.polar();
            let target = if lean > 0.0 { SHADOW_HUE } else { LIGHT_HUE };
            let hue = turn_toward(hue, target, 45.0 * shift * lean.abs());
            let turned = Oklab::from_polar(mix.l, chroma, hue);
            // A nudge toward the target too, so greys (which have no hue to
            // turn) lean as well.
            let nudge = Oklab::from_polar(0.0, 0.04 * shift * lean.abs(), target);
            Oklab {
                l: mix.l,
                a: turned.a + nudge.a,
                b: turned.b + nudge.b,
            }
            .to_rgba(alpha)
        })
        .collect()
}

/// The most colours a palette can hold: one byte per pixel.
pub const MAX_COLORS: usize = 256;

/// The names of the palettes a new document can start from. Ochre makes
/// all of them itself; other palettes come in as files.
pub const PRESETS: &[&str] = &[
    "starter",
    "black_and_white",
    "greys_4",
    "greys_16",
    "ramps_48",
];

/// A run of neighbouring palette colours from dark to light, `start` to
/// `end` inclusive, which the shading pen steps along.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ramp {
    pub start: u8,
    pub end: u8,
}

impl Ramp {
    pub fn contains(self, index: u8) -> bool {
        (self.start..=self.end).contains(&index)
    }
}

/// An ordered list of 1 to 256 colours, and its ramps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    colors: Vec<Rgba>,
    /// In order, never overlapping, each at least two colours long.
    ramps: Vec<Ramp>,
}

impl Palette {
    /// The colour nearest `rgba` (alpha counted like the others; any two
    /// fully transparent colours are the same), and whether it is exact.
    pub fn nearest(&self, [r, g, b, a]: [u8; 4]) -> (u8, bool) {
        let distance = |c: &Rgba| -> u32 {
            if a == 0 && c.a == 0 {
                return 0;
            }
            let d = |x: u8, y: u8| (x as i32 - y as i32).pow(2) as u32;
            d(r, c.r) + d(g, c.g) + d(b, c.b) + d(a, c.a)
        };
        let (index, best) = self
            .colors()
            .iter()
            .enumerate()
            .map(|(i, c)| (i as u8, distance(c)))
            .min_by_key(|&(_, d)| d)
            .unwrap_or((0, u32::MAX));
        (index, best == 0)
    }

    pub fn new(colors: Vec<Rgba>) -> Result<Self, Error> {
        if colors.is_empty() || colors.len() > MAX_COLORS {
            return Err(Error::invalid(format!(
                "a palette holds 1 to {MAX_COLORS} colours, not {}",
                colors.len()
            )));
        }
        Ok(Self {
            colors,
            ramps: Vec::new(),
        })
    }

    /// A palette with ramps, which must fit it and not overlap.
    pub fn with_ramps(colors: Vec<Rgba>, ramps: &[Ramp]) -> Result<Self, Error> {
        let mut palette = Self::new(colors)?;
        for &r in ramps {
            palette.set_ramp(r.start, r.end, true)?;
        }
        Ok(palette)
    }

    /// Ochre's starting palette: transparent at index 0, then 15 plain
    /// colours (greys, then hues).
    pub fn starter() -> Self {
        const HEX: [u32; 15] = [
            0x000000, 0x404040, 0x808080, 0xc0c0c0, 0xffffff, // black to white
            0xc8382c, 0xe07b2a, 0xf0cf4a, 0x4f9a3d, 0x2b5e2e, // red, orange, yellow, greens
            0x3866b0, 0x7fb4e0, 0x7a4a9e, 0x7a4b2a, 0xe0b48a, // blues, purple, brown, tan
        ];
        let mut colors = vec![Rgba::TRANSPARENT];
        colors.extend(
            HEX.iter()
                .map(|&h| Rgba::opaque((h >> 16) as u8, (h >> 8) as u8, h as u8)),
        );
        Self {
            colors,
            ramps: vec![Ramp { start: 1, end: 5 }],
        }
    }

    /// Transparent, a grey ramp of 7, then 8 hue ramps of 5 (red, orange,
    /// yellow, green, teal, blue, purple, pink). Darker steps lean towards
    /// blue and lighter ones towards yellow, as painters shade.
    fn ramps_48() -> Self {
        let mut colors = vec![Rgba::TRANSPARENT];
        let mut ramps = Vec::new();
        let mut ramp = |colors: &mut Vec<Rgba>, run: Vec<Rgba>| {
            let start = colors.len() as u8;
            colors.extend(run);
            ramps.push(Ramp {
                start,
                end: colors.len() as u8 - 1,
            });
        };
        let greys = (0..7)
            .map(|i| {
                let v = 0.08 + 0.92 * i as f32 / 6.0;
                Rgba::from_hsv(240.0, 0.12 * (1.0 - v), v, 255)
            })
            .collect();
        ramp(&mut colors, greys);
        for hue in [0.0f32, 28.0, 50.0, 110.0, 170.0, 215.0, 270.0, 325.0] {
            let run = (0..5)
                .map(|i| {
                    let t = i as f32 / 4.0;
                    // Towards blue in the dark, towards yellow in the light.
                    let toward = if t < 0.5 { 240.0 } else { 60.0 };
                    let pull = (t - 0.5).abs() * 0.35;
                    let mut d = toward - hue;
                    if d > 180.0 {
                        d -= 360.0;
                    } else if d < -180.0 {
                        d += 360.0;
                    }
                    let h = hue + d * pull;
                    let s = 0.75 - 0.35 * (t - 0.45).max(0.0) / 0.55;
                    let v = 0.25 + 0.72 * t;
                    Rgba::from_hsv(h, s, v, 255)
                })
                .collect();
            ramp(&mut colors, run);
        }
        Self { colors, ramps }
    }

    /// A palette a new document can start from, by name (see [`PRESETS`]).
    /// Each starts with transparent colour 0.
    pub fn preset(name: &str) -> Option<Self> {
        let greys = |n: u32| {
            let mut colors = vec![Rgba::TRANSPARENT];
            colors.extend((0..n).map(|i| {
                let v = (i * 255 / (n - 1)) as u8;
                Rgba::opaque(v, v, v)
            }));
            Self {
                colors,
                ramps: vec![Ramp {
                    start: 1,
                    end: n as u8,
                }],
            }
        };
        match name {
            "starter" => Some(Self::starter()),
            "black_and_white" => Some(greys(2)),
            "greys_4" => Some(greys(4)),
            "greys_16" => Some(greys(16)),
            "ramps_48" => Some(Self::ramps_48()),
            _ => None,
        }
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    pub fn colors(&self) -> &[Rgba] {
        &self.colors
    }

    pub fn get(&self, index: u8) -> Option<Rgba> {
        self.colors.get(index as usize).copied()
    }

    /// Fails unless `index` names a colour in this palette.
    pub fn check_index(&self, index: u8) -> Result<(), Error> {
        if (index as usize) < self.colors.len() {
            Ok(())
        } else {
            Err(Error::invalid(format!(
                "colour {index} is not in the palette, which has colours 0 to {}",
                self.colors.len() - 1
            )))
        }
    }

    pub(crate) fn set(&mut self, index: u8, color: Rgba) -> Result<(), Error> {
        self.check_index(index)?;
        self.colors[index as usize] = color;
        Ok(())
    }

    pub fn to_hex_list(&self) -> Vec<String> {
        self.colors.iter().map(|c| c.to_hex()).collect()
    }

    pub fn ramps(&self) -> &[Ramp] {
        &self.ramps
    }

    /// The ramp holding colour `index`, if any.
    pub fn ramp_of(&self, index: u8) -> Option<Ramp> {
        self.ramps.iter().copied().find(|r| r.contains(index))
    }

    /// Marks colours `start` to `end` as a ramp (replacing any ramp they
    /// overlap), or with `on` false, takes away every ramp they overlap.
    pub(crate) fn set_ramp(&mut self, start: u8, end: u8, on: bool) -> Result<(), Error> {
        let (start, end) = (start.min(end), start.max(end));
        self.check_index(end)?;
        if on && start == end {
            return Err(Error::invalid(
                "a ramp needs at least two colours".to_owned(),
            ));
        }
        self.ramps.retain(|r| r.end < start || r.start > end);
        if on {
            let at = self.ramps.partition_point(|r| r.start < start);
            self.ramps.insert(at, Ramp { start, end });
        }
        Ok(())
    }

    /// For each colour, the colour one place lighter (or darker) along its
    /// ramp; colours outside ramps, and ramp ends, stay as they are.
    pub fn shade_map(&self, lighter: bool) -> [u8; 256] {
        let mut map: [u8; 256] = std::array::from_fn(|i| i as u8);
        for r in &self.ramps {
            for i in r.start..=r.end {
                map[i as usize] = if lighter {
                    if i < r.end { i + 1 } else { i }
                } else if i > r.start {
                    i - 1
                } else {
                    i
                };
            }
        }
        map
    }

    /// The palette rebuilt from `sources`: each new colour is an old one
    /// (`Ok(index)`) or a new colour (`Err(colour)`). A ramp survives when
    /// its colours that remain keep their order and lie together, with
    /// only new colours between them; it may shrink, but never below two.
    pub(crate) fn rebuilt(&self, sources: &[Result<u8, Rgba>]) -> Result<Self, Error> {
        let colors = sources
            .iter()
            .map(|s| match *s {
                Ok(i) => self.colors[i as usize],
                Err(c) => c,
            })
            .collect();
        let mut out = Self::new(colors)?;
        for r in &self.ramps {
            let at: Vec<usize> = (r.start..=r.end)
                .filter_map(|i| sources.iter().position(|s| *s == Ok(i)))
                .collect();
            let (Some(&first), Some(&last)) = (at.first(), at.last()) else {
                continue;
            };
            let in_order = at.windows(2).all(|w| w[0] < w[1]);
            let together = (first..=last).all(|j| at.contains(&j) || sources[j].is_err());
            if in_order && together && last > first {
                out.ramps.push(Ramp {
                    start: first as u8,
                    end: last as u8,
                });
            }
        }
        out.ramps.sort_by_key(|r| r.start);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips_and_gradients_are_even() {
        for c in [
            Rgba::opaque(200, 56, 44),
            Rgba::opaque(0, 0, 0),
            Rgba::opaque(255, 255, 255),
            Rgba::opaque(18, 140, 230),
        ] {
            assert_eq!(Oklab::from_rgba(c).to_rgba(255), c);
        }
        let (black, white) = (Rgba::opaque(0, 0, 0), Rgba::opaque(255, 255, 255));
        let steps = gradient(black, white, 3, 0);
        assert_eq!(steps.len(), 3);
        // Even in OKLab lightness, and grey all the way.
        let l: Vec<f32> = steps.iter().map(|&c| Oklab::from_rgba(c).l).collect();
        for (k, l) in l.iter().enumerate() {
            assert!((l - (k + 1) as f32 / 4.0).abs() < 0.01, "{l}");
        }
        assert!(steps.iter().all(|c| c.r == c.g && c.g == c.b));
        // Backwards gives the same colours in the other order.
        let back: Vec<Rgba> = gradient(white, black, 3, 0).into_iter().rev().collect();
        assert_eq!(back, steps);
        // Alpha mixes in a straight line.
        let fade = gradient(Rgba::new(10, 10, 10, 0), Rgba::new(10, 10, 10, 255), 4, 0);
        assert_eq!(
            fade.iter().map(|c| c.a).collect::<Vec<_>>(),
            [51, 102, 153, 204]
        );
    }

    #[test]
    fn hue_shift_cools_shadows_and_warms_lights() {
        let (black, white) = (Rgba::opaque(0, 0, 0), Rgba::opaque(255, 255, 255));
        let steps = gradient(black, white, 5, 100);
        let plain = gradient(black, white, 5, 0);
        // Same lightness steps as without the shift.
        for (s, p) in steps.iter().zip(&plain) {
            let (s, p) = (Oklab::from_rgba(*s).l, Oklab::from_rgba(*p).l);
            assert!((s - p).abs() < 0.02, "{s} {p}");
        }
        // The darker ones lean blue, the lighter ones yellow; the middle
        // stays grey.
        assert!(steps[1].b > steps[1].r, "{:?}", steps[1]);
        assert!(steps[3].r > steps[3].b, "{:?}", steps[3]);
        let mid = steps[2];
        assert!(mid.r.abs_diff(mid.b) <= 2, "{mid:?}");
        // Whichever end it starts from.
        let back = gradient(white, black, 5, 100);
        assert!(back[3].b > back[3].r && back[1].r > back[1].b);
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(
            Rgba::parse_hex("#c8382c").unwrap(),
            Rgba::opaque(200, 56, 44)
        );
        assert_eq!(
            Rgba::parse_hex("C8382C80").unwrap(),
            Rgba::new(200, 56, 44, 128)
        );
        assert_eq!(Rgba::opaque(200, 56, 44).to_hex(), "#c8382c");
        assert_eq!(Rgba::new(1, 2, 3, 4).to_hex(), "#01020304");
    }

    #[test]
    fn bad_hex_is_refused() {
        for bad in ["", "#fff", "#gggggg", "#1234567", "#ééé"] {
            assert!(Rgba::parse_hex(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn palette_size_is_limited() {
        assert!(Palette::new(vec![]).is_err());
        assert!(Palette::new(vec![Rgba::TRANSPARENT; 257]).is_err());
        assert!(Palette::new(vec![Rgba::TRANSPARENT; 256]).is_ok());
    }

    #[test]
    fn hsv_round_trips() {
        for c in [
            Rgba::opaque(200, 56, 44),
            Rgba::opaque(0, 0, 0),
            Rgba::opaque(255, 255, 255),
            Rgba::opaque(30, 200, 90),
            Rgba::opaque(60, 40, 220),
        ] {
            let (h, s, v) = c.hsv();
            assert_eq!(Rgba::from_hsv(h, s, v, 255), c);
        }
        assert_eq!(Rgba::opaque(255, 0, 0).hsv(), (0.0, 1.0, 1.0));
        assert!(Rgba::opaque(255, 255, 255).lightness() > 0.99);
    }

    #[test]
    fn ramps_mark_runs_and_shade_along_them() {
        let mut p = Palette::preset("greys_4").unwrap();
        assert_eq!(p.ramps(), [Ramp { start: 1, end: 4 }]);
        let lighter = p.shade_map(true);
        assert_eq!(&lighter[..6], [0, 2, 3, 4, 4, 5]);
        assert_eq!(&p.shade_map(false)[..6], [0, 1, 1, 2, 3, 5]);
        p.set_ramp(2, 3, true).unwrap();
        assert_eq!(p.ramps(), [Ramp { start: 2, end: 3 }], "overlaps go");
        assert!(p.set_ramp(1, 1, true).is_err());
        assert!(p.set_ramp(1, 9, true).is_err());
        p.set_ramp(3, 3, false).unwrap();
        assert!(p.ramps().is_empty());
    }

    #[test]
    fn rebuilding_keeps_ramps_that_stay_together() {
        let p = Palette::preset("greys_4").unwrap(); // ramp 1..=4
        let red = Err(Rgba::opaque(255, 0, 0));
        // Delete colour 2: the ramp shrinks to 1..=3.
        let q = p.rebuilt(&[Ok(0), Ok(1), Ok(3), Ok(4)]).unwrap();
        assert_eq!(q.ramps(), [Ramp { start: 1, end: 3 }]);
        // A new colour inside a ramp joins it.
        let q = p
            .rebuilt(&[Ok(0), Ok(1), red, Ok(2), Ok(3), Ok(4)])
            .unwrap();
        assert_eq!(q.ramps(), [Ramp { start: 1, end: 5 }]);
        // Moving a colour out of order breaks the ramp.
        let q = p.rebuilt(&[Ok(0), Ok(2), Ok(1), Ok(3), Ok(4)]).unwrap();
        assert!(q.ramps().is_empty());
        // Moving it away from the others breaks it too.
        let q = p.rebuilt(&[Ok(1), Ok(0), Ok(2), Ok(3), Ok(4)]).unwrap();
        assert!(q.ramps().is_empty());
    }

    #[test]
    fn presets_are_whole_and_their_ramps_go_dark_to_light() {
        for name in PRESETS {
            let p = Palette::preset(name).unwrap();
            assert_eq!(p.get(0), Some(Rgba::TRANSPARENT), "{name}");
            for r in p.ramps() {
                for i in r.start..r.end {
                    let (a, b) = (p.get(i).unwrap(), p.get(i + 1).unwrap());
                    assert!(a.lightness() < b.lightness(), "{name} {i}");
                }
            }
        }
        assert_eq!(Palette::preset("ramps_48").unwrap().len(), 48);
    }

    #[test]
    fn starter_palette_starts_transparent() {
        let p = Palette::starter();
        assert_eq!(p.len(), 16);
        assert_eq!(p.get(0), Some(Rgba::TRANSPARENT));
        assert!(p.check_index(15).is_ok());
        assert!(p.check_index(16).is_err());
    }
}
