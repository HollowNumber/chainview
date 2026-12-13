//! Icons and fonts compiled into the binary.
//!
//! gpui loads SVG images through an [`AssetSource`], looking them up by path.
//! [`Assets`] serves every [`Icon`] from memory, so the viewer needs no files
//! besides the ledgers it displays. Register it with
//! [`Application::with_assets`](gpui::Application::with_assets) before
//! opening a window, and register [`TITLE_FONT`] with the text system.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

/// CMU Serif Bold, the face LearnHarness uses for titles.
///
/// The font is distributed under the SIL Open Font License; the license text
/// is in `assets/fonts/OFL.txt`.
pub const TITLE_FONT: &[u8] = include_bytes!("../assets/fonts/cmunbx.ttf");

/// The family name [`TITLE_FONT`] registers under.
pub const TITLE_FONT_FAMILY: &str = "CMU Serif";

/// Application icon SVG, also written by `chainview --install-desktop`.
pub const APP_ICON: &str = include_str!("../assets/icon.svg");

/// A line icon drawn on a 24x24 grid.
///
/// Icons are stroked outlines rendered as a mask, so they take the text color
/// of the element that draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// A left-pointing chevron, for "back".
    ChevronLeft,
    /// A right-pointing chevron, for "forward" and collapsed groups.
    ChevronRight,
    /// A down-pointing chevron, for expanded groups.
    ChevronDown,
    /// A crosshair, for "frame the selection".
    Locate,
    /// Four corners, for "fit the whole graph".
    Maximize,
    /// A sun, shown while the dark theme is active.
    Sun,
    /// A crescent moon, shown while the light theme is active.
    Moon,
    /// A magnifying glass.
    Search,
    /// A window with a sidebar, for showing or hiding the sidebar.
    PanelLeft,
    /// A cross, for closing and clearing.
    X,
    /// A horizontal bar.
    Minus,
    /// A cross of two bars.
    Plus,
    /// A speech bubble, for chats.
    Chat,
    /// A keyboard, for the shortcut reference.
    Keyboard,
    /// Stacked sheets, for showing or hiding the chat regions.
    Layers,
    /// Two overlapping sheets, for copying to the clipboard.
    Copy,
    /// A winding route between two points, for the path finder.
    Route,
    /// A push pin, for pinned propositions.
    Pin,
    /// Indented lines, for the chains view.
    ListTree,
    /// A funnel, for filtering search to a chat.
    Filter,
    /// An eye with a slash, for hiding unrelated nodes.
    EyeOff,
    /// Circular arrows, for reloading the graph.
    Refresh,
}

impl Icon {
    /// Every icon, in declaration order.
    pub const ALL: [Icon; 22] = [
        Icon::ChevronLeft,
        Icon::ChevronRight,
        Icon::ChevronDown,
        Icon::Locate,
        Icon::Maximize,
        Icon::Sun,
        Icon::Moon,
        Icon::Search,
        Icon::PanelLeft,
        Icon::X,
        Icon::Minus,
        Icon::Plus,
        Icon::Chat,
        Icon::Keyboard,
        Icon::Layers,
        Icon::Copy,
        Icon::Route,
        Icon::Pin,
        Icon::ListTree,
        Icon::Filter,
        Icon::EyeOff,
        Icon::Refresh,
    ];

    /// Returns the asset path gpui uses to look the icon up.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::assets::Icon;
    ///
    /// assert_eq!(Icon::Search.path(), "icons/search.svg");
    /// ```
    pub fn path(self) -> &'static str {
        match self {
            Icon::ChevronLeft => "icons/chevron-left.svg",
            Icon::ChevronRight => "icons/chevron-right.svg",
            Icon::ChevronDown => "icons/chevron-down.svg",
            Icon::Locate => "icons/locate.svg",
            Icon::Maximize => "icons/maximize.svg",
            Icon::Sun => "icons/sun.svg",
            Icon::Moon => "icons/moon.svg",
            Icon::Search => "icons/search.svg",
            Icon::PanelLeft => "icons/panel-left.svg",
            Icon::X => "icons/x.svg",
            Icon::Minus => "icons/minus.svg",
            Icon::Plus => "icons/plus.svg",
            Icon::Chat => "icons/chat.svg",
            Icon::Keyboard => "icons/keyboard.svg",
            Icon::Layers => "icons/layers.svg",
            Icon::Copy => "icons/copy.svg",
            Icon::Route => "icons/route.svg",
            Icon::Pin => "icons/pin.svg",
            Icon::ListTree => "icons/list-tree.svg",
            Icon::Filter => "icons/filter.svg",
            Icon::EyeOff => "icons/eye-off.svg",
            Icon::Refresh => "icons/refresh.svg",
        }
    }

    /// Returns the SVG document for the icon.
    pub fn svg(self) -> &'static str {
        // The stroke color is irrelevant: gpui renders the SVG to an alpha
        // mask and fills it with the element's text color.
        macro_rules! svg {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        match self {
            Icon::ChevronLeft => svg!(r#"<path d="m15 18-6-6 6-6"/>"#),
            Icon::ChevronRight => svg!(r#"<path d="m9 18 6-6-6-6"/>"#),
            Icon::ChevronDown => svg!(r#"<path d="m6 9 6 6 6-6"/>"#),
            Icon::Locate => svg!(
                r#"<circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="2"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3"/>"#
            ),
            Icon::Maximize => svg!(
                r#"<path d="M8 3H5a2 2 0 0 0-2 2v3M21 8V5a2 2 0 0 0-2-2h-3M3 16v3a2 2 0 0 0 2 2h3M16 21h3a2 2 0 0 0 2-2v-3"/>"#
            ),
            Icon::Sun => svg!(
                r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/>"#
            ),
            Icon::Moon => svg!(r#"<path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>"#),
            Icon::Search => svg!(r#"<circle cx="11" cy="11" r="7"/><path d="m21 21-4.3-4.3"/>"#),
            Icon::PanelLeft => {
                svg!(r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/>"#)
            }
            Icon::X => svg!(r#"<path d="M18 6 6 18M6 6l12 12"/>"#),
            Icon::Minus => svg!(r#"<path d="M5 12h14"/>"#),
            Icon::Plus => svg!(r#"<path d="M5 12h14M12 5v14"/>"#),
            Icon::Chat => {
                svg!(r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#)
            }
            Icon::Pin => svg!(r#"<path d="M9 3h6l-1 6 3 3H7l3-3z"/><path d="M12 12v9"/>"#),
            Icon::Route => svg!(
                r#"<circle cx="6" cy="19" r="3"/><path d="M9 19h8.5a3.5 3.5 0 0 0 0-7h-11a3.5 3.5 0 0 1 0-7H15"/><circle cx="18" cy="5" r="3"/>"#
            ),
            Icon::Copy => svg!(
                r#"<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#
            ),
            Icon::Layers => svg!(
                r#"<path d="m12 3 9 4.5-9 4.5-9-4.5z"/><path d="m3 12 9 4.5 9-4.5M3 16.5 12 21l9-4.5"/>"#
            ),
            Icon::Keyboard => svg!(
                r#"<rect x="2" y="5" width="20" height="14" rx="2"/><path d="M6 9h.01M10 9h.01M14 9h.01M18 9h.01M6 13h.01M18 13h.01M10 13h4M7 16h10"/>"#
            ),
            Icon::ListTree => svg!(
                r#"<path d="M21 12h-8M21 6H8M21 18h-8M3 6v4c0 1.1.9 2 2 2h3M3 10v6c0 1.1.9 2 2 2h3"/>"#
            ),
            Icon::Filter => {
                svg!(r#"<polygon points="22 3 2 3 10 12.46 10 19 14 21 14 12.46 22 3"/>"#)
            }
            Icon::EyeOff => svg!(
                r#"<path d="M9.88 9.88a3 3 0 1 0 4.24 4.24M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68M6.61 6.61A13.53 13.53 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61M2 2l20 20"/>"#
            ),
            Icon::Refresh => svg!(
                r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
            ),
        }
    }
}

/// The [`AssetSource`] that serves the embedded icons.
///
/// # Examples
///
/// ```
/// use chainview::assets::{Assets, Icon};
/// use gpui::AssetSource;
///
/// let svg = Assets.load(Icon::X.path()).unwrap().unwrap();
/// assert!(svg.starts_with(b"<svg"));
/// assert!(Assets.load("icons/missing.svg").unwrap().is_none());
/// ```
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| Cow::Borrowed(icon.svg().as_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|p| p.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}
