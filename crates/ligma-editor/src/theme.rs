//! The app's colors, from the file that the web app loads as a style sheet.

use std::sync::LazyLock;

const FILE: &str = include_str!("../../../design/look.css");

macro_rules! theme {
    ($($name:ident $css:literal)*) => {
        /// Colors as `#rrggbb`. What each is for is in `design/look.css`.
        pub struct Theme {
            $(pub $name: &'static str,)*
        }

        impl Theme {
            fn read(css: &'static str) -> Theme {
                Theme { $($name: find(css, $css),)* }
            }
        }

        #[cfg(test)]
        const NAMES: &[&str] = &[$($css),*];
    };
}

theme! {
    panel "panel"
    canvas "canvas"
    well "well"
    raised "raised"
    line "line"
    ink "ink"
    mid "mid"
    accent "accent"
    on_accent "on-accent"
    tint "tint"
    on_tint "on-tint"
    danger "danger"
    select "select"
    select_soft "select-soft"
}

/// Black for a name that isn't there, which a test rules out.
fn find(css: &'static str, name: &str) -> &'static str {
    css.lines()
        .filter_map(|l| l.trim().strip_prefix("--")?.split_once(": "))
        .find(|(n, _)| *n == name)
        .and_then(|(_, rest)| rest.split(';').next())
        .unwrap_or("#000000")
}

/// The light and the dark half of the file.
fn halves() -> (&'static str, &'static str) {
    FILE.split_once("@media").unwrap_or((FILE, FILE))
}

pub fn theme(dark: bool) -> &'static Theme {
    static LIGHT: LazyLock<Theme> = LazyLock::new(|| Theme::read(halves().0));
    static DARK: LazyLock<Theme> = LazyLock::new(|| Theme::read(halves().1));
    if dark { &DARK } else { &LIGHT }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_is_in_both_halves() {
        let (light, dark) = halves();
        for half in [light, dark] {
            let names: Vec<&str> =
                half.lines().filter_map(|l| Some(l.trim().strip_prefix("--")?.split_once(": ")?.0)).collect();
            assert_eq!(names, NAMES);
            for name in NAMES {
                let color = find(half, name);
                assert!(color.len() == 7 && color[1..].bytes().all(|c| c.is_ascii_hexdigit()), "{name}: {color}");
            }
        }
    }

    /// Small text needs a contrast of 4.5 to 1 to be read with ease.
    #[test]
    fn text_stands_out() {
        fn light(hex: &str) -> f64 {
            let part = |i: usize| {
                let c = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(1) + 0.7152 * part(3) + 0.0722 * part(5)
        }
        for dark in [false, true] {
            let t = theme(dark);
            for (text, behind) in [
                (t.ink, t.panel), (t.ink, t.well), (t.mid, t.panel), (t.mid, t.well), (t.mid, t.canvas),
                (t.accent, t.panel), (t.accent, t.canvas), (t.on_accent, t.accent), (t.on_tint, t.tint),
                (t.danger, t.panel),
            ] {
                let (a, b) = (light(text), light(behind));
                let contrast = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(contrast >= 4.5, "{text} on {behind}: {contrast:.2}");
            }
        }
    }
}
