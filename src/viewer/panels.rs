//! Rendering of the [`Viewer`]: the canvas and the panels floating over it.
//!
//! Each panel is built by one method from the viewer's current state, so a
//! render is a pure function of that state. The panels are positioned
//! absolutely over the canvas, and [`Viewer::insets`] must agree with the
//! sizes used here so camera framing avoids them.

use std::time::SystemTime;

use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, DispatchPhase, Div, FontWeight, HighlightStyle, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, SharedString, Stateful,
    StyledText, Window, canvas, div, list, px,
};

use super::{
    CAMERA_ANIMATION, DETAIL_WIDTH, ListRow, MAX_TRACE_DEPTH, SIDEBAR_WIDTH, TOOLBAR_HEIGHT,
    TreeRow, Viewer, format_age,
};
use crate::assets::Icon;
use crate::graph_view::{self, Camera, Scene};
use crate::search::{Hit, snippet};
use crate::theme::{Theme, region_hue, with_alpha};
use crate::ui::{
    self, GAP, TEXT_BASE, TEXT_SM, TEXT_XL, TEXT_XS, badge, card, divider, dot, icon, icon_button,
    kbd, label, tooltip, u,
};

/// Phrasings listed in the detail card before the rest are summarized.
const ALIASES_SHOWN: usize = 4;
/// Indentation per level of the derivation tree.
const TREE_INDENT: f32 = 14.0;

impl Viewer {
    // ---- Canvas ----

    /// Renders the full-window graph canvas.
    ///
    /// While the canvas is being dragged or the sidebar resized, this also
    /// installs window-level mouse listeners, so the gesture continues and
    /// ends correctly when the pointer passes over a panel that would
    /// otherwise swallow the events.
    fn render_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        if let Some(anim) = &self.animation {
            let t = (anim.start.elapsed().as_secs_f32() / CAMERA_ANIMATION.as_secs_f32()).min(1.0);
            // Cubic ease-out: fast start, gentle landing.
            let eased = 1.0 - (1.0 - t).powi(3);
            self.camera = Camera::lerp(anim.from, anim.to, eased);
            if t >= 1.0 {
                self.animation = None;
            } else {
                window.request_animation_frame();
            }
        }

        let graph = self.graph.clone();
        let highlight = self.highlight.clone();
        let regions = self.show_regions.then(|| self.regions.clone());
        let camera = self.camera;
        let hovered = self.hovered;
        let theme = self.theme;
        let bounds_cell = self.canvas_bounds.clone();
        let dragging = self.drag.is_some();
        let resizing = self.resizing;
        let text_scale = self.ui_scale;
        let view = cx.entity().downgrade();
        let painter = canvas(
            move |bounds, _window, _cx| bounds_cell.set(Some(bounds)),
            move |bounds, (), window, cx| {
                let scene = Scene {
                    graph: &graph,
                    camera,
                    highlight: &highlight,
                    hovered,
                    regions: regions.as_deref(),
                    theme: &theme,
                    text_scale,
                };
                graph_view::paint(bounds, &scene, window, cx);
                if resizing {
                    let move_view = view.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = move_view.update(cx, |this, cx| {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    this.resize_sidebar(e.position.x, window, cx);
                                } else {
                                    this.end_resize(cx);
                                }
                            });
                        }
                    });
                    let up_view = view.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _window, cx| {
                        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                            let _ = up_view.update(cx, |this, cx| this.end_resize(cx));
                        }
                    });
                }
                if dragging {
                    // Capture phase, so no element can stop the event before
                    // it gets here.
                    let move_view = view.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _window, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = move_view.update(cx, |this, cx| {
                                this.drag_move(e.position, e.pressed_button, cx)
                            });
                        }
                    });
                    let up_view = view.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _window, cx| {
                        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                            let _ = up_view.update(cx, |this, cx| this.drag_end(e.position, cx));
                        }
                    });
                }
            },
        )
        .size_full();

        let cursor = if self.drag.as_ref().is_some_and(|d| d.moved) {
            gpui::CursorStyle::ClosedHand
        } else if self.hovered.is_some() {
            gpui::CursorStyle::PointingHand
        } else {
            gpui::CursorStyle::Arrow
        };

        div()
            .id("canvas")
            .absolute()
            .inset_0()
            .overflow_hidden()
            .bg(self.theme.canvas)
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::canvas_mouse_down))
            .on_mouse_move(cx.listener(Self::canvas_mouse_move))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                // The pointer moved onto a panel or out of the window: no
                // node is under it any more.
                if !*hovered && this.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.go_back(cx)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.go_forward(cx)),
            )
            .on_scroll(cx.listener(Self::canvas_scroll))
            .on_pinch(cx.listener(Self::canvas_pinch))
            .child(painter)
    }

    // ---- Sidebar ----

    /// Renders the sidebar, or the small button that reopens it.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let fonts = self.fonts.clone();
        if !self.sidebar_open {
            return card(&theme)
                .id("sidebar-closed")
                .absolute()
                .top(u(GAP))
                .left(u(GAP))
                .p_1()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    icon_button("open-sidebar", Icon::PanelLeft, true, false, &theme)
                        .tooltip(tooltip("Show propositions", Some("ctrl-b"), &theme, &fonts))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.toggle_sidebar(window, cx)
                        })),
                )
                .child(
                    icon_button("open-search", Icon::Search, true, false, &theme)
                        .tooltip(tooltip("Search", Some("ctrl-k"), &theme, &fonts))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.focus_search(true, window, cx)
                        })),
                )
                .into_any_element();
        }

        let count = if self.searching() {
            badge(format!("{}", self.hits.len()), &theme)
        } else {
            badge(format!("{}", self.graph.nodes.len()), &theme)
        };
        let header = div()
            .h(u(40.0))
            .flex_none()
            .pl_3()
            .pr_1p5()
            .flex()
            .items_center()
            .gap_2()
            .child(label("Propositions", &theme))
            .child(count)
            .child(div().flex_1())
            .child(
                icon_button("close-sidebar", Icon::PanelLeft, true, true, &theme)
                    .tooltip(tooltip("Hide propositions", Some("ctrl-b"), &theme, &fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_sidebar(window, cx)
                    })),
            );

        let summary = if self.searching() {
            let ms = self.last_query.as_secs_f64() * 1000.0;
            let what = match self.hits.len() {
                0 => "No matches".to_string(),
                1 => "1 match".to_string(),
                n => format!("{n} matches"),
            };
            let filters = crate::search::parse_query(&self.query).chats;
            let scope = if filters.is_empty() {
                String::new()
            } else {
                format!(" in chats matching {}", filters.join(" or "))
            };
            Some(format!("{what}{scope} \u{b7} {ms:.1} ms"))
        } else {
            let chats = self.graph.chats.len();
            (chats > 0).then(|| {
                format!(
                    "Grouped by chat \u{b7} {chats} {}",
                    if chats == 1 { "chat" } else { "chats" }
                )
            })
        };

        let list = list(
            self.list.clone(),
            cx.processor(|this, ix: usize, _window, cx| this.render_row(ix, cx)),
        )
        .size_full();

        let accent = theme.accent;
        let resizing = self.resizing;
        // A strip straddling the sidebar's right edge. It is a sibling of
        // the card, not a child, because the card clips its children.
        let handle = div()
            .id("sidebar-resize")
            .occlude()
            .absolute()
            .top(u(GAP + 12.0))
            .bottom(u(GAP + 12.0))
            .left(u(GAP + self.sidebar_width - 4.0))
            .w(u(8.0))
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .group("sidebar-resize")
            .tooltip(tooltip(
                "Drag to resize, double-click to reset",
                None,
                &theme,
                &fonts,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.sidebar_width = SIDEBAR_WIDTH;
                        this.save_state();
                    } else {
                        this.resizing = true;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w(u(2.0))
                    .h_full()
                    .rounded_full()
                    .when(resizing, |d| d.bg(accent))
                    .group_hover("sidebar-resize", move |s| s.bg(with_alpha(accent, 0.6))),
            );

        let panel = card(&theme)
            .id("sidebar")
            .absolute()
            .top(u(GAP))
            .bottom(u(GAP))
            .left(u(GAP))
            .w(u(self.sidebar_width))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .when(self.picking_path, |d| {
                d.child(
                    div()
                        .mx_3()
                        .mb_2()
                        .px_2p5()
                        .py_1p5()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded(u(8.0))
                        .bg(with_alpha(theme.accent, 0.14))
                        .text_size(TEXT_SM)
                        .text_color(theme.text)
                        .child(icon(Icon::Route, 14.0, theme.accent))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child("Pick a proposition to connect to"),
                        )
                        .child(kbd("esc", &theme, &fonts)),
                )
            })
            .child(self.render_search_input(window, cx))
            .when_some(summary, |d, summary| {
                d.child(
                    div()
                        .px_3()
                        .pt_2()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(summary),
                )
            })
            .child(div().mt_2().h(px(1.0)).flex_none().bg(theme.border))
            .child(div().flex_1().min_h_0().py_1().child(list));
        // Absolute children are placed against their parent, so the wrapper
        // must span the window. It has no listeners, so it does not block
        // the canvas outside the panel and handle.
        div()
            .absolute()
            .inset_0()
            .child(panel)
            .child(handle)
            .into_any_element()
    }

    /// Renders the search field at the top of the sidebar.
    ///
    /// The field is drawn by hand rather than with a text input: the query
    /// only ever grows or shrinks at its end, so the caret is always last.
    fn render_search_input(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let focused = self.search_focus.is_focused(window);
        let caret = div()
            .flex_none()
            .w(u(1.5))
            .h(u(15.0))
            .ml(u(1.0))
            .when(focused, |d| d.bg(theme.accent));
        let text = if self.query.is_empty() {
            div().flex().items_center().child(caret).child(
                div()
                    .text_color(theme.text_faint)
                    .child("Search propositions"),
            )
        } else {
            let query = div().child(SharedString::from(self.query.clone()));
            let query = if self.replace_query && focused {
                // The whole query is "selected": the next key replaces it.
                query.bg(with_alpha(theme.accent, 0.25)).rounded(u(3.0))
            } else {
                query
            };
            div()
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(query)
                .child(caret)
        };

        let trailing = if self.query.is_empty() {
            kbd("ctrl-k", &theme, &self.fonts).into_any_element()
        } else {
            div()
                .id("clear-query")
                .flex_none()
                .size(u(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(4.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.set_query(String::new(), cx)),
                )
                .child(icon(Icon::X, 12.0, theme.text_faint))
                .into_any_element()
        };

        div()
            .id("search-input")
            .track_focus(&self.search_focus)
            .mx_3()
            .h(u(34.0))
            .flex_none()
            .px_2p5()
            .flex()
            .items_center()
            .gap_2()
            .rounded(u(8.0))
            .border_1()
            .bg(theme.field)
            .border_color(if focused { theme.accent } else { theme.border })
            .text_size(TEXT_SM)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus_search(false, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(icon(
                Icon::Search,
                14.0,
                if focused {
                    theme.text_muted
                } else {
                    theme.text_faint
                },
            ))
            .child(div().flex_1().min_w_0().child(text))
            .child(trailing)
    }

    /// Renders sidebar row `ix`.
    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let Some(&row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let is_cursor = ix == self.cursor;
        let base = div()
            .id(("row", ix))
            .w_full()
            .rounded(u(8.0))
            .cursor_pointer()
            .when(is_cursor, |d| d.bg(theme.active))
            .when(!is_cursor, |d| d.hover(|s| s.bg(theme.hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.activate_row(ix, cx)));

        // The list lays rows out at their content width unless told
        // otherwise, so the wrapper pins each row to the sidebar's width;
        // without it, long titles push past the edge instead of truncating.
        let row = match row {
            ListRow::Group(g) => {
                let collapsed = self.collapsed[g];
                let pinned = g == self.pinned_group();
                let chat = self.graph.chats.get(g);
                let (title, untitled) = match chat {
                    Some(chat) => (chat.display_title().to_string(), chat.title.is_none()),
                    None if pinned => ("Pinned".to_string(), false),
                    None => ("Without a chat".to_string(), true),
                };
                // The chat icon takes the chat's region color, tying the
                // heading to its region on the canvas.
                let (glyph, marker) = match chat {
                    Some(chat) => (Icon::Chat, theme.region_label(region_hue(&chat.id))),
                    None if pinned => (Icon::Pin, theme.accent.into()),
                    None => (Icon::Chat, theme.text_faint.into()),
                };
                let fonts = self.fonts.clone();
                let frame = chat.is_some().then(|| {
                    icon_button(("frame-chat", g), Icon::Locate, true, false, &theme)
                        .size(u(22.0))
                        .invisible()
                        .group_hover("chat-row", |s| s.visible())
                        .tooltip(tooltip("Show on canvas", None, &theme, &fonts))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.frame_chat(g, cx);
                        }))
                });
                base.mt_1()
                    .group("chat-row")
                    .h(u(32.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(
                        if collapsed {
                            Icon::ChevronRight
                        } else {
                            Icon::ChevronDown
                        },
                        14.0,
                        theme.text_faint,
                    ))
                    .child(icon(glyph, 13.0, marker))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TEXT_SM)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if untitled {
                                theme.text_muted
                            } else {
                                theme.text
                            })
                            .child(title),
                    )
                    .children(frame)
                    .child(badge(format!("{}", self.group_nodes(g).len()), &theme))
                    .into_any_element()
            }
            ListRow::Node { node, hit, group } => {
                let n = &self.graph.nodes[node];
                let hit = hit.map(|h| &self.hits[h]);
                let matched = HighlightStyle {
                    color: Some(theme.matched.into()),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                };
                let styled = |text: String, ranges: Vec<std::ops::Range<usize>>| {
                    StyledText::new(SharedString::from(text))
                        .with_highlights(ranges.into_iter().map(|r| (r, matched)))
                };
                let name = styled(
                    n.name.clone(),
                    hit.map(|h| h.name_ranges.clone()).unwrap_or_default(),
                );
                // The second line shows where the query matched: the
                // statement, trimmed so the match is in view, or failing
                // that the phrasing that matched, marked as such.
                let (detail, detail_ranges) = match hit {
                    Some(h) if !h.statement_ranges.is_empty() => {
                        snippet(&n.statement, &h.statement_ranges, 18)
                    }
                    Some(Hit {
                        alias: Some((i, ranges)),
                        ..
                    }) => {
                        let prefix = "aka ";
                        let (text, ranges) = snippet(&n.aliases[*i], ranges, 18);
                        let shifted = ranges
                            .into_iter()
                            .map(|r| r.start + prefix.len()..r.end + prefix.len())
                            .collect();
                        (format!("{prefix}{text}"), shifted)
                    }
                    _ => (n.statement.clone(), Vec::new()),
                };
                let detail = styled(detail, detail_ranges);
                let hit = hit.is_some();
                // While searching, rows are not under a heading, so each one
                // names its chat instead.
                let chat_tag = hit
                    .then(|| {
                        n.chats
                            .first()
                            .map(|&c| self.graph.chats[c].display_title())
                    })
                    .flatten()
                    .map(|t| SharedString::from(t.to_string()));
                let is_selected = self.selected == Some(node);
                // Pinned rows outside the pinned group carry a pin, so a
                // pinned proposition is recognizable wherever it appears.
                let pin_mark = self.pins.contains(&node) && group != Some(self.pinned_group());
                base.py_1p5()
                    .pr_2()
                    .pl(u(if group.is_some() { 14.0 } else { 6.0 }))
                    .flex()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_none()
                            .w(u(12.0))
                            .h(u(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(is_selected, |d| d.child(dot(theme.selected, 7.0))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .h(u(18.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(TEXT_SM)
                                            .text_color(theme.text)
                                            .when(is_selected, |d| {
                                                d.font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .child(name),
                                    )
                                    .when(pin_mark, |d| {
                                        d.child(icon(Icon::Pin, 11.0, theme.accent))
                                    })
                                    .when_some(chat_tag, |d, tag| {
                                        d.child(
                                            div()
                                                .flex_none()
                                                .max_w(u(110.0))
                                                .truncate()
                                                .text_size(TEXT_XS)
                                                .text_color(theme.text_faint)
                                                .child(tag),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(self.fonts.prose.clone())
                                    .text_size(TEXT_SM)
                                    .text_color(theme.text_faint)
                                    .child(detail),
                            ),
                    )
                    .into_any_element()
            }
        };
        div().w_full().px_1p5().child(row).into_any_element()
    }

    // ---- Toolbar ----

    /// Renders the toolbar in the top right corner.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let fonts = &self.fonts;
        let (theme_icon, theme_tip) = if theme.dark {
            (Icon::Sun, "Switch to Catppuccin Latte")
        } else {
            (Icon::Moon, "Switch to Catppuccin Frappé")
        };
        card(&theme)
            .absolute()
            .top(u(GAP))
            .right(u(GAP))
            .h(u(TOOLBAR_HEIGHT))
            .px_1()
            .flex()
            .items_center()
            .gap_0p5()
            .child(
                icon_button(
                    "back",
                    Icon::ChevronLeft,
                    !self.back.is_empty(),
                    false,
                    &theme,
                )
                .tooltip(tooltip("Back", Some("alt-left"), &theme, fonts))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_back(cx))),
            )
            .child(
                icon_button(
                    "forward",
                    Icon::ChevronRight,
                    !self.forward.is_empty(),
                    false,
                    &theme,
                )
                .tooltip(tooltip("Forward", Some("alt-right"), &theme, fonts))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_forward(cx))),
            )
            .child(divider(&theme))
            .child(
                icon_button(
                    "center",
                    Icon::Locate,
                    self.selected.is_some(),
                    false,
                    &theme,
                )
                .tooltip(tooltip("Frame selection", Some("enter"), &theme, fonts))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.frame_selection();
                    cx.notify();
                })),
            )
            .child(
                icon_button("fit", Icon::Maximize, true, false, &theme)
                    .tooltip(tooltip("Fit whole graph", Some("ctrl-0"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.fit_all(cx))),
            )
            .child(divider(&theme))
            .child(
                icon_button("regions", Icon::Layers, true, self.show_regions, &theme)
                    .tooltip(tooltip(
                        if self.show_regions {
                            "Hide chat regions"
                        } else {
                            "Show chat regions"
                        },
                        Some("ctrl-g"),
                        &theme,
                        fonts,
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_regions(cx))),
            )
            .child(
                icon_button(
                    "help",
                    Icon::Keyboard,
                    self.selected.is_none(),
                    self.help_open && self.selected.is_none(),
                    &theme,
                )
                .tooltip(tooltip("Keyboard shortcuts", Some("?"), &theme, fonts))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.help_open = !this.help_open;
                    cx.notify();
                })),
            )
            .child(
                icon_button("theme", theme_icon, true, false, &theme)
                    .tooltip(tooltip(theme_tip, Some("ctrl-t"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_theme(cx))),
            )
    }

    // ---- Detail card ----

    /// Renders the card describing the selected proposition, or the
    /// shortcut card if nothing is selected.
    fn render_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = self.theme;
        // `top` is in pixels at a scale of 1, for `u`; `max_h` is in window
        // pixels, since it comes from the window's height.
        let top = GAP + TOOLBAR_HEIGHT + 8.0;
        let max_h =
            (f32::from(window.viewport_size().height) - (top + GAP) * self.ui_scale).max(120.0);
        let Some(sel) = self.selected else {
            return self
                .help_open
                .then(|| self.render_help(top, max_h, cx).into_any_element());
        };
        let graph = &self.graph;
        let node = &graph.nodes[sel];
        let fonts = &self.fonts;

        let header = div()
            .flex_none()
            .pl_4()
            .pr_1p5()
            .pt_1p5()
            .h(u(40.0))
            .flex()
            .items_center()
            .gap_2()
            .child(dot(theme.selected, 8.0))
            .child(label("Proposition", &theme))
            .child(div().flex_1())
            .child({
                let pinned = self.pins.contains(&sel);
                icon_button("pin", Icon::Pin, true, pinned, &theme)
                    .tooltip(tooltip(
                        if pinned { "Unpin" } else { "Pin" },
                        Some("ctrl-d"),
                        &theme,
                        fonts,
                    ))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pin(cx)))
            })
            .child(
                icon_button(
                    "connect",
                    Icon::Route,
                    true,
                    self.picking_path || self.path.is_some(),
                    &theme,
                )
                .tooltip(tooltip(
                    "Connect to another proposition",
                    Some("ctrl-r"),
                    &theme,
                    fonts,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.picking_path {
                        this.cancel_path_pick(cx);
                    } else {
                        this.start_path_pick(window, cx);
                    }
                })),
            )
            .child(
                icon_button("copy", Icon::Copy, true, false, &theme)
                    .tooltip(tooltip("Copy proposition", Some("ctrl-c"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_proposition(cx))),
            )
            .child(
                icon_button("deselect", Icon::X, true, false, &theme)
                    .tooltip(tooltip("Deselect", Some("esc"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_selection(cx))),
            );

        let mut body: Vec<AnyElement> = Vec::new();
        body.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(ui::title(node.name.clone(), TEXT_XL, &theme, fonts))
                .child(
                    div()
                        .font_family(fonts.prose.clone())
                        .text_size(TEXT_BASE)
                        .line_height(u(21.0))
                        .text_color(theme.text_muted)
                        .child(SharedString::from(node.statement.clone())),
                )
                .into_any_element(),
        );

        if !node.chats.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1p5();
            for &c in &node.chats {
                let chat = &graph.chats[c];
                chips = chips.child(
                    div()
                        .id(("chat-chip", c))
                        .max_w_full()
                        .h(u(24.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .rounded_full()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.field)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.hover))
                        .tooltip(tooltip("Show in sidebar", None, &theme, fonts))
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.show_chat(c, cx)),
                        )
                        .child(icon(
                            Icon::Chat,
                            12.0,
                            theme.region_label(region_hue(&chat.id)),
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(TEXT_XS)
                                .text_color(theme.text_muted)
                                .child(SharedString::from(chat.display_title().to_string())),
                        ),
                );
            }
            body.push(chips.into_any_element());
        }

        if let Some((target, steps)) = &self.path {
            body.push(self.render_path(sel, *target, steps, cx).into_any_element());
        }

        if !node.aliases.is_empty() {
            let mut list = div().flex().flex_col().gap_1p5();
            for alias in node.aliases.iter().take(ALIASES_SHOWN) {
                list = list.child(
                    div()
                        .pl_3()
                        .border_l_2()
                        .border_color(theme.border)
                        .font_family(fonts.prose.clone())
                        .text_size(TEXT_SM)
                        .text_color(theme.text_muted)
                        .child(SharedString::from(alias.clone())),
                );
            }
            if node.aliases.len() > ALIASES_SHOWN {
                list = list.child(
                    div()
                        .pl_3()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(format!("and {} more", node.aliases.len() - ALIASES_SHOWN)),
                );
            }
            body.push(
                section("Also phrased as", Some(node.aliases.len()), None, &theme)
                    .child(list)
                    .into_any_element(),
            );
        }

        // Number keys jump to the first nine distinct linked propositions;
        // each shows its key at its first occurrence in the card.
        let targets = self.jump_targets();
        let mut numbered = std::collections::HashSet::new();
        let mut number = |node: usize| {
            let n = targets.iter().position(|&t| t == node)? + 1;
            (n <= 9 && numbered.insert(node)).then_some(n)
        };

        // Every clickable row in the card needs a distinct element id.
        let mut link_id = 0usize;
        let mut next_link = || {
            link_id += 1;
            ("link", link_id)
        };

        let count = node.concluded_by.len();
        let mut follows = section("Follows from", Some(count), None, &theme);
        if count == 0 {
            follows = follows.child(muted("No recorded premises: a starting point.", &theme));
        }
        for (i, &c) in node.concluded_by.iter().enumerate() {
            let chain = &graph.chains[c];
            let mut block = inset_block(&theme);
            if count > 1 {
                block = block.child(
                    div()
                        .px_1p5()
                        .pb_0p5()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(format!("Argument {} of {count}", i + 1)),
                );
            }
            for &p in &chain.premises {
                block = block.child(self.node_link(next_link(), p, theme.premise, number(p), cx));
            }
            follows = follows.child(block);
        }
        body.push(follows.into_any_element());

        let mut leads = section("Leads to", Some(node.premise_of.len()), None, &theme);
        if node.premise_of.is_empty() {
            leads = leads.child(muted("Not used as a premise yet.", &theme));
        }
        for &c in &node.premise_of {
            let chain = &graph.chains[c];
            let others: Vec<&str> = chain
                .premises
                .iter()
                .filter(|&&p| p != sel)
                .map(|&p| graph.nodes[p].name.as_str())
                .collect();
            let mut block = inset_block(&theme).child(self.node_link(
                next_link(),
                chain.conclusion,
                theme.consequence,
                number(chain.conclusion),
                cx,
            ));
            if !others.is_empty() {
                block = block.child(
                    div()
                        .pl(u(25.0))
                        .pr_1p5()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(format!("with {}", others.join(", "))),
                );
            }
            leads = leads.child(block);
        }
        body.push(leads.into_any_element());

        let depth = self.trace_depth;
        let stepper = div()
            .flex()
            .items_center()
            .gap_0p5()
            .rounded(u(8.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.field)
            .child(
                icon_button("depth-down", Icon::Minus, depth > 1, false, &theme)
                    .size(u(22.0))
                    .tooltip(tooltip("Trace fewer steps", None, &theme, fonts))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.set_trace_depth(depth.saturating_sub(1), cx)
                    })),
            )
            .child(
                div()
                    .px_1()
                    .text_size(TEXT_XS)
                    .text_color(theme.text_muted)
                    .child(format!("depth {depth}")),
            )
            .child(
                icon_button(
                    "depth-up",
                    Icon::Plus,
                    depth < MAX_TRACE_DEPTH,
                    false,
                    &theme,
                )
                .size(u(22.0))
                .tooltip(tooltip("Trace more steps", None, &theme, fonts))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_trace_depth(depth + 1, cx)
                })),
            );
        let controls = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon_button(
                    "copy-derivation",
                    Icon::Copy,
                    !self.tree.is_empty(),
                    false,
                    &theme,
                )
                .size(u(24.0))
                .tooltip(tooltip(
                    "Copy as Markdown",
                    Some("ctrl-shift-c"),
                    &theme,
                    fonts,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_derivation(cx))),
            )
            .child(stepper);
        let mut derivation = section(
            "Derivation",
            None,
            Some(controls.into_any_element()),
            &theme,
        );
        if self.tree.is_empty() {
            derivation = derivation.child(muted("Nothing to trace.", &theme));
        }
        let mut tree = div().flex().flex_col();
        for (i, row) in self.tree.iter().enumerate() {
            tree = tree.child(self.tree_row(("tree", i), row, theme.premise, cx));
        }
        body.push(derivation.child(tree).into_any_element());

        let copy = icon_button(
            "copy-consequences",
            Icon::Copy,
            !self.consequences.is_empty(),
            false,
            &theme,
        )
        .size(u(24.0))
        .tooltip(tooltip("Copy as Markdown", None, &theme, fonts))
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_consequences(cx)));
        let mut consequences = section("Consequences", None, Some(copy.into_any_element()), &theme);
        if self.consequences.is_empty() {
            consequences = consequences.child(muted("Nothing follows from it yet.", &theme));
        }
        let mut tree = div().flex().flex_col();
        for (i, row) in self.consequences.iter().enumerate() {
            tree = tree.child(self.tree_row(("consequence", i), row, theme.consequence, cx));
        }
        body.push(consequences.child(tree).into_any_element());

        Some(
            card(&theme)
                .id("detail")
                .absolute()
                .top(u(top))
                .right(u(GAP))
                .w(u(DETAIL_WIDTH))
                .max_h(px(max_h))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(header)
                .child(
                    div()
                        .id("detail-body")
                        .flex_shrink(1.0)
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.detail_scroll)
                        .px_4()
                        .pt_1()
                        .pb_4()
                        .flex()
                        .flex_col()
                        .gap_5()
                        .children(body),
                )
                .into_any_element(),
        )
    }

    /// Renders one row of the derivation or consequence tree, with element
    /// id `id` and a dot in `color`.
    ///
    /// Each indentation level draws a vertical guide, so rows at the same
    /// depth line up under their parent.
    fn tree_row(
        &self,
        id: (&'static str, usize),
        row: &TreeRow,
        color: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let guides = |depth: usize| {
            (0..depth).map(move |_| {
                div()
                    .flex_none()
                    .w(u(TREE_INDENT))
                    .h_full()
                    .flex()
                    .justify_center()
                    .child(div().w(px(1.0)).h_full().bg(theme.border))
            })
        };
        match *row {
            TreeRow::Argument {
                depth,
                index,
                count,
            } => div()
                .h(u(22.0))
                .flex()
                .items_center()
                .children(guides(depth))
                .child(
                    div()
                        .pl_1p5()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(format!("argument {index} of {count}")),
                )
                .into_any_element(),
            TreeRow::Node {
                node,
                depth,
                repeat,
                more,
            } => div()
                .id(id)
                .h(u(26.0))
                .flex()
                .items_center()
                .rounded(u(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.select(Some(node), true, true, cx)
                }))
                .children(guides(depth))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_1p5()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(dot(
                            if repeat {
                                with_alpha(color, 0.45)
                            } else {
                                color.into()
                            },
                            7.0,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(TEXT_SM)
                                .text_color(if repeat { theme.text_faint } else { theme.text })
                                .child(SharedString::from(self.graph.nodes[node].name.clone())),
                        )
                        .when(repeat, |d| d.child(tag("seen", &theme)))
                        .when(more, |d| d.child(tag("more", &theme))),
                )
                .into_any_element(),
        }
    }

    /// Renders the path from `from` to `target` along `steps` as a list of
    /// propositions, each introduced by how it connects to the one before.
    fn render_path(
        &self,
        from: usize,
        target: usize,
        steps: &[crate::data::PathStep],
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let fonts = &self.fonts;
        let controls = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                icon_button("copy-path", Icon::Copy, true, false, &theme)
                    .size(u(24.0))
                    .tooltip(tooltip("Copy as Markdown", None, &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_path(cx))),
            )
            .child(
                icon_button("clear-path", Icon::X, true, false, &theme)
                    .size(u(24.0))
                    .tooltip(tooltip("Hide path", Some("esc"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_path(cx))),
            );
        let mut list =
            inset_block(&theme).child(self.node_link(("path", 0), from, theme.selected, None, cx));
        let mut prev = from;
        for (i, step) in steps.iter().enumerate() {
            let chain = &self.graph.chains[step.chain];
            // The premises besides the one the path runs through.
            let through = if step.supports { prev } else { step.node };
            let others: Vec<&str> = chain
                .premises
                .iter()
                .filter(|&&p| p != through)
                .map(|&p| self.graph.nodes[p].name.as_str())
                .collect();
            let relation = match (step.supports, others.is_empty()) {
                (true, true) => "supports".to_string(),
                (true, false) => format!("with {}, supports", others.join(", ")),
                (false, true) => "follows from".to_string(),
                (false, false) => format!("follows from, with {}", others.join(", ")),
            };
            list = list
                .child(
                    div()
                        .pl(u(25.0))
                        .pr_1p5()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(relation),
                )
                .child(self.node_link(("path", i + 1), step.node, theme.accent, None, cx));
            prev = step.node;
        }
        let title = &self.graph.nodes[target].name;
        section(
            "Path",
            Some(steps.len()),
            Some(controls.into_any_element()),
            &theme,
        )
        .child(
            div()
                .text_size(TEXT_XS)
                .text_color(theme.text_faint)
                .child(format!("to {title}")),
        )
        .child(list)
    }

    /// Returns a clickable row naming `node`, marked with a dot in `color`,
    /// that selects the node when clicked. A `number` from 1 to 9 is shown
    /// as the key that jumps to the node.
    fn node_link(
        &self,
        id: (&'static str, usize),
        node: usize,
        color: gpui::Rgba,
        number: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let theme = self.theme;
        let key = number.and_then(|n| DIGITS.get(n.wrapping_sub(1)).copied());
        div()
            .id(id)
            .h(u(28.0))
            .px_1p5()
            .flex()
            .items_center()
            .gap_2()
            .rounded(u(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.select(Some(node), true, true, cx)
            }))
            .child(dot(color, 7.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(TEXT_SM)
                    .text_color(theme.text)
                    .child(SharedString::from(self.graph.nodes[node].name.clone())),
            )
            .when_some(key, |d, key| d.child(kbd(key, &theme, &self.fonts)))
    }

    /// Renders the shortcut card shown while nothing is selected.
    fn render_help(&self, top: f32, max_h: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let fonts = &self.fonts;
        let line = |keys: &'static [&'static str], what: &'static str| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(TEXT_SM)
                        .text_color(theme.text_muted)
                        .child(what),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .children(keys.iter().map(|k| kbd(k, &theme, fonts))),
                )
        };
        card(&theme)
            .id("help")
            .absolute()
            .top(u(top))
            .right(u(GAP))
            .w(u(300.0))
            .max_h(px(max_h))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .pl_4()
                    .pr_1p5()
                    .pt_1p5()
                    .h(u(40.0))
                    .flex()
                    .items_center()
                    .child(label("Shortcuts", &theme))
                    .child(div().flex_1())
                    .child(
                        icon_button("close-help", Icon::X, true, false, &theme)
                            .tooltip(tooltip("Hide", Some("?"), &theme, fonts))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.help_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("help-body")
                    .flex_shrink(1.0)
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_4()
                    .pb_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .pb_1()
                            .font_family(fonts.prose.clone())
                            .text_size(TEXT_SM)
                            .text_color(theme.text_faint)
                            .child("Select a proposition to trace the chains around it."),
                    )
                    .child(line(&["ctrl-k"], "Search"))
                    .child(line(
                        &["in:chat", "\"phrase\""],
                        "Filter by chat, exact phrase",
                    ))
                    .child(line(&["up", "down"], "Move through the list"))
                    .child(line(&["enter"], "Open, or frame selection"))
                    .child(line(&["esc"], "Clear search, deselect"))
                    .child(line(&["alt-left", "alt-right"], "Back, forward"))
                    .child(line(&["1-9"], "Jump to a linked proposition"))
                    .child(line(&["ctrl-r"], "Find path to another"))
                    .child(line(&["ctrl-d"], "Pin or unpin"))
                    .child(line(&["ctrl-shift-=", "ctrl-shift--"], "Text size"))
                    .child(line(&["ctrl-c"], "Copy proposition"))
                    .child(line(&["ctrl-shift-c"], "Copy derivation"))
                    .child(line(&["ctrl-0"], "Fit whole graph"))
                    .child(line(&["ctrl-b"], "Toggle sidebar"))
                    .child(line(&["ctrl-g"], "Toggle chat regions"))
                    .child(line(&["ctrl-t"], "Toggle theme")),
            )
    }

    // ---- Hover preview ----

    /// Renders a card with the hovered node's name, chat and statement next
    /// to it, or nothing if no node is hovered, the hovered node is already
    /// shown in the detail card, or the canvas is being dragged.
    ///
    /// The card sits below and to the right of the node, flipping to the
    /// other side near the window's right and bottom edges. It lets the
    /// pointer through, so moving onto it does not end the hover.
    fn render_hover_preview(&self, window: &Window) -> Option<Div> {
        let node = self.hovered?;
        if self.selected == Some(node) || self.drag.is_some() {
            return None;
        }
        let bounds = self.canvas_bounds.get()?;
        let theme = self.theme;
        let n = &self.graph.nodes[node];
        let [x, y] = self.camera.to_screen(n.pos, &bounds);
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let s = self.ui_scale;
        let width = 300.0;
        let offset = 16.0 * s;
        let chat = n
            .chats
            .first()
            .map(|&c| self.graph.chats[c].display_title().to_string());
        let card = ui::surface(&theme)
            .absolute()
            .w(u(width))
            .px_3()
            .py_2p5()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(TEXT_SM)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(SharedString::from(n.name.clone())),
            )
            .when_some(chat, |d, chat| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(icon(
                            Icon::Chat,
                            11.0,
                            theme.region_label(region_hue(&self.graph.chats[n.chats[0]].id)),
                        ))
                        .child(div().min_w_0().truncate().child(chat)),
                )
            })
            .child(
                div()
                    .font_family(self.fonts.prose.clone())
                    .text_size(TEXT_SM)
                    .line_height(u(18.0))
                    .text_color(theme.text_muted)
                    .child(SharedString::from(n.statement.clone())),
            );
        // The card's height depends on the statement, so the vertical flip
        // anchors its bottom edge instead of computing a top.
        let card = if x + offset + width * s > vw - 8.0 {
            card.right(px(vw - x + offset))
        } else {
            card.left(px(x + offset))
        };
        let card = if y > vh * 0.6 {
            card.bottom(px(vh - y + offset))
        } else {
            card.top(px(y + offset))
        };
        Some(card)
    }

    // ---- Status ----

    /// Renders the status pill with the color legend and graph statistics.
    fn render_status(&self, window: &Window) -> Div {
        let theme = self.theme;
        let graph = &self.graph;
        let insets = self.insets();
        let age = graph
            .modified
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .map(format_age)
            .unwrap_or_else(|| "unknown".into());
        let legend = |color: gpui::Rgba, text: &'static str| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1p5()
                .child(dot(color, 7.0))
                .child(text)
        };
        let stats = format!(
            "{} propositions \u{b7} {} chains \u{b7} updated {age}",
            graph.nodes.len(),
            graph.chains.len(),
        );
        // In a narrow window the legend goes first; the statistics truncate.
        let free = f32::from(window.viewport_size().width) - insets.left - insets.right;
        let pill = card(&theme)
            .id("status")
            .max_w_full()
            .overflow_hidden()
            .rounded_full()
            .h(u(30.0))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .text_size(TEXT_XS)
            .text_color(theme.text_muted)
            .tooltip(tooltip(
                graph.dir.display().to_string(),
                None,
                &theme,
                &self.fonts,
            ))
            .when(free >= 640.0, |d| {
                d.child(legend(theme.selected, "selected"))
                    .child(legend(theme.premise, "derivation"))
                    .child(legend(theme.consequence, "supports"))
                    .child(div().flex_none().w(px(1.0)).h(u(14.0)).bg(theme.border))
            })
            .child(div().min_w_0().truncate().child(stats))
            .when_some(self.flash.clone(), |d, flash| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(theme.accent)
                        .child(flash),
                )
            })
            .when(graph.unplaced > 0, |d| {
                d.child(
                    div()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(theme.warning)
                        .child(format!("{} without stored position", graph.unplaced)),
                )
            });
        // The container spans the visible canvas so the pill centers in it.
        // It has no listeners, so it does not block the canvas around the
        // pill.
        div()
            .absolute()
            .bottom(u(GAP))
            .left(px(insets.left))
            .right(px(insets.right))
            .flex()
            .justify_center()
            .child(pill)
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Every panel size is in rems, so this one call scales them all.
        window.set_rem_size(px(ui::BASE_REM * self.ui_scale));
        let vp = window.viewport_size();
        let fit_for = ([f32::from(vp.width), f32::from(vp.height)], self.insets());
        if self.auto_fit.is_some_and(|fitted| fitted != fit_for) {
            self.camera = Camera::fit(self.graph.bounds, fit_for.0, fit_for.1);
            self.auto_fit = Some(fit_for);
        }
        let theme = self.theme;
        let canvas = self.render_canvas(window, cx);
        let sidebar = self.render_sidebar(window, cx);
        let detail = self.render_detail(window, cx);
        let empty = self.graph.nodes.is_empty().then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    card(&theme)
                        .px_6()
                        .py_5()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .child(ui::title(
                            "The graph is empty",
                            TEXT_XL,
                            &theme,
                            &self.fonts,
                        ))
                        .child(
                            div()
                                .text_size(TEXT_SM)
                                .text_color(theme.text_faint)
                                .child(SharedString::from(self.graph.dir.display().to_string())),
                        ),
                )
        });
        div()
            .relative()
            .size_full()
            .bg(theme.canvas)
            .font_family(self.fonts.ui.clone())
            .text_size(TEXT_SM)
            .text_color(theme.text)
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(canvas)
            .child(self.render_status(window))
            .child(sidebar)
            .child(self.render_toolbar(cx))
            .children(detail)
            .children(empty)
            // Last, so it draws over the panels; it takes no pointer input.
            .children(self.render_hover_preview(window))
    }
}

/// Returns a section of the detail card: an uppercase heading with an
/// optional count and an optional control on the right.
fn section(
    title: &'static str,
    count: Option<usize>,
    control: Option<AnyElement>,
    theme: &Theme,
) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .h(u(24.0))
            .flex()
            .items_center()
            .gap_2()
            .child(label(title, theme))
            .when_some(count.filter(|&c| c > 0), |d, c| {
                d.child(badge(format!("{c}"), theme))
            })
            .child(div().flex_1())
            .children(control),
    )
}

/// Returns an inset block for grouping related rows inside a card.
fn inset_block(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .p_1()
        .rounded(u(8.0))
        .border_1()
        .border_color(theme.border)
        .bg(with_alpha(theme.field, 0.6))
}

/// Returns a line of de-emphasized explanatory text.
fn muted(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_size(TEXT_SM)
        .text_color(theme.text_faint)
        .child(text)
}

/// Returns a small outlined tag, such as the "seen" marker in the tree.
fn tag(text: &'static str, theme: &Theme) -> Div {
    div()
        .flex_none()
        .px_1()
        .rounded(u(4.0))
        .border_1()
        .border_color(theme.border)
        .text_size(TEXT_XS)
        .text_color(theme.text_faint)
        .child(text)
}
