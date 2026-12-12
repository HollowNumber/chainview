//! Color themes built from the Catppuccin Frappé and Latte palettes.
//!
//! A [`Theme`] names colors by the role they play in the interface (the
//! canvas, a floating card, the selected proposition) rather than by palette
//! entry, so drawing code never has to know whether it is painting on a dark
//! or a light background. [`ThemeKind`] picks one of the two themes and is
//! what the viewer stores and toggles.
//!
//! The two themes map the palettes slightly differently. Frappé draws dark
//! `mantle` cards over a `base` canvas, the usual Catppuccin arrangement for
//! secondary panes. Latte inverts it: the canvas is the slightly darker
//! `mantle` and cards are the brighter `base`, because a card darker than the
//! page reads as a gray slab on a light theme.

use gpui::{Hsla, Rgba, WindowAppearance};

/// Which of the built-in themes is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeKind {
    /// Catppuccin Frappé, a muted dark theme.
    Frappe,
    /// Catppuccin Latte, a light theme.
    Latte,
}

impl ThemeKind {
    /// Returns the theme that matches the system's light or dark appearance.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::theme::ThemeKind;
    /// use gpui::WindowAppearance;
    ///
    /// assert_eq!(ThemeKind::for_appearance(WindowAppearance::Dark), ThemeKind::Frappe);
    /// assert_eq!(ThemeKind::for_appearance(WindowAppearance::Light), ThemeKind::Latte);
    /// ```
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Frappe,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Latte,
        }
    }

    /// Returns the other theme.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::theme::ThemeKind;
    ///
    /// assert_eq!(ThemeKind::Frappe.toggled(), ThemeKind::Latte);
    /// assert_eq!(ThemeKind::Latte.toggled(), ThemeKind::Frappe);
    /// ```
    pub fn toggled(self) -> Self {
        match self {
            Self::Frappe => Self::Latte,
            Self::Latte => Self::Frappe,
        }
    }

    /// Returns the colors of this theme.
    pub fn theme(self) -> Theme {
        match self {
            Self::Frappe => Theme::frappe(),
            Self::Latte => Theme::latte(),
        }
    }
}

/// The colors of one theme, named by what they are used for.
///
/// Every color is opaque. Drawing code that needs translucency applies it
/// with [`with_alpha`], so the same theme works for both solid fills and
/// faded graph elements.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// The theme this value was built from.
    pub kind: ThemeKind,
    /// Display name, such as `"Catppuccin Frappé"`.
    pub name: &'static str,
    /// Whether the theme has light text on a dark background.
    pub dark: bool,

    /// Background of the graph canvas, which fills the window.
    pub canvas: Rgba,
    /// Background of the floating cards drawn over the canvas.
    pub card: Rgba,
    /// Outline of cards, inputs and dividers.
    pub border: Rgba,
    /// Background of text inputs and inset blocks inside a card.
    pub field: Rgba,
    /// Background of a hovered row or button.
    pub hover: Rgba,
    /// Background of the keyboard cursor's row in a list.
    pub active: Rgba,
    /// Color of the drop shadow under cards. Unlike the other fields, this
    /// one carries its own alpha, since dark themes need a much stronger
    /// shadow than light ones to be visible at all.
    pub shadow: Hsla,

    /// Primary text.
    pub text: Rgba,
    /// Secondary text, such as statements under a name.
    pub text_muted: Rgba,
    /// Tertiary text, such as section labels and hints.
    pub text_faint: Rgba,
    /// Accent for focus outlines, the list cursor and toggled controls.
    pub accent: Rgba,
    /// Color of the characters a search query matched.
    pub matched: Rgba,
    /// Color of warnings, such as nodes without a stored position.
    pub warning: Rgba,

    /// The selected proposition.
    pub selected: Rgba,
    /// Propositions and chains in the derivation of the selection.
    pub premise: Rgba,
    /// Conclusions the selection directly supports.
    pub consequence: Rgba,
    /// Unhighlighted nodes when nothing is selected.
    pub node: Rgba,
    /// Unhighlighted nodes while something is selected.
    pub node_dim: Rgba,
    /// Unhighlighted edges when nothing is selected.
    pub edge: Rgba,
    /// Unhighlighted edges while something is selected.
    pub edge_dim: Rgba,
    /// Labels of unhighlighted nodes when nothing is selected.
    pub label: Rgba,
    /// Labels of unhighlighted nodes while something is selected.
    pub label_dim: Rgba,
    /// Backing plate behind the labels of highlighted nodes.
    pub label_plate: Rgba,
}

/// Converts a `0xRRGGBB` literal to an opaque color.
///
/// Unlike [`gpui::rgb`], this is a `const fn`, so palettes can be written as
/// constants.
///
/// # Examples
///
/// ```
/// use chainview::theme::hex;
///
/// let c = hex(0xff8000);
/// assert_eq!((c.r, c.g, c.b, c.a), (1.0, 128.0 / 255.0, 0.0, 1.0));
/// ```
pub const fn hex(rgb: u32) -> Rgba {
    Rgba {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

/// Returns `color` with its alpha replaced by `alpha`.
///
/// # Examples
///
/// ```
/// use chainview::theme::{hex, with_alpha};
///
/// assert_eq!(with_alpha(hex(0xffffff), 0.25).a, 0.25);
/// ```
pub fn with_alpha(color: Rgba, alpha: f32) -> Hsla {
    let mut c: Hsla = color.into();
    c.a = alpha;
    c
}

/// Returns the hue, in degrees, of the region for the chat with id `id`.
///
/// This is LearnHarness's cluster hue: a polynomial hash of the id's UTF-16
/// code units, so each chat keeps its color across runs and both apps agree
/// on it.
///
/// # Examples
///
/// ```
/// use chainview::theme::region_hue;
///
/// assert_eq!(region_hue(""), 0.0);
/// assert_eq!(region_hue("a"), 97.0);
/// // ('a' * 31 + 'b') % 360
/// assert_eq!(region_hue("ab"), 225.0);
/// ```
pub fn region_hue(id: &str) -> f32 {
    let mut h: u32 = 0;
    for unit in id.encode_utf16() {
        h = (h * 31 + u32::from(unit)) % 360;
    }
    h as f32
}

impl Theme {
    /// Returns the fill color of a region with hue `hue`, at full alpha.
    ///
    /// Saturation and lightness are LearnHarness's: 65% saturation, and 60%
    /// lightness on dark themes or 42% on light ones, so the tint reads on
    /// either background.
    pub fn region_fill(&self, hue: f32) -> Hsla {
        let l = if self.dark { 0.60 } else { 0.42 };
        gpui::hsla(hue / 360.0, 0.65, l, 1.0)
    }

    /// Returns the color of a region's label, and of the chat's marker in
    /// the panels, at full alpha.
    ///
    /// Lighter than the fill on dark themes and darker on light ones, so it
    /// stays legible on top of the region.
    pub fn region_label(&self, hue: f32) -> Hsla {
        let l = if self.dark { 0.78 } else { 0.30 };
        gpui::hsla(hue / 360.0, 0.55, l, 1.0)
    }

    /// Returns the Catppuccin Frappé theme.
    pub fn frappe() -> Self {
        Self {
            kind: ThemeKind::Frappe,
            name: "Catppuccin Frappé",
            dark: true,
            canvas: hex(0x303446), // base
            card: hex(0x292c3c),   // mantle
            border: hex(0x414559), // surface0
            field: hex(0x232634),  // crust
            hover: hex(0x414559),  // surface0
            active: hex(0x414559), // surface0
            shadow: gpui::hsla(0.0, 0.0, 0.0, 0.35),
            text: hex(0xc6d0f5),        // text
            text_muted: hex(0xa5adce),  // subtext0
            text_faint: hex(0x838ba7),  // overlay1
            accent: hex(0xca9ee6),      // mauve
            matched: hex(0xef9f76),     // peach
            warning: hex(0xe5c890),     // yellow
            selected: hex(0xef9f76),    // peach
            premise: hex(0x8caaee),     // blue
            consequence: hex(0xa6d189), // green
            node: hex(0xbabbf1),        // lavender
            node_dim: hex(0x626880),    // surface2
            edge: hex(0x737994),        // overlay0
            edge_dim: hex(0x51576d),    // surface1
            label: hex(0xa5adce),       // subtext0
            label_dim: hex(0x838ba7),   // overlay1
            label_plate: hex(0x232634), // crust
        }
    }

    /// Returns the Catppuccin Latte theme.
    pub fn latte() -> Self {
        Self {
            kind: ThemeKind::Latte,
            name: "Catppuccin Latte",
            dark: false,
            canvas: hex(0xe6e9ef), // mantle
            card: hex(0xeff1f5),   // base
            border: hex(0xccd0da), // surface0
            field: hex(0xe6e9ef),  // mantle
            hover: hex(0xdce0e8),  // crust
            active: hex(0xccd0da), // surface0
            shadow: gpui::hsla(230.0 / 360.0, 0.2, 0.3, 0.14),
            text: hex(0x4c4f69),        // text
            text_muted: hex(0x6c6f85),  // subtext0
            text_faint: hex(0x8c8fa1),  // overlay1
            accent: hex(0x8839ef),      // mauve
            matched: hex(0xfe640b),     // peach
            warning: hex(0xdf8e1d),     // yellow
            selected: hex(0xfe640b),    // peach
            premise: hex(0x1e66f5),     // blue
            consequence: hex(0x40a02b), // green
            node: hex(0x7287fd),        // lavender
            node_dim: hex(0xacb0be),    // surface2
            edge: hex(0x9ca0b0),        // overlay0
            edge_dim: hex(0xbcc0cc),    // surface1
            label: hex(0x6c6f85),       // subtext0
            label_dim: hex(0x8c8fa1),   // overlay1
            label_plate: hex(0xeff1f5), // base
        }
    }
}
