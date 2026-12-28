//! Palettes as files: a picture (`.png`), a `.hex` list and a GIMP `.gpl`
//! palette, the forms other pixel editors and palette sites share.
//!
//! Lists of colours usually have no transparent colour. Ochre keeps colour
//! 0 transparent so the eraser works, so reading one puts a transparent
//! colour first unless the list already has one or is full.

use std::path::Path;

use crate::render::{Image, encode_png};
use crate::{Error, MAX_COLORS, Palette, Rgba};

/// The kinds of palette file, by extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Png,
    Hex,
    Gpl,
}

fn kind(path: &Path) -> Result<Kind, Error> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => Ok(Kind::Png),
        Some("hex") => Ok(Kind::Hex),
        Some("gpl") => Ok(Kind::Gpl),
        _ => Err(Error::invalid(format!(
            "{} is not a palette file Ochre knows; use .png, .hex or .gpl",
            path.display()
        ))),
    }
}

/// The colours of a palette file.
pub fn read(path: &Path) -> Result<Vec<Rgba>, Error> {
    let kind = kind(path)?;
    if kind == Kind::Png {
        return Ok(crate::file::import_png(path)?.palette().colors().to_vec());
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| Error::Io(format!("could not read {}: {e}", path.display())))?;
    let colors = match kind {
        Kind::Hex => parse_hex(&text),
        _ => parse_gpl(&text),
    }
    .map_err(|m| Error::invalid(format!("{}: {m}", path.display())))?;
    Ok(with_clear_first(colors))
}

/// Writes a palette file; the kind follows the extension. `.gpl` cannot
/// hold alpha: fully transparent colours are left out of it (reading it
/// back puts one first again) and others lose their alpha.
pub fn write(palette: &Palette, path: &Path) -> Result<(), Error> {
    let colors = palette.colors();
    let bytes = match kind(path)? {
        Kind::Png => encode_png(&Image {
            width: colors.len() as u32,
            height: 1,
            rgba: colors.iter().flat_map(|c| [c.r, c.g, c.b, c.a]).collect(),
        })?,
        Kind::Hex => colors
            .iter()
            .map(|c| format!("{}\n", &c.to_hex()[1..]))
            .collect::<String>()
            .into_bytes(),
        Kind::Gpl => {
            let mut out = String::from("GIMP Palette\nName: Ochre\nColumns: 16\n#\n");
            for (i, c) in colors.iter().enumerate().filter(|(_, c)| c.a > 0) {
                out.push_str(&format!("{:3} {:3} {:3}\tColour {i}\n", c.r, c.g, c.b));
            }
            out.into_bytes()
        }
    };
    std::fs::write(path, bytes)
        .map_err(|e| Error::Io(format!("could not write {}: {e}", path.display())))
}

/// One colour per line, `rrggbb` or `rrggbbaa`, with or without `#`.
fn parse_hex(text: &str) -> Result<Vec<Rgba>, String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(';') && !l.starts_with("//"))
        .enumerate()
        .map(|(i, l)| {
            Rgba::parse_hex(l).map_err(|_| format!("line {} (\"{l}\") is not a colour", i + 1))
        })
        .collect::<Result<Vec<_>, _>>()
        .and_then(check_count)
}

/// GIMP's palette format: a "GIMP Palette" line, optional `Name:` and
/// `Columns:` lines, `#` comments, then `r g b name` lines.
fn parse_gpl(text: &str) -> Result<Vec<Rgba>, String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("GIMP Palette") {
        return Err("does not start with \"GIMP Palette\"".to_owned());
    }
    let mut colors = Vec::new();
    for (n, line) in lines.enumerate() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with("Name:")
            || line.starts_with("Columns:")
        {
            continue;
        }
        let parts: Vec<Option<u8>> = line
            .split_whitespace()
            .take(3)
            .map(|p| p.parse().ok())
            .collect();
        match parts[..] {
            [Some(r), Some(g), Some(b)] => colors.push(Rgba::opaque(r, g, b)),
            _ => return Err(format!("line {} (\"{line}\") is not r g b", n + 2)),
        }
    }
    check_count(colors)
}

fn check_count(colors: Vec<Rgba>) -> Result<Vec<Rgba>, String> {
    match colors.len() {
        0 => Err("holds no colours".to_owned()),
        n if n > MAX_COLORS => Err(format!(
            "holds {n} colours; a palette holds at most {MAX_COLORS}"
        )),
        _ => Ok(colors),
    }
}

/// Puts a transparent colour first unless there is one or no room.
fn with_clear_first(mut colors: Vec<Rgba>) -> Vec<Rgba> {
    if colors.len() < MAX_COLORS && !colors.iter().any(|c| c.a == 0) {
        colors.insert(0, Rgba::TRANSPARENT);
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_lists_read_with_transparent_first() {
        let hex = parse_hex("ff0000\n#00ff00\n\n0000ff80\n").unwrap();
        assert_eq!(hex.len(), 3);
        assert_eq!(with_clear_first(hex.clone())[0], Rgba::TRANSPARENT);
        assert_eq!(with_clear_first(hex).len(), 4);
        assert!(parse_hex("ff0000\nnope\n").unwrap_err().contains("line 2"));
        assert!(parse_hex("\n").is_err());

        let gpl = "GIMP Palette\nName: Test\nColumns: 4\n# a comment\n255   0   0\tRed\n  0 128 255 Blue\n";
        assert_eq!(
            parse_gpl(gpl).unwrap(),
            [Rgba::opaque(255, 0, 0), Rgba::opaque(0, 128, 255)]
        );
        assert!(parse_gpl("255 0 0\n").is_err());
        assert!(parse_gpl("GIMP Palette\n255 0\n").is_err());

        let clear = vec![Rgba::opaque(1, 2, 3), Rgba::new(0, 0, 0, 0)];
        assert_eq!(with_clear_first(clear.clone()), clear, "already has one");
    }

    #[test]
    fn files_round_trip() {
        let dir = std::env::temp_dir().join(format!("ochre-palette-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let palette = Palette::preset("ramps_48").unwrap();
        for ext in ["png", "hex", "gpl"] {
            let path = dir.join(format!("p.{ext}"));
            write(&palette, &path).unwrap();
            let back = read(&path).unwrap();
            assert_eq!(back, palette.colors(), "{ext}");
        }
        assert!(read(&dir.join("p.act")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
