//! Catppuccin Mocha colors.

use gpui::{Hsla, Rgba, rgb};

pub fn base() -> Rgba {
    rgb(0x1e1e2e)
}
pub fn mantle() -> Rgba {
    rgb(0x181825)
}
pub fn crust() -> Rgba {
    rgb(0x11111b)
}
pub fn surface0() -> Rgba {
    rgb(0x313244)
}
pub fn surface1() -> Rgba {
    rgb(0x45475a)
}
pub fn surface2() -> Rgba {
    rgb(0x585b70)
}
pub fn overlay0() -> Rgba {
    rgb(0x6c7086)
}
pub fn overlay1() -> Rgba {
    rgb(0x7f849c)
}
pub fn subtext0() -> Rgba {
    rgb(0xa6adc8)
}
pub fn text() -> Rgba {
    rgb(0xcdd6f4)
}
pub fn lavender() -> Rgba {
    rgb(0xb4befe)
}
pub fn blue() -> Rgba {
    rgb(0x89b4fa)
}
pub fn green() -> Rgba {
    rgb(0xa6e3a1)
}
pub fn peach() -> Rgba {
    rgb(0xfab387)
}

/// Returns `color` with its alpha replaced.
pub fn alpha(color: Rgba, a: f32) -> Hsla {
    let mut c: Hsla = color.into();
    c.a = a;
    c
}
