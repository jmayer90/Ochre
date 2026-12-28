//! Animations: a named run of slots on a tiled canvas, read left
//! to right and on to the next row, each slot one frame. Because frames are
//! slots, a frame linked to a tile changes with it.
//!
//! Each frame has a time in milliseconds; the animation has a speed in
//! percent (200 plays twice as fast) and a direction: forward, reverse or
//! ping-pong. Also here: turning frames into an animated GIF, with the
//! `gif` crate (MIT or Apache-2.0).

use std::collections::HashMap;
use std::ops::Range;

use crate::Error;
use crate::render::Image;

/// The most animations a document holds.
pub const MAX_ANIMATIONS: usize = 256;
/// The most frames an animation has.
pub const MAX_FRAMES: usize = 4096;
/// A new frame's time, in milliseconds.
pub const FRAME_MS: u32 = 100;
/// The longest frame time, in milliseconds (a GIF holds up to 655 s).
pub const MAX_FRAME_MS: u32 = 60_000;
/// The speed goes from 1 to this many percent.
pub const MAX_SPEED: u32 = 1000;

/// Which way an animation plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Forward,
    Reverse,
    /// Forward, then back, without showing the end frames twice.
    PingPong,
}

impl Direction {
    pub const NAMES: &'static [&'static str] = &["forward", "reverse", "ping_pong"];

    pub fn name(self) -> &'static str {
        Self::NAMES[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "forward" => Some(Self::Forward),
            "reverse" => Some(Self::Reverse),
            "ping_pong" => Some(Self::PingPong),
            _ => None,
        }
    }
}

/// A named run of slots played as frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Animation {
    pub name: String,
    /// The first frame's slot, counted along rows from the top-left.
    pub start: usize,
    /// Each frame's time in milliseconds; as many as there are frames.
    pub times: Vec<u32>,
    /// In percent: 100 plays the times as they are.
    pub speed: u32,
    pub direction: Direction,
}

impl Animation {
    pub fn new(name: &str, start: usize, frames: usize, time: u32) -> Self {
        Self {
            name: name.to_owned(),
            start,
            times: vec![time; frames],
            speed: 100,
            direction: Direction::Forward,
        }
    }

    /// How many frames it has (never none).
    pub fn len(&self) -> usize {
        self.times.len()
    }

    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }

    /// The slots its frames are in.
    pub fn slots(&self) -> Range<usize> {
        self.start..self.start + self.len()
    }

    /// How long frame `i` shows when played, after the speed: at least a
    /// millisecond.
    pub fn duration(&self, i: usize) -> u32 {
        ((self.times[i] as u64 * 100 / self.speed.max(1) as u64) as u32).max(1)
    }

    /// The frames in the order they play, once round.
    pub fn order(&self) -> Vec<usize> {
        let n = self.len();
        match self.direction {
            Direction::Forward => (0..n).collect(),
            Direction::Reverse => (0..n).rev().collect(),
            Direction::PingPong => (0..n).chain((1..n.saturating_sub(1)).rev()).collect(),
        }
    }

    /// One round of playing, in milliseconds.
    pub fn round_ms(&self) -> u64 {
        self.order().iter().map(|&i| self.duration(i) as u64).sum()
    }
}

/// Checks an animation name: not empty, not too long.
pub fn check_name(name: &str) -> Result<(), Error> {
    if name.trim().is_empty() {
        return Err(Error::invalid("an animation needs a name"));
    }
    if name.chars().count() > 64 {
        return Err(Error::invalid(
            "an animation's name is at most 64 characters",
        ));
    }
    Ok(())
}

/// Frames of the same size as an animated GIF that loops forever, each
/// shown for its time in milliseconds. Colours mostly see-through become the
/// GIF's one transparent colour; with more than 255 others, the rarest are
/// drawn as the nearest of the commonest.
pub fn encode_gif(frames: &[&Image], times_ms: &[u32]) -> Result<Vec<u8>, Error> {
    let Some(first) = frames.first() else {
        return Err(Error::invalid("a GIF needs at least one frame"));
    };
    let (w, h) = (first.width, first.height);
    if w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err(Error::invalid(format!(
            "a GIF is at most 65535 pixels a side, not {w}x{h}; use a smaller scale"
        )));
    }
    // Every colour used, by how often.
    let mut counts: HashMap<[u8; 3], usize> = HashMap::new();
    let mut clear = false;
    for f in frames {
        for px in f.rgba.as_chunks::<4>().0 {
            if px[3] < 128 {
                clear = true;
            } else {
                *counts.entry([px[0], px[1], px[2]]).or_default() += 1;
            }
        }
    }
    let mut colors: Vec<([u8; 3], usize)> = counts.into_iter().collect();
    colors.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let room = if clear { 255 } else { 256 };
    colors.truncate(room);
    let offset = usize::from(clear);
    let mut palette = vec![0u8; offset * 3];
    let mut index: HashMap<[u8; 3], u8> = HashMap::new();
    for (i, (c, _)) in colors.iter().enumerate() {
        palette.extend_from_slice(c);
        index.insert(*c, (i + offset) as u8);
    }
    if palette.is_empty() {
        palette.extend_from_slice(&[0, 0, 0]);
    }
    let nearest = |c: [u8; 3]| -> u8 {
        let d = |a: [u8; 3]| -> i32 {
            (0..3)
                .map(|k| (a[k] as i32 - c[k] as i32).pow(2))
                .sum::<i32>()
        };
        let best = colors
            .iter()
            .enumerate()
            .min_by_key(|(_, (a, _))| d(*a))
            .map_or(0, |(i, _)| i);
        (best + offset) as u8
    };
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, w as u16, h as u16, &palette)
            .map_err(|e| Error::Io(format!("could not write the GIF: {e}")))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| Error::Io(format!("could not write the GIF: {e}")))?;
        let mut cache: HashMap<[u8; 3], u8> = HashMap::new();
        for (f, &ms) in frames.iter().zip(times_ms) {
            if (f.width, f.height) != (w, h) {
                return Err(Error::invalid("every frame of a GIF is the same size"));
            }
            let indices: Vec<u8> = f
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| {
                    if px[3] < 128 {
                        return 0;
                    }
                    let c = [px[0], px[1], px[2]];
                    match index.get(&c) {
                        Some(&i) => i,
                        None => *cache.entry(c).or_insert_with(|| nearest(c)),
                    }
                })
                .collect();
            let mut frame = gif::Frame {
                width: w as u16,
                height: h as u16,
                buffer: indices.into(),
                // In hundredths of a second; browsers slow anything under
                // two to a tenth.
                delay: (ms.div_ceil(10)).clamp(2, u16::MAX as u32) as u16,
                dispose: gif::DisposalMethod::Background,
                ..gif::Frame::default()
            };
            if clear {
                frame.transparent = Some(0);
            }
            encoder
                .write_frame(&frame)
                .map_err(|e| Error::Io(format!("could not write the GIF: {e}")))?;
        }
    }
    Ok(out)
}

/// The frames of an animated GIF as whole pictures, each as it shows
/// (earlier frames kept, cleared or restored as the GIF says), with each
/// frame's time in milliseconds. A frame with no time gets 100 ms, as
/// browsers show it. Refused past `max_side` pixels a side or
/// `MAX_FRAMES` frames.
pub fn decode_gif(bytes: &[u8], max_side: u32) -> Result<(Vec<Image>, Vec<u32>), String> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options
        .read_info(std::io::Cursor::new(bytes))
        .map_err(|e| format!("is not a readable GIF ({e})"))?;
    let (w, h) = (decoder.width() as u32, decoder.height() as u32);
    if w == 0 || h == 0 || w > max_side || h > max_side {
        return Err(format!(
            "is {w}x{h}; a frame is 1 to {max_side} pixels on each side"
        ));
    }
    let (wu, hu) = (w as usize, h as usize);
    let mut canvas = vec![0u8; wu * hu * 4];
    let mut frames = Vec::new();
    let mut times = Vec::new();
    while let Some(frame) = decoder
        .read_next_frame()
        .map_err(|e| format!("could not be read ({e})"))?
    {
        if frames.len() == MAX_FRAMES {
            return Err(format!("has more than {MAX_FRAMES} frames"));
        }
        let restore = (frame.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        let (left, top) = (frame.left as usize, frame.top as usize);
        let (fw, fh) = (frame.width as usize, frame.height as usize);
        // The part of the frame that lies on the picture.
        let (cols, rows) = (
            fw.min(wu.saturating_sub(left)),
            fh.min(hu.saturating_sub(top)),
        );
        for y in 0..rows {
            for x in 0..cols {
                let src = (y * fw + x) * 4;
                let px = &frame.buffer[src..src + 4];
                if px[3] != 0 {
                    let dst = ((top + y) * wu + left + x) * 4;
                    canvas[dst..dst + 4].copy_from_slice(px);
                }
            }
        }
        frames.push(Image {
            width: w,
            height: h,
            rgba: canvas.clone(),
        });
        times.push(if frame.delay == 0 {
            FRAME_MS
        } else {
            (frame.delay as u32 * 10).min(MAX_FRAME_MS)
        });
        match frame.dispose {
            gif::DisposalMethod::Background => {
                for y in 0..rows {
                    let dst = ((top + y) * wu + left) * 4;
                    canvas[dst..dst + cols * 4].fill(0);
                }
            }
            gif::DisposalMethod::Previous => {
                if let Some(previous) = restore {
                    canvas = previous;
                }
            }
            _ => {}
        }
    }
    if frames.is_empty() {
        return Err("has no frames".into());
    }
    Ok((frames, times))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_order_follows_the_direction() {
        let mut a = Animation::new("walk", 0, 4, 100);
        assert_eq!(a.order(), vec![0, 1, 2, 3]);
        a.direction = Direction::Reverse;
        assert_eq!(a.order(), vec![3, 2, 1, 0]);
        a.direction = Direction::PingPong;
        assert_eq!(a.order(), vec![0, 1, 2, 3, 2, 1]);
        let one = Animation {
            direction: Direction::PingPong,
            ..Animation::new("idle", 0, 1, 100)
        };
        assert_eq!(one.order(), vec![0]);
    }

    #[test]
    fn speed_scales_the_times() {
        let mut a = Animation::new("walk", 0, 2, 100);
        a.times[1] = 250;
        a.speed = 200;
        assert_eq!((a.duration(0), a.duration(1)), (50, 125));
        assert_eq!(a.round_ms(), 175);
        a.speed = 50;
        assert_eq!(a.duration(0), 200);
    }

    #[test]
    fn gifs_are_written_with_their_timing() {
        let frame = |c: u8| Image {
            width: 2,
            height: 1,
            rgba: vec![c, 0, 0, 255, 0, 0, 0, 0],
        };
        let (a, b) = (frame(200), frame(40));
        let bytes = encode_gif(&[&a, &b], &[100, 250]).unwrap();
        assert_eq!(&bytes[..6], b"GIF89a");
        let mut decoder = gif::DecodeOptions::new();
        decoder.set_color_output(gif::ColorOutput::RGBA);
        let mut d = decoder.read_info(bytes.as_slice()).unwrap();
        let f = d.read_next_frame().unwrap().unwrap();
        assert_eq!((f.delay, &f.buffer[..4]), (10, &[200, 0, 0, 255][..]));
        assert_eq!(f.buffer[7], 0, "see-through stays see-through");
        let f = d.read_next_frame().unwrap().unwrap();
        assert_eq!((f.delay, f.buffer[0]), (25, 40));
        assert!(d.read_next_frame().unwrap().is_none());
    }

    #[test]
    fn too_many_colours_take_the_nearest() {
        // 300 greys: the rarest map to a near one.
        let rgba: Vec<u8> = (0..300u32)
            .flat_map(|i| {
                let g = (i * 255 / 299) as u8;
                [g, g, g, 255]
            })
            .collect();
        let img = Image {
            width: 300,
            height: 1,
            rgba,
        };
        let bytes = encode_gif(&[&img], &[100]).unwrap();
        let mut decoder = gif::DecodeOptions::new();
        decoder.set_color_output(gif::ColorOutput::RGBA);
        let mut d = decoder.read_info(bytes.as_slice()).unwrap();
        let f = d.read_next_frame().unwrap().unwrap();
        for (i, px) in f.buffer.as_chunks::<4>().0.iter().enumerate() {
            let g = (i as u32 * 255 / 299) as i32;
            assert!((px[0] as i32 - g).abs() <= 2, "pixel {i}: {px:?}");
        }
    }

    #[test]
    fn gifs_read_back_frame_by_frame() {
        let red = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 0, 0],
        };
        let blue = Image {
            width: 2,
            height: 1,
            rgba: vec![0, 0, 0, 0, 0, 0, 255, 255],
        };
        let bytes = encode_gif(&[&red, &blue, &red], &[50, 120, 0]).unwrap();
        let (frames, times) = decode_gif(&bytes, 64).unwrap();
        assert_eq!(frames, vec![red.clone(), blue, red]);
        assert_eq!(
            times,
            vec![50, 120, 20],
            "0 ms was written as the shortest GIF time"
        );
        assert!(decode_gif(&bytes, 1).unwrap_err().contains("is 2x1"));
        assert!(decode_gif(b"GIF89a", 64).is_err());
    }
}
