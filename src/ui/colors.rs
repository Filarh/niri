//! Colors of the small built-in dialogs, taken from the ones the user already set elsewhere.

use niri_config::{Color, Config};
use pangocairo::cairo;

/// How much of the text color goes into the background of a key name.
const KEY_MIX: f64 = 0.12;

type Rgb = [f64; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiColors {
    pub background: Rgb,
    pub text: Rgb,
    pub accent: Rgb,
    pub danger: Rgb,
}

impl UiColors {
    pub fn new(config: &Config) -> Self {
        let reveal = &config.fullscreen_reveal;
        let ring = &config.layout.focus_ring;
        Self {
            background: rgb(reveal.background_color),
            text: rgb(reveal.text_color),
            accent: rgb(ring.active_color),
            danger: rgb(ring.urgent_color),
        }
    }

    /// Background behind key names and paths.
    pub fn key(&self) -> Rgb {
        let mix = |i: usize| self.background[i] + (self.text[i] - self.background[i]) * KEY_MIX;
        [mix(0), mix(1), mix(2)]
    }

    pub fn key_hex(&self) -> String {
        let [r, g, b] = self.key().map(|x| (x * 255.).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

pub fn set_source(cr: &cairo::Context, [r, g, b]: Rgb) {
    cr.set_source_rgb(r, g, b);
}

fn rgb(color: Color) -> Rgb {
    let [r, g, b, _] = color.to_array_unpremul();
    [r, g, b].map(|x| f64::from(x.clamp(0., 1.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_follow_the_config() {
        let config = Config::parse_mem(
            r##"
            fullscreen-reveal {
                background-color "#000000"
                text-color "#ffffff"
            }
            layout {
                focus-ring {
                    active-color "#0000ff"
                    urgent-color "#ff0000"
                }
            }
            "##,
        )
        .unwrap();
        let colors = UiColors::new(&config);
        assert_eq!(colors.accent, [0., 0., 1.]);
        assert_eq!(colors.danger, [1., 0., 0.]);
        assert_eq!(colors.key_hex(), "#1f1f1f");
    }
}
