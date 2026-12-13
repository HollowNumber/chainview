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
/// Every color except [`Theme::shadow`] is opaque; use [`with_alpha`] for
/// translucent fills.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    /// The theme this value was built from.
    pub kind: ThemeKind,
    /// Whether the theme has light text on a dark background.
    pub dark: bool,

    /// Background of the graph canvas, which fills the window.
    pub canvas: Hsla,
    /// Background of the floating cards drawn over the canvas.
    pub card: Hsla,
    /// Outline of cards, inputs and dividers.
    pub border: Hsla,
    /// Background of text inputs and inset blocks inside a card.
    pub field: Hsla,
    /// Background of a hovered row or button.
    pub hover: Hsla,
    /// Background of the keyboard cursor's row in a list.
    pub active: Hsla,
    /// Drop shadow under cards, carrying its own alpha since dark themes need
    /// a stronger shadow than light ones.
    pub shadow: Hsla,

    /// Primary text.
    pub text: Hsla,
    /// Secondary text, such as statements under a name.
    pub text_muted: Hsla,
    /// Tertiary text, such as section labels and hints.
    pub text_faint: Hsla,
    /// Accent for focus outlines, the list cursor and toggled controls.
    pub accent: Hsla,
    /// Color of the characters a search query matched.
    pub matched: Hsla,
    /// Color of warnings, such as nodes without a stored position.
    pub warning: Hsla,

    /// The selected proposition.
    pub selected: Hsla,
    /// Propositions and chains in the derivation of the selection.
    pub premise: Hsla,
    /// Conclusions the selection directly supports.
    pub consequence: Hsla,
    /// Unhighlighted nodes when nothing is selected.
    pub node: Hsla,
    /// Unhighlighted nodes while something is selected.
    pub node_dim: Hsla,
    /// Unhighlighted edges when nothing is selected.
    pub edge: Hsla,
    /// Unhighlighted edges while something is selected.
    pub edge_dim: Hsla,
    /// Labels of unhighlighted nodes when nothing is selected.
    pub label: Hsla,
    /// Labels of unhighlighted nodes while something is selected.
    pub label_dim: Hsla,
    /// Backing plate behind the labels of highlighted nodes.
    pub label_plate: Hsla,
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
pub fn with_alpha(color: impl Into<Hsla>, alpha: f32) -> Hsla {
    Hsla {
        a: alpha,
        ..color.into()
    }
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
            dark: true,
            canvas: hex(0x303446).into(), // base
            card: hex(0x292c3c).into(),   // mantle
            border: hex(0x414559).into(), // surface0
            field: hex(0x232634).into(),  // crust
            hover: hex(0x414559).into(),  // surface0
            active: hex(0x414559).into(), // surface0
            shadow: gpui::hsla(0.0, 0.0, 0.0, 0.35),
            text: hex(0xc6d0f5).into(),        // text
            text_muted: hex(0xa5adce).into(),  // subtext0
            text_faint: hex(0x838ba7).into(),  // overlay1
            accent: hex(0xca9ee6).into(),      // mauve
            matched: hex(0xef9f76).into(),     // peach
            warning: hex(0xe5c890).into(),     // yellow
            selected: hex(0xef9f76).into(),    // peach
            premise: hex(0x8caaee).into(),     // blue
            consequence: hex(0xa6d189).into(), // green
            node: hex(0xbabbf1).into(),        // lavender
            node_dim: hex(0x626880).into(),    // surface2
            edge: hex(0x737994).into(),        // overlay0
            edge_dim: hex(0x51576d).into(),    // surface1
            label: hex(0xa5adce).into(),       // subtext0
            label_dim: hex(0x838ba7).into(),   // overlay1
            label_plate: hex(0x232634).into(), // crust
        }
    }

    /// Returns the Catppuccin Latte theme.
    pub fn latte() -> Self {
        Self {
            kind: ThemeKind::Latte,
            dark: false,
            canvas: hex(0xe6e9ef).into(), // mantle
            card: hex(0xeff1f5).into(),   // base
            border: hex(0xccd0da).into(), // surface0
            field: hex(0xe6e9ef).into(),  // mantle
            hover: hex(0xdce0e8).into(),  // crust
            active: hex(0xccd0da).into(), // surface0
            shadow: gpui::hsla(230.0 / 360.0, 0.2, 0.3, 0.14),
            text: hex(0x4c4f69).into(),        // text
            text_muted: hex(0x6c6f85).into(),  // subtext0
            text_faint: hex(0x8c8fa1).into(),  // overlay1
            accent: hex(0x8839ef).into(),      // mauve
            matched: hex(0xfe640b).into(),     // peach
            warning: hex(0xdf8e1d).into(),     // yellow
            selected: hex(0xfe640b).into(),    // peach
            premise: hex(0x1e66f5).into(),     // blue
            consequence: hex(0x40a02b).into(), // green
            node: hex(0x7287fd).into(),        // lavender
            node_dim: hex(0xacb0be).into(),    // surface2
            edge: hex(0x9ca0b0).into(),        // overlay0
            edge_dim: hex(0xbcc0cc).into(),    // surface1
            label: hex(0x6c6f85).into(),       // subtext0
            label_dim: hex(0x8c8fa1).into(),   // overlay1
            label_plate: hex(0xeff1f5).into(), // base
        }
    }
}
