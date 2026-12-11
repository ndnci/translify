//! Design tokens: colours of the light and dark themes and the type scale.
//!
//! Every pairing of text and background meets WCAG AA for normal text (4.5:1), checked by the
//! test below. State is never told by colour alone: components pair it with an icon or a word.

use gpui::{Global, Hsla, Rgba, WindowAppearance};

fn hex(value: u32) -> Hsla {
    Rgba { r: ((value >> 16) & 0xff) as f32 / 255.0, g: ((value >> 8) & 0xff) as f32 / 255.0, b: (value & 0xff) as f32 / 255.0, a: 1.0 }
        .into()
}

/// A colour for a kind or a state, with the soft background it is shown on.
#[derive(Debug, Clone, Copy)]
pub struct Tone {
    pub fg: Hsla,
    pub bg: Hsla,
}

#[derive(Debug, Clone)]
pub struct Theme {
    /// Window background.
    pub bg: Hsla,
    /// Cards, panels and the cells of the grid.
    pub surface: Hsla,
    /// The sidebar, headers, inset areas.
    pub surface_alt: Hsla,
    pub hover: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    /// Text on `accent`.
    pub on_accent: Hsla,
    pub accent_text: Hsla,
    pub success: Tone,
    pub warning: Tone,
    pub danger: Tone,
    pub focus: Hsla,
    /// Selected text.
    pub selection: Hsla,
    /// Information, and the keys of the configuration.
    pub info: Tone,
    /// Literals of the configuration.
    pub literal: Tone,
}

impl Theme {
    pub fn light() -> Theme {
        Theme {
            bg: hex(0xF5F7FA),
            surface: hex(0xFFFFFF),
            surface_alt: hex(0xEEF2F7),
            hover: hex(0xE7ECF3),
            border: hex(0xDDE3EC),
            border_strong: hex(0xC3CCD9),
            text: hex(0x0E1726),
            text_muted: hex(0x465366),
            text_faint: hex(0x566275),
            accent: hex(0x0B5CD5),
            accent_hover: hex(0x0A4AAD),
            on_accent: hex(0xFFFFFF),
            accent_text: hex(0x0B5CD5),
            success: Tone { fg: hex(0x065F46), bg: hex(0xD1FAE5) },
            warning: Tone { fg: hex(0x8A3B0B), bg: hex(0xFEF0C7) },
            danger: Tone { fg: hex(0xB42318), bg: hex(0xFEE4E2) },
            focus: hex(0x2563EB),
            selection: hex(0xCFE0FB),
            info: Tone { fg: hex(0x1E4FC2), bg: hex(0xDCE8FD) },
            literal: Tone { fg: hex(0x6D28D9), bg: hex(0xEDE9FE) },
        }
    }

    pub fn dark() -> Theme {
        Theme {
            bg: hex(0x0B0F16),
            surface: hex(0x121823),
            surface_alt: hex(0x0E131C),
            hover: hex(0x1A2230),
            border: hex(0x222B3A),
            border_strong: hex(0x344157),
            text: hex(0xE6ECF5),
            text_muted: hex(0xA9B4C6),
            text_faint: hex(0x8A97AB),
            accent: hex(0x60A5FA),
            accent_hover: hex(0x93C5FD),
            on_accent: hex(0x04203F),
            accent_text: hex(0x7DB4FB),
            success: Tone { fg: hex(0x6EE7B7), bg: hex(0x0E3B2A) },
            warning: Tone { fg: hex(0xFCD34D), bg: hex(0x3B2B08) },
            danger: Tone { fg: hex(0xFDA29B), bg: hex(0x3F1512) },
            focus: hex(0x93C5FD),
            selection: hex(0x1D3B66),
            info: Tone { fg: hex(0x93C5FD), bg: hex(0x112847) },
            literal: Tone { fg: hex(0xC4B5FD), bg: hex(0x2A1B4D) },
        }
    }

    pub fn for_appearance(appearance: WindowAppearance) -> Theme {
        if matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark) { Theme::dark() } else { Theme::light() }
    }
}

impl Global for Theme {}

/// Text sizes, in rems.
pub mod size {
    pub const SMALL: f32 = 0.8;
    pub const BODY: f32 = 0.93;
    pub const LEAD: f32 = 1.07;
    pub const TITLE: f32 = 1.33;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Hsla) -> f32 {
        let rgb = c.to_rgb();
        let channel = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * channel(rgb.r) + 0.7152 * channel(rgb.g) + 0.0722 * channel(rgb.b)
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_meets_wcag_aa_in_both_themes() {
        for (name, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
            for surface in [theme.bg, theme.surface, theme.surface_alt, theme.hover] {
                for (role, text) in
                    [("text", theme.text), ("muted", theme.text_muted), ("faint", theme.text_faint), ("accent", theme.accent_text)]
                {
                    let ratio = contrast(text, surface);
                    assert!(ratio >= 4.5, "{role} on a surface of the {name} theme: {ratio:.2}");
                }
            }
            assert!(contrast(theme.on_accent, theme.accent) >= 4.5, "{name}: text on the accent");
            assert!(contrast(theme.on_accent, theme.accent_hover) >= 4.5, "{name}: text on the hovered accent");
            for tone in [theme.success, theme.warning, theme.danger, theme.info, theme.literal] {
                assert!(contrast(tone.fg, tone.bg) >= 4.5, "{name}: a tone on its background");
                assert!(contrast(tone.fg, theme.surface) >= 4.5, "{name}: a tone on a surface");
            }
            for surface in [theme.surface, theme.bg] {
                assert!(contrast(theme.text, theme.selection) >= 4.5, "{name}: selected text");
                assert!(contrast(theme.focus, surface) >= 3.0, "{name}: the focus ring");
            }
        }
    }
}
