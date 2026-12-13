//! Small building blocks shared by the viewer's panels.
//!
//! The visual language follows LearnHarness: chrome is set in a monospace
//! face on a 4 pixel grid, panels are rounded cards with a hairline border
//! and a soft shadow floating over the canvas, and titles use a bold serif.
//! Every function here takes the active [`Theme`] explicitly, since gpui
//! elements are plain values with no inherited theme context.
//!
//! Sizes come from a fixed type scale ([`TEXT_XS`] to [`TEXT_XL`]) and a
//! radius scale of 4, 8 and 12 pixels, so panels built from these pieces line
//! up with each other.
//!
//! Sizes are given in pixels at a scale of 1 and converted with [`u`] to
//! rems, gpui's unit relative to the window's root font size. Changing that
//! size with `Window::set_rem_size` therefore scales the whole interface,
//! as zooming does in a browser. Hairline borders stay one pixel wide.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, BoxShadow, Div, FontWeight, HighlightStyle, Rems, SharedString,
    Stateful, StyledText, Window, div, point, px, svg,
};

use crate::assets::{Icon, TITLE_FONT_FAMILY};
use crate::theme::{Theme, with_alpha};

/// Pixels per rem at a scale of 1.
pub const BASE_REM: f32 = 16.0;

/// Converts `px`, a size in pixels at a scale of 1, to rems, so it follows
/// the interface scale.
///
/// # Examples
///
/// ```
/// use chainview::ui::u;
///
/// assert_eq!(u(16.0).0, 1.0);
/// assert_eq!(u(12.0).0, 0.75);
/// ```
pub const fn u(px: f32) -> Rems {
    Rems(px / BASE_REM)
}

/// Labels, badges and key hints.
pub const TEXT_XS: Rems = u(11.0);
/// Secondary text and list rows.
pub const TEXT_SM: Rems = u(12.5);
/// Body text.
pub const TEXT_BASE: Rems = u(14.0);
/// Titles.
pub const TEXT_XL: Rems = u(20.0);

/// Distance between floating cards and the window edge, and between cards.
pub const GAP: f32 = 12.0;

/// The font families the interface uses, resolved against what is installed.
#[derive(Clone, Debug)]
pub struct Fonts {
    /// Monospace face for chrome: labels, buttons, list rows.
    pub ui: SharedString,
    /// Proportional face for prose, such as proposition statements.
    pub prose: SharedString,
    /// Bold serif face for titles.
    pub title: SharedString,
}

impl Fonts {
    /// Picks the interface fonts from those available to `cx`'s text system.
    ///
    /// The monospace face is JetBrains Mono if installed under any of its
    /// usual family names, and the platform's default monospace face
    /// otherwise. The title face is [`TITLE_FONT_FAMILY`], which must already
    /// be registered (see [`crate::assets::TITLE_FONT`]).
    pub fn resolve(cx: &App) -> Self {
        let installed = cx.text_system().all_font_names();
        let ui = [
            "JetBrains Mono",
            "JetBrainsMono Nerd Font",
            "JetBrainsMono NF",
        ]
        .into_iter()
        .find(|want| installed.iter().any(|have| have == want))
        .unwrap_or("monospace");
        Self {
            ui: ui.into(),
            prose: ".SystemUIFont".into(),
            title: TITLE_FONT_FAMILY.into(),
        }
    }
}

/// Returns a floating card: a rounded, bordered panel with a drop shadow.
///
/// The card occludes the canvas beneath it, so clicks, scrolling and hover
/// over the card never reach the graph. For a card the pointer should pass
/// through, use [`surface`].
pub fn card(theme: &Theme) -> Div {
    surface(theme).occlude()
}

/// Returns a panel styled like [`card`] that does not take the pointer:
/// the canvas beneath keeps receiving hover and clicks.
pub fn surface(theme: &Theme) -> Div {
    div()
        .rounded(u(12.0))
        .border_1()
        .border_color(theme.border)
        .bg(theme.card)
        .shadow(vec![
            BoxShadow {
                color: theme.shadow,
                offset: point(px(0.0), px(8.0)),
                blur_radius: px(24.0),
                spread_radius: px(-4.0),
                inset: false,
            },
            BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, theme.shadow.a * 0.5),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(3.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ])
}

/// Returns `icon` drawn `size` pixels square in `color`.
pub fn icon(icon: Icon, size: f32, color: impl Into<gpui::Hsla>) -> gpui::Svg {
    svg()
        .path(icon.path())
        .flex_none()
        .size(u(size))
        .text_color(color.into())
}

/// Returns a square, icon-only button.
///
/// A disabled button is drawn faded and ignores the pointer, but click
/// handlers attached by the caller still run; callers either skip attaching
/// them or make the action a no-op when disabled. A `toggled` button is drawn
/// in the accent color, for controls with an on state.
pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    glyph: Icon,
    enabled: bool,
    toggled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let color = if !enabled {
        with_alpha(theme.text_faint, 0.5)
    } else if toggled {
        theme.accent
    } else {
        theme.text_muted
    };
    let hover_text = if toggled { theme.accent } else { theme.text };
    let hover_bg = theme.hover;
    // SVGs do not inherit parent text color, so propagate hover via a group.
    let group = SharedString::new_static("icon-button");
    div()
        .id(id)
        .group(group.clone())
        .flex_none()
        .size(u(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(8.0))
        .when(toggled, |d| d.bg(with_alpha(theme.accent, 0.14)))
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(hover_bg))
        })
        .child(
            svg()
                .path(glyph.path())
                .size(u(16.0))
                .text_color(color)
                .when(enabled, |s| {
                    s.group_hover(group, move |s| s.text_color(hover_text))
                }),
        )
}

/// Returns a thin vertical rule for separating groups of toolbar buttons.
pub fn divider(theme: &Theme) -> Div {
    div()
        .flex_none()
        .w(px(1.0))
        .h(u(16.0))
        .mx_1()
        .bg(theme.border)
}

/// Returns a key hint, such as `ctrl-k`, styled like a keycap.
pub fn kbd(keys: &'static str, theme: &Theme, fonts: &Fonts) -> Div {
    div()
        .flex_none()
        .px(u(5.0))
        .h(u(18.0))
        .flex()
        .items_center()
        .rounded(u(4.0))
        .border_1()
        .border_color(theme.border)
        .bg(theme.field)
        .font_family(fonts.ui.clone())
        .text_size(TEXT_XS)
        .text_color(theme.text_faint)
        .child(keys)
}

/// Returns a small rounded count badge.
pub fn badge(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex_none()
        .px(u(6.0))
        .h(u(18.0))
        .flex()
        .items_center()
        .rounded_full()
        .bg(with_alpha(theme.text_faint, 0.14))
        .text_size(TEXT_XS)
        .text_color(theme.text_muted)
        .child(text.into())
}

/// Returns a colored dot, the marker for a node's role in the graph.
pub fn dot(color: impl Into<gpui::Hsla>, size: f32) -> Div {
    div()
        .flex_none()
        .size(u(size))
        .rounded_full()
        .bg(color.into())
}

/// Returns an uppercase section label, as used for headings inside cards.
pub fn label(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_size(TEXT_XS)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_faint)
        .child(text.to_uppercase())
}

/// Returns a title set in the bold serif face.
pub fn title(text: impl Into<SharedString>, size: Rems, theme: &Theme, fonts: &Fonts) -> Div {
    div()
        .font_family(fonts.title.clone())
        .font_weight(FontWeight::BOLD)
        .text_size(size)
        .line_height(Rems(size.0 * 1.25))
        .text_color(theme.text)
        .child(text.into())
}

/// Renders prose with inline `` `code` `` and `**bold**` spans styled.
pub fn prose(text: &str, theme: &Theme) -> AnyElement {
    let (plain, spans) = parse_prose(text);
    if spans.is_empty() {
        return SharedString::from(plain).into_any_element();
    }
    let code_style = HighlightStyle {
        color: Some(theme.text),
        background_color: Some(with_alpha(theme.text_faint, 0.18)),
        font_weight: Some(FontWeight::MEDIUM),
        ..Default::default()
    };
    let bold_style = HighlightStyle {
        color: Some(theme.text),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(SharedString::from(plain))
        .with_highlights(
            spans.into_iter().map(move |(range, is_code)| {
                (range, if is_code { code_style } else { bold_style })
            }),
        )
        .into_any_element()
}

fn parse_prose(text: &str) -> (String, Vec<(Range<usize>, bool)>) {
    if !text.contains('`') && !text.contains("**") {
        return (text.to_string(), Vec::new());
    }
    let mut out = String::with_capacity(text.len());
    let mut spans: Vec<(Range<usize>, bool)> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            let start = out.len();
            out.push_str(&after[..end]);
            spans.push((start..out.len(), true));
            rest = &after[end + 1..];
        } else if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            let start = out.len();
            out.push_str(&after[..end]);
            spans.push((start..out.len(), false));
            rest = &after[end + 2..];
        } else {
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.push(c);
                rest = chars.as_str();
            }
        }
    }
    (out, spans)
}

/// A tooltip: a short description with an optional key hint.
pub struct Tooltip {
    text: SharedString,
    keys: Option<&'static str>,
    theme: Theme,
    fonts: Fonts,
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let theme = &self.theme;
        // Tooltips render in a separate layer and do not inherit the owner's font.
        card(theme)
            .rounded(u(8.0))
            .px_2()
            .py_1()
            .flex()
            .items_center()
            .gap_2()
            .font_family(self.fonts.ui.clone())
            .text_size(TEXT_XS)
            .text_color(theme.text)
            .child(self.text.clone())
            .when_some(self.keys, |d, keys| d.child(kbd(keys, theme, &self.fonts)))
    }
}

/// Returns a tooltip builder for gpui's
/// [`tooltip`](gpui::StatefulInteractiveElement::tooltip) method.
pub fn tooltip(
    text: impl Into<SharedString>,
    keys: Option<&'static str>,
    theme: &Theme,
    fonts: &Fonts,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    let theme = *theme;
    let fonts = fonts.clone();
    move |_window, cx| {
        let text = text.clone();
        let fonts = fonts.clone();
        cx.new(|_| Tooltip {
            text,
            keys,
            theme,
            fonts,
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_prose_handles_code_bold_and_unmatched() {
        let (plain, spans) = parse_prose("Use `CR3` for **page tables** and `unclosed");
        assert_eq!(plain, "Use CR3 for page tables and `unclosed");
        assert_eq!(spans, vec![(4..7, true), (12..23, false)]);
    }
}
