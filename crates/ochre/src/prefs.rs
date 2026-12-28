//! What the window remembers between runs: its size, the side panel's
//! width, the dock's tabs and heights, the tools' options and the settings
//! chosen in the Settings window. Kept under `"window"` in the settings
//! file, next to the recent documents.

use std::path::Path;

use eframe::egui;
use serde_json::{Value, json};

use crate::files;
use crate::tools::Settings;

/// Autosave every this many minutes unless the owner chooses otherwise.
pub const AUTOSAVE_MINUTES: u32 = 2;
/// The longest autosave interval the Settings window offers.
pub const MAX_AUTOSAVE_MINUTES: u32 = 60;
/// The side panel's width when nothing is remembered, in points.
pub const SIDE_WIDTH: f32 = 260.0;
/// The window's size when nothing is remembered, in points.
pub const WINDOW_SIZE: [f32; 2] = [1000.0, 680.0];
/// The preview's own zoom goes up to this.
pub const MAX_PREVIEW_ZOOM: u32 = 8;
/// The sizes the Tiles panel's thumbnails zoom through, in points.
pub const TILE_THUMBNAILS: [u32; 6] = [16, 24, 32, 48, 64, 96];
/// The Tiles panel shows at most this many columns; 0 fits the panel.
pub const MAX_TILE_COLUMNS: u32 = 32;
/// The most columns an exported sprite sheet wraps to.
pub const MAX_SHEET_COLUMNS: u32 = 1000;
/// The size bar's and [ ]'s upper end is a setting, from this up to the
/// largest brush drawing takes.
pub const MIN_BRUSH_LIMIT: u32 = 8;
pub const BRUSH_LIMIT: u32 = 32;
/// Palette swatches, in points across.
pub const SWATCH_SIZES: std::ops::RangeInclusive<u32> = 12..=32;
pub const SWATCH: u32 = 18;
/// Onion skins' strength, in percent: the least, and the first.
pub const MIN_ONION_OPACITY: u32 = 5;
pub const ONION_OPACITY: u32 = 35;
/// The most frames before and after that onion skins show.
pub const MAX_ONION_FRAMES: u32 = 4;

/// The window's colours: dark unless the owner chooses otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// Whatever the system is set to.
    System,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Dark, Theme::Light, Theme::System];

    pub fn name(self) -> &'static str {
        match self {
            Theme::Dark => "dark",
            Theme::Light => "light",
            Theme::System => "system",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    pub fn preference(self) -> egui::ThemePreference {
        match self {
            Theme::Dark => egui::ThemePreference::Dark,
            Theme::Light => egui::ThemePreference::Light,
            Theme::System => egui::ThemePreference::System,
        }
    }
}

/// The dock's state: which tab each group shows, whether the
/// timeline is open, and the groups' heights in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dock {
    /// The animation timeline along the bottom is open.
    pub timeline: bool,
    /// Tiles or Terrain.
    pub tiles_tab: usize,
    /// Layers or History.
    pub layers_tab: usize,
    /// Info, Agent or Reference.
    pub info_tab: usize,
    /// Preview, palette, tiles and info groups' heights, and the timeline's.
    pub heights: [f32; 5],
}

/// The groups' heights when nothing is remembered.
pub const DOCK_HEIGHTS: [f32; 5] = [128.0, 92.0, 150.0, 148.0, 170.0];

/// Which arrangement of the dock the saved heights belong to. Heights saved
/// for another arrangement are dropped, so a changed layout starts from its
/// own defaults rather than sizes meant for different groups.
const DOCK_LAYOUT: u64 = 3;

impl Default for Dock {
    fn default() -> Self {
        Self {
            timeline: true,
            tiles_tab: 0,
            layers_tab: 0,
            info_tab: 0,
            heights: DOCK_HEIGHTS,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Prefs {
    /// The window's inner size in points, if remembered.
    pub size: Option<[f32; 2]>,
    pub maximized: bool,
    pub side_width: f32,
    pub dock: Dock,
    /// The preview's zoom; 0 fits the picture in the panel.
    pub preview_zoom: u32,
    /// Minutes between recovery copies; 0 turns autosave off.
    pub autosave_minutes: u32,
    /// The pixel grid shows when zoomed in far enough.
    pub grid: bool,
    /// On tiled documents: lines between the tiles, each linked slot's
    /// tile number, and the preview's 3×3 copy of the tile under the
    /// pointer.
    pub tile_grid: bool,
    pub tile_numbers: bool,
    pub seamless: bool,
    /// The Tiles panel's thumbnails, in points along a tile's longer
    /// side, and its columns (0 fits as many as the panel has room for).
    pub tile_thumbnail: u32,
    pub tile_columns: u32,
    /// Onion skin: the frames before and after the current one, ghosted.
    pub onion_previous: bool,
    pub onion_next: bool,
    /// Onion skins go over the frame (showing only what differs from it)
    /// or under it; how strongly they show, in percent; and how many
    /// frames each way.
    pub onion_over: bool,
    pub onion_opacity: u32,
    pub onion_frames: u32,
    /// Animation exports: the folder last written to, whether to open it
    /// after writing, and the sheet's columns (0: one row per animation).
    pub export_folder: Option<std::path::PathBuf>,
    pub open_after_export: bool,
    pub sheet_columns: u32,
    pub theme: Theme,
    pub tools: Settings,
    /// The largest brush the size bar and [ ] give.
    pub brush_limit: u32,
    /// Palette swatches, in points across.
    pub swatch: u32,
    /// Tile numbers on the canvas in hexadecimal.
    pub hex_tile_numbers: bool,
    /// A double click with the selection tool selects that tile.
    pub double_click_tile: bool,
    /// Pressing the other mouse button while drawing cancels the stroke.
    pub other_button_cancels: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            size: None,
            maximized: false,
            side_width: SIDE_WIDTH,
            dock: Dock::default(),
            preview_zoom: 0,
            autosave_minutes: AUTOSAVE_MINUTES,
            grid: true,
            tile_grid: true,
            tile_numbers: false,
            seamless: false,
            tile_thumbnail: 32,
            tile_columns: 0,
            onion_previous: false,
            onion_next: false,
            onion_over: true,
            onion_opacity: ONION_OPACITY,
            onion_frames: 1,
            export_folder: None,
            open_after_export: false,
            sheet_columns: 0,
            theme: Theme::Dark,
            tools: Settings::default(),
            brush_limit: BRUSH_LIMIT,
            swatch: SWATCH,
            hex_tile_numbers: false,
            double_click_tile: true,
            other_button_cancels: true,
        }
    }
}

impl Prefs {
    /// Reads the remembered preferences; anything missing or wrong keeps
    /// its default, so an old or damaged file never stops the window.
    pub fn load(file: &Path) -> Self {
        Self::from_json(&files::read_setting(file, "window"))
    }

    pub fn save(&self, file: &Path) {
        files::write_setting(file, "window", self.to_json());
    }

    pub fn to_json(&self) -> Value {
        let d = &self.dock;
        json!({
            "size": self.size,
            "maximized": self.maximized,
            "side_width": self.side_width,
            "dock": {
                "timeline": d.timeline,
                "tiles_tab": d.tiles_tab,
                "layers_tab": d.layers_tab,
                "info_tab": d.info_tab,
                "layout": DOCK_LAYOUT,
                "heights": d.heights,
            },
            "preview_zoom": self.preview_zoom,
            "autosave_minutes": self.autosave_minutes,
            "grid": self.grid,
            "tile_grid": self.tile_grid,
            "tile_numbers": self.tile_numbers,
            "seamless": self.seamless,
            "tile_thumbnail": self.tile_thumbnail,
            "tile_columns": self.tile_columns,
            "onion_previous": self.onion_previous,
            "onion_next": self.onion_next,
            "onion_over": self.onion_over,
            "onion_opacity": self.onion_opacity,
            "onion_frames": self.onion_frames,
            "export_folder": self.export_folder.as_ref().map(|f| f.display().to_string()),
            "open_after_export": self.open_after_export,
            "sheet_columns": self.sheet_columns,
            "theme": self.theme.name(),
            "tools": self.tools.to_json(),
            "brush_limit": self.brush_limit,
            "swatch": self.swatch,
            "hex_tile_numbers": self.hex_tile_numbers,
            "double_click_tile": self.double_click_tile,
            "other_button_cancels": self.other_button_cancels,
        })
    }

    pub fn from_json(v: &Value) -> Self {
        let d = Self::default();
        let size = v["size"].as_array().and_then(|a| match a.as_slice() {
            [w, h] => {
                let (w, h) = (w.as_f64()? as f32, h.as_f64()? as f32);
                (w >= 100.0 && h >= 100.0 && w < 20_000.0 && h < 20_000.0).then_some([w, h])
            }
            _ => None,
        });
        let dock = &v["dock"];
        let tab = |name: &str, count: usize| {
            dock[name]
                .as_u64()
                .map_or(0, |t| (t as usize).min(count - 1))
        };
        let mut heights = DOCK_HEIGHTS;
        if dock["layout"].as_u64() == Some(DOCK_LAYOUT)
            && let Some(a) = dock["heights"].as_array()
        {
            for (h, v) in heights.iter_mut().zip(a) {
                if let Some(x) = v.as_f64() {
                    *h = (x as f32).clamp(40.0, 2000.0);
                }
            }
        }
        Self {
            size,
            maximized: v["maximized"].as_bool().unwrap_or(d.maximized),
            side_width: v["side_width"]
                .as_f64()
                .map_or(d.side_width, |w| (w as f32).clamp(160.0, 1200.0)),
            dock: Dock {
                timeline: dock["timeline"].as_bool().unwrap_or(true),
                tiles_tab: tab("tiles_tab", 2),
                layers_tab: tab("layers_tab", 2),
                info_tab: tab("info_tab", 3),
                heights,
            },
            preview_zoom: v["preview_zoom"]
                .as_u64()
                .map_or(d.preview_zoom, |z| (z as u32).min(MAX_PREVIEW_ZOOM)),
            autosave_minutes: v["autosave_minutes"]
                .as_u64()
                .map_or(d.autosave_minutes, |m| (m as u32).min(MAX_AUTOSAVE_MINUTES)),
            grid: v["grid"].as_bool().unwrap_or(d.grid),
            tile_grid: v["tile_grid"].as_bool().unwrap_or(d.tile_grid),
            tile_numbers: v["tile_numbers"].as_bool().unwrap_or(d.tile_numbers),
            seamless: v["seamless"].as_bool().unwrap_or(d.seamless),
            tile_thumbnail: v["tile_thumbnail"]
                .as_u64()
                .and_then(|t| TILE_THUMBNAILS.into_iter().find(|&s| s as u64 == t))
                .unwrap_or(d.tile_thumbnail),
            tile_columns: v["tile_columns"]
                .as_u64()
                .map_or(d.tile_columns, |c| (c as u32).min(MAX_TILE_COLUMNS)),
            onion_previous: v["onion_previous"].as_bool().unwrap_or(d.onion_previous),
            onion_next: v["onion_next"].as_bool().unwrap_or(d.onion_next),
            onion_over: v["onion_over"].as_bool().unwrap_or(d.onion_over),
            onion_opacity: v["onion_opacity"].as_u64().map_or(d.onion_opacity, |n| {
                (n as u32).clamp(MIN_ONION_OPACITY, 100)
            }),
            onion_frames: v["onion_frames"]
                .as_u64()
                .map_or(d.onion_frames, |n| (n as u32).clamp(1, MAX_ONION_FRAMES)),
            export_folder: v["export_folder"].as_str().map(std::path::PathBuf::from),
            open_after_export: v["open_after_export"]
                .as_bool()
                .unwrap_or(d.open_after_export),
            sheet_columns: v["sheet_columns"]
                .as_u64()
                .map_or(d.sheet_columns, |c| (c as u32).min(MAX_SHEET_COLUMNS)),
            theme: v["theme"]
                .as_str()
                .and_then(Theme::from_name)
                .unwrap_or(d.theme),
            tools: Settings::from_json(&v["tools"]),
            brush_limit: v["brush_limit"].as_u64().map_or(d.brush_limit, |n| {
                (n as u32).clamp(MIN_BRUSH_LIMIT, ochre_core::shapes::MAX_BRUSH)
            }),
            swatch: v["swatch"].as_u64().map_or(d.swatch, |n| {
                (n as u32).clamp(*SWATCH_SIZES.start(), *SWATCH_SIZES.end())
            }),
            hex_tile_numbers: v["hex_tile_numbers"]
                .as_bool()
                .unwrap_or(d.hex_tile_numbers),
            double_click_tile: v["double_click_tile"]
                .as_bool()
                .unwrap_or(d.double_click_tile),
            other_button_cancels: v["other_button_cancels"]
                .as_bool()
                .unwrap_or(d.other_button_cancels),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{PenMode, Tool};

    #[test]
    fn the_theme_is_dark_by_default_and_remembered() {
        assert_eq!(Prefs::default().theme, Theme::Dark);
        for t in Theme::ALL {
            let p = Prefs {
                theme: t,
                ..Prefs::default()
            };
            assert_eq!(Prefs::from_json(&p.to_json()).theme, t);
        }
        let odd = json!({"theme": "purple"});
        assert_eq!(Prefs::from_json(&odd).theme, Theme::Dark);
    }

    #[test]
    fn preferences_survive_a_restart_and_bad_values_are_ignored() {
        let dir = std::env::temp_dir().join(format!("ochre-prefs-{}", std::process::id()));
        let file = dir.join("settings.json");
        let _ = std::fs::remove_dir_all(&dir);
        let fresh = Prefs::load(&file);
        assert_eq!(fresh.autosave_minutes, AUTOSAVE_MINUTES);
        assert!(fresh.size.is_none());

        let mut prefs = Prefs {
            size: Some([1280.0, 800.0]),
            maximized: true,
            side_width: 320.0,
            preview_zoom: 3,
            autosave_minutes: 5,
            grid: false,
            tile_numbers: true,
            seamless: true,
            onion_next: true,
            tile_thumbnail: 64,
            tile_columns: 4,
            export_folder: Some("C:/art/out".into()),
            open_after_export: true,
            sheet_columns: 6,
            brush_limit: 48,
            swatch: 24,
            hex_tile_numbers: true,
            double_click_tile: false,
            other_button_cancels: false,
            ..Prefs::default()
        };
        prefs.dock.layers_tab = 1;
        prefs.dock.info_tab = 2;
        prefs.dock.timeline = false;
        prefs.dock.heights[2] = 240.0;
        prefs.tools.pen.size = 4;
        prefs.tools.pen_mode = PenMode::Shade;
        prefs.tools.last_shape = Tool::Ellipse;
        prefs.tools.contiguous = false;
        prefs.save(&file);
        files::write_setting(&file, "recent_documents", json!(["a.ochre"]));

        let again = Prefs::load(&file);
        assert_eq!(again.size, Some([1280.0, 800.0]));
        assert!(again.maximized && !again.grid);
        assert!(again.tile_grid && again.tile_numbers && again.seamless);
        assert!(!again.onion_previous && again.onion_next);
        assert_eq!((again.tile_thumbnail, again.tile_columns), (64, 4));
        assert_eq!(again.export_folder, Some("C:/art/out".into()));
        assert!(again.open_after_export);
        assert_eq!(again.sheet_columns, 6);
        assert_eq!((again.brush_limit, again.swatch), (48, 24));
        assert!(again.hex_tile_numbers && !again.double_click_tile && !again.other_button_cancels);
        assert_eq!(
            (again.side_width, again.preview_zoom, again.autosave_minutes),
            (320.0, 3, 5)
        );
        assert_eq!(again.dock, prefs.dock);
        assert_eq!(again.tools.pen.size, 4);
        assert_eq!(again.tools.pen_mode, PenMode::Shade);
        assert_eq!(again.tools.last_shape, Tool::Ellipse);
        assert!(!again.tools.contiguous);
        assert_eq!(
            files::read_setting(&file, "recent_documents"),
            json!(["a.ochre"])
        );

        let odd = Prefs::from_json(&json!({
            "size": [5, 5],
            "side_width": "wide",
            "preview_zoom": 99,
            "autosave_minutes": 1000,
            "tile_thumbnail": 33,
            "tile_columns": 500,
            "brush_limit": 2,
            "swatch": 100,
            "tools": {"pen": {"size": 500, "shape": "star"}},
            "dock": {"heights": [300, 300, 300, 300, 300], "layers_tab": 1},
        }));
        // Heights saved for an earlier dock layout are not used; tabs are.
        assert_eq!(odd.dock.heights, DOCK_HEIGHTS);
        assert_eq!(odd.dock.layers_tab, 1);
        assert_eq!(odd.size, None);
        assert_eq!(odd.side_width, SIDE_WIDTH);
        assert_eq!(odd.preview_zoom, MAX_PREVIEW_ZOOM);
        assert_eq!(odd.autosave_minutes, MAX_AUTOSAVE_MINUTES);
        assert_eq!(
            (odd.tile_thumbnail, odd.tile_columns),
            (32, MAX_TILE_COLUMNS)
        );
        assert_eq!(odd.tools.pen.size, ochre_core::shapes::MAX_BRUSH);
        assert_eq!((odd.brush_limit, odd.swatch), (MIN_BRUSH_LIMIT, 32));
        assert!(odd.double_click_tile && odd.other_button_cancels);

        // Notepad may save the file with a byte-order mark.
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("\u{feff}{text}")).unwrap();
        assert_eq!(Prefs::load(&file).preview_zoom, 3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
