//! Icons and fonts, embedded in the binary.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! embed {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")) as &[u8])),*]
    };
}

const ICONS: &[(&str, &[u8])] = embed!(
    "alert",
    "check",
    "chevron-left",
    "close",
    "copy",
    "dot",
    "eye",
    "file",
    "filter",
    "folder",
    "folder-plus",
    "globe",
    "info",
    "layers",
    "pencil",
    "play",
    "plus",
    "pulse",
    "refresh",
    "save",
    "search",
    "settings",
    "sparkles",
    "squares",
    "table",
    "trash",
);

/// The interface font. On Linux GPUI's default font is rarely installed, so Translify brings
/// Inter (SIL Open Font Licence 1.1, see assets/fonts/OFL-Inter.txt); macOS and Windows keep
/// their system font.
#[cfg(target_os = "linux")]
pub const UI_FONT: &str = "Inter";
#[cfg(not(target_os = "linux"))]
pub const UI_FONT: &str = ".SystemUIFont";

/// The font of code: specification files and logs. On Linux, where GPUI does not resolve the
/// `monospace` alias, Translify brings JetBrains Mono (SIL Open Font Licence 1.1, see
/// assets/fonts/OFL-JetBrainsMono.txt).
#[cfg(target_os = "macos")]
pub const CODE_FONT: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const CODE_FONT: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const CODE_FONT: &str = "JetBrains Mono";

#[cfg(target_os = "linux")]
pub const FONTS: [&[u8]; 5] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
];
#[cfg(not(target_os = "linux"))]
pub const FONTS: [&[u8]; 0] = [];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(path
            .strip_prefix("icons/")
            .and_then(|path| path.strip_suffix(".svg"))
            .and_then(|name| ICONS.iter().find(|(icon, _)| *icon == name))
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(if path.starts_with("icons") {
            ICONS.iter().map(|(name, _)| SharedString::from(format!("icons/{name}.svg"))).collect()
        } else {
            Vec::new()
        })
    }
}
