//! Packing Ochre's icon and program details for Windows, shared by the
//! build scripts of `ochre` and `ochre-setup`.

// The setup's build script uses only part of this (not the `.ico` file).
#![allow(dead_code)]

use std::path::Path;

/// Each size in the icon, from the picture of that size in
/// `crates/ochre/assets/`.
pub const SIZES: [u32; 5] = [16, 32, 48, 64, 256];

/// The icon's pictures as RGBA PNGs, with the 32-pixel one's raw pixels.
pub fn pictures(assets: &Path) -> (Vec<(u32, Vec<u8>)>, Vec<u8>) {
    let mut pictures = Vec::new();
    let mut rgba32 = Vec::new();
    for size in SIZES {
        let path = assets.join(format!("icon-{size}.png"));
        println!("cargo:rerun-if-changed={}", path.display());
        let rgba = read_rgba(&path, size);
        if size == 32 {
            rgba32 = rgba.clone();
        }
        pictures.push((size, encode_rgba(&rgba, size)));
    }
    (pictures, rgba32)
}

/// A square PNG of `size` pixels as 8-bit RGBA, whatever its colour type.
pub fn read_rgba(path: &Path, size: u32) -> Vec<u8> {
    let file = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut data).unwrap();
    assert_eq!(
        (frame.width, frame.height),
        (size, size),
        "{} must be {size}x{size}",
        path.display()
    );
    let channels = match frame.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => unreachable!("expanded by normalize_to_color8"),
    };
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size as usize {
        let row = &data[y * frame.line_size..][..size as usize * channels];
        for px in row.chunks_exact(channels) {
            rgba.extend_from_slice(&match px {
                [v] => [*v, *v, *v, 255],
                [v, a] => [*v, *v, *v, *a],
                [r, g, b] => [*r, *g, *b, 255],
                [r, g, b, a] => [*r, *g, *b, *a],
                _ => unreachable!(),
            });
        }
    }
    rgba
}

pub fn encode_rgba(rgba: &[u8], size: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(rgba).unwrap();
    writer.finish().unwrap();
    bytes
}

/// An `.ico` file: a directory of the pictures, then the pictures.
pub fn ico(pictures: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let count = pictures.len() as u16;
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6 + 16 * u32::from(count);
    for (size, png) in pictures {
        out.extend_from_slice(&icon_entry_start(*size));
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in pictures {
        out.extend_from_slice(png);
    }
    out
}

/// Width, height (0 means 256), colour count, reserved, planes, bits.
fn icon_entry_start(size: u32) -> [u8; 8] {
    let side = if size >= 256 { 0 } else { size as u8 };
    [side, side, 0, 0, 1, 0, 32, 0]
}

// Resource types and the flags Microsoft's resource compiler gives them.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

/// The program's manifest: Windows' current look for message boxes
/// (Common Controls 6), sharp text on high-resolution screens (per-monitor
/// DPI, as the window sets for itself anyway), and Windows 10 and 11.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;
const ENGLISH_US: u16 = 0x0409;

/// A compiled resource file (`.res`): the icon's pictures, the icon group
/// that lists them, the version information with the program's name, and
/// the manifest.
pub fn resources(pictures: &[(u32, Vec<u8>)], description: &str, bin: &str) -> Vec<u8> {
    // A .res file starts with an empty entry.
    let mut out = resource_header(0, 0, 0, 0);
    for (k, (_, png)) in pictures.iter().enumerate() {
        add_resource(&mut out, RT_ICON, k as u16 + 1, 0x1010, png);
    }
    let mut group = vec![0, 0, 1, 0];
    group.extend_from_slice(&(pictures.len() as u16).to_le_bytes());
    for (k, (size, png)) in pictures.iter().enumerate() {
        group.extend_from_slice(&icon_entry_start(*size));
        group.extend_from_slice(&(png.len() as u32).to_le_bytes());
        group.extend_from_slice(&(k as u16 + 1).to_le_bytes());
    }
    add_resource(&mut out, RT_GROUP_ICON, 1, 0x1030, &group);
    add_resource(
        &mut out,
        RT_VERSION,
        1,
        0x0030,
        &version_info(description, bin),
    );
    add_resource(&mut out, RT_MANIFEST, 1, 0x1030, MANIFEST.as_bytes());
    out
}

fn add_resource(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data: &[u8]) {
    out.extend_from_slice(&resource_header(data.len() as u32, kind, id, flags));
    out.extend_from_slice(data);
    pad4(out);
}

fn resource_header(size: u32, kind: u16, id: u16, flags: u16) -> Vec<u8> {
    let mut h = Vec::with_capacity(32);
    h.extend_from_slice(&size.to_le_bytes());
    h.extend_from_slice(&32u32.to_le_bytes());
    for ordinal in [kind, id] {
        h.extend_from_slice(&0xFFFFu16.to_le_bytes());
        h.extend_from_slice(&ordinal.to_le_bytes());
    }
    h.extend_from_slice(&0u32.to_le_bytes()); // data version
    h.extend_from_slice(&flags.to_le_bytes());
    let language = if size == 0 { 0 } else { ENGLISH_US };
    h.extend_from_slice(&language.to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes()); // version
    h.extend_from_slice(&0u32.to_le_bytes()); // characteristics
    h
}

/// `VS_VERSIONINFO`: the version numbers, and the strings Explorer and Task
/// Manager show (the program's description is its name there).
fn version_info(description: &str, bin: &str) -> Vec<u8> {
    let part = |name: &str| -> u32 { std::env::var(name).unwrap().parse().unwrap() };
    let (major, minor, patch) = (
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD,           // signature
        0x0001_0000,           // structure version
        (major << 16) | minor, // file version
        patch << 16,           //
        (major << 16) | minor, // product version
        patch << 16,           //
        0x3F,                  // flags mask
        0,                     // flags
        0x0004_0004,           // VOS_NT_WINDOWS32
        1,                     // VFT_APP
        0,                     // subtype
        0,                     // date
        0,                     //
    ] {
        fixed.extend_from_slice(&u32::to_le_bytes(value));
    }
    let file_name = format!("{bin}.exe");
    let strings: Vec<Vec<u8>> = [
        ("FileDescription", description),
        ("FileVersion", &version),
        ("InternalName", bin),
        ("OriginalFilename", &file_name),
        ("ProductName", "Ochre"),
        ("ProductVersion", &version),
    ]
    .iter()
    .map(|(key, value)| node(key, Value::Text(value), vec![]))
    .collect();
    let table = node("040904B0", Value::None, strings);
    let string_info = node("StringFileInfo", Value::None, vec![table]);
    let translation = node(
        "Translation",
        Value::Binary(&[0x09, 0x04, 0xB0, 0x04]),
        vec![],
    );
    let var_info = node("VarFileInfo", Value::None, vec![translation]);
    node(
        "VS_VERSION_INFO",
        Value::Binary(&fixed),
        vec![string_info, var_info],
    )
}

enum Value<'a> {
    None,
    Text(&'a str),
    Binary(&'a [u8]),
}

/// One block of version information: its length, its value's length and
/// kind, its key, its value and its children, each on a 4-byte boundary.
fn node(key: &str, value: Value, children: Vec<Vec<u8>>) -> Vec<u8> {
    let mut b = vec![0, 0]; // length, filled in last
    let (value_length, kind, bytes) = match value {
        Value::None => (0, 1, Vec::new()),
        Value::Text(text) => {
            let wide = utf16(text);
            ((wide.len() / 2) as u16, 1, wide)
        }
        Value::Binary(bytes) => (bytes.len() as u16, 0, bytes.to_vec()),
    };
    b.extend_from_slice(&value_length.to_le_bytes());
    b.extend_from_slice(&u16::to_le_bytes(kind));
    b.extend_from_slice(&utf16(key));
    pad4(&mut b);
    b.extend_from_slice(&bytes);
    for child in children {
        pad4(&mut b);
        b.extend_from_slice(&child);
    }
    let length = b.len() as u16;
    b[..2].copy_from_slice(&length.to_le_bytes());
    b
}

/// UTF-16, ending in a zero.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn pad4(bytes: &mut Vec<u8>) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
}
