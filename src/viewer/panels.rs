//! Rendering of the [`Viewer`]: the canvas and the panels floating over it.
//!
//! Each panel is built by one method from the viewer's current state, so a
//! render is a pure function of that state. The panels are positioned
//! absolutely over the canvas, and [`Viewer::insets`] must agree with the
//! sizes used here so camera framing avoids them.

use std::time::SystemTime;

use gpui::prelude::*;
use gpui::{
    AnyElement, ClickEvent, Context, DispatchPhase, Div, FontWeight, HighlightStyle, Hsla,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection, SharedString,
    Stateful, StyledText, Window, canvas, div, list, px,
};

use super::{
    ActivePath, CAMERA_ANIMATION, ContextMenuTarget, DETAIL_WIDTH, DetailTab, ListRow,
    MAX_TRACE_DEPTH, ResizeTarget, SIDEBAR_WIDTH, TOOLBAR_HEIGHT, TreeRow, Viewer,
    clamp_char_boundary, format_age,
};
use crate::assets::Icon;
use crate::graph_view::{self, Camera, Scene};
use crate::search::{Hit, snippet};
use crate::state::ViewMode;
use crate::theme::{Theme, region_hue, with_alpha};
use crate::ui::{
    self, GAP, TEXT_BASE, TEXT_SM, TEXT_XL, TEXT_XS, badge, card, divider, dot, icon, icon_button,
    kbd, label, tooltip, u,
};

const ALIASES_SHOWN: usize = 4;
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
        let drag_button = self.drag.as_ref().map(|d| d.button);
        let resizing = self.resizing.is_some();
        let focus_mode = self.focus_mode;
        let paint_graph = self.view_mode == ViewMode::Canvas;
        let text_scale = self.ui_scale;
        let view = cx.entity().downgrade();
        let painter = canvas(
            move |bounds, _window, _cx| bounds_cell.set(Some(bounds)),
            move |bounds, (), window, cx| {
                if paint_graph {
                    let scene = Scene {
                        graph: &graph,
                        camera,
                        highlight: &highlight,
                        hovered,
                        regions: regions.as_deref(),
                        theme: &theme,
                        text_scale,
                        focus_mode,
                    };
                    graph_view::paint(bounds, &scene, window, cx);
                }
                if resizing {
                    let move_view = view.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = move_view.update(cx, |this, cx| {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    this.resize_panel(e.position.x, window, cx);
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
                if let Some(btn) = drag_button {
                    // Capture phase so panels cannot swallow move/up events mid-drag.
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
                        if phase == DispatchPhase::Capture && e.button == btn {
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
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::canvas_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::canvas_right_click))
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
            let mut scope = String::new();
            if self.query_pinned_only {
                scope.push_str(" in pinned");
            }
            if !self.query_chats.is_empty() {
                scope.push_str(" in chats matching ");
                scope.push_str(&self.query_chats.join(" or "));
            }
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
        let resizing = self.resizing == Some(ResizeTarget::Sidebar);
        // Sibling of the card (not a child) so card overflow clipping does not hide it.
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
                        this.resizing = Some(ResizeTarget::Sidebar);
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
            .children(self.render_filter_chips(cx))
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

    fn render_search_input(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let focused = self.search_focus.is_focused(window);
        let caret = div()
            .flex_none()
            .w(u(1.5))
            .h(u(15.0))
            .when(focused, |d| d.bg(theme.accent));
        let cut = clamp_char_boundary(&self.query, self.query_cursor);
        let at_end = cut == self.query.len();
        let text = if self.query.is_empty() {
            div().flex().items_center().child(caret).child(
                div()
                    .ml(u(1.0))
                    .text_color(theme.text_faint)
                    .child("Search propositions"),
            )
        } else if self.replace_query && focused {
            div()
                .flex()
                .items_center()
                .justify_end()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .bg(with_alpha(theme.accent, 0.25))
                        .rounded(u(3.0))
                        .child(SharedString::from(self.query.clone())),
                )
                .child(caret)
        } else {
            let before = SharedString::from(self.query[..cut].to_string());
            let after = SharedString::from(self.query[cut..].to_string());
            div()
                .flex()
                .items_center()
                .when(at_end, |d| d.justify_end())
                .overflow_hidden()
                .whitespace_nowrap()
                .when(!before.is_empty(), |d| d.child(before))
                .child(caret)
                .when(!after.is_empty(), |d| d.child(after))
        };

        let trailing =
            if !self.query.is_empty() || !self.scoped_chats.is_empty() || self.scoped_pinned {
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
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.scoped_chats.clear();
                        this.scoped_pinned = false;
                        this.set_query(String::new(), Some(0), cx);
                    }))
                    .child(icon(Icon::X, 12.0, theme.text_faint))
                    .into_any_element()
            } else {
                kbd("ctrl-k", &theme, &self.fonts).into_any_element()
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

    fn render_filter_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        let show_pin_toggle = !self.pins.is_empty() && (self.searching() || self.scoped_pinned);
        if self.scoped_chats.is_empty() && !show_pin_toggle {
            return None;
        }
        let theme = self.theme;
        let mut bar = div()
            .px_3()
            .pt_1p5()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1();
        if show_pin_toggle {
            let active = self.scoped_pinned;
            bar = bar.child(
                div()
                    .id("chip-pinned")
                    .h(u(22.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_full()
                    .border_1()
                    .border_color(if active { theme.accent } else { theme.border })
                    .bg(if active {
                        with_alpha(theme.accent, 0.14)
                    } else {
                        theme.field
                    })
                    .text_size(TEXT_XS)
                    .text_color(if active {
                        theme.accent
                    } else {
                        theme.text_muted
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pinned_filter(cx)),
                    )
                    .child(icon(
                        Icon::Pin,
                        10.0,
                        if active {
                            theme.accent
                        } else {
                            theme.text_faint
                        },
                    ))
                    .child("Pinned")
                    .when(active, |d| d.child(icon(Icon::X, 10.0, theme.accent))),
            );
        }
        for &c in &self.scoped_chats {
            let chat = &self.graph.chats[c];
            bar = bar.child(
                div()
                    .id(("chip-chat", c))
                    .max_w_full()
                    .h(u(22.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .rounded_full()
                    .border_1()
                    .border_color(theme.accent)
                    .bg(with_alpha(theme.accent, 0.14))
                    .text_size(TEXT_XS)
                    .text_color(theme.text)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.remove_chat_filter(c, cx)
                    }))
                    .child(dot(theme.region_label(region_hue(&chat.id)), 6.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(chat.display_title().to_string())),
                    )
                    .child(icon(Icon::X, 10.0, theme.accent)),
            );
        }
        Some(bar)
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let target = match row {
                        ListRow::Group(g) if g < this.graph.chats.len() => {
                            Some(ContextMenuTarget::Chat(g))
                        }
                        ListRow::Node { node, .. } => Some(ContextMenuTarget::Node(node)),
                        _ => None,
                    };
                    if let Some(target) = target {
                        cx.stop_propagation();
                        this.open_context_menu(e.position, target, cx);
                    }
                }),
            )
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
                    Some(chat) => (
                        SharedString::from(chat.display_title().to_string()),
                        chat.title.is_none(),
                    ),
                    None if pinned => (SharedString::new_static("Pinned"), false),
                    None => (SharedString::new_static("Without a chat"), true),
                };
                let (glyph, marker) = match chat {
                    Some(chat) => (Icon::Chat, theme.region_label(region_hue(&chat.id))),
                    None if pinned => (Icon::Pin, theme.accent),
                    None => (Icon::Chat, theme.text_faint),
                };
                let fonts = self.fonts.clone();
                let filter_btn = chat.is_some().then(|| {
                    icon_button(("filter-chat", g), Icon::Filter, true, false, &theme)
                        .size(u(22.0))
                        .invisible()
                        .group_hover("chat-row", |s| s.visible())
                        .tooltip(tooltip("Search within this chat", None, &theme, &fonts))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.filter_chat(g, window, cx);
                        }))
                });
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
                let copy_pins = (pinned && !self.pins.is_empty()).then(|| {
                    icon_button("copy-pins", Icon::Copy, true, false, &theme)
                        .size(u(22.0))
                        .invisible()
                        .group_hover("chat-row", |s| s.visible())
                        .tooltip(tooltip(
                            "Copy all pinned propositions",
                            None,
                            &theme,
                            &fonts,
                        ))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.copy_all_pins(cx);
                        }))
                });
                base.mt_1()
                    .group("chat-row")
                    .h(u(32.0))
                    .px_2()
                    .flex()
                    .items_center()
                    .gap_1p5()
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
                    .children(filter_btn)
                    .children(frame)
                    .children(copy_pins)
                    .child(badge(format!("{}", self.group_nodes(g).len()), &theme))
                    .into_any_element()
            }
            ListRow::Node { node, hit, group } => {
                let n = &self.graph.nodes[node];
                let hit = hit.map(|h| &self.hits[h]);
                let matched = HighlightStyle {
                    color: Some(theme.matched),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                };
                let styled = |text: String, ranges: Vec<std::ops::Range<usize>>| -> AnyElement {
                    let s = SharedString::from(text);
                    if ranges.is_empty() {
                        s.into_any_element()
                    } else {
                        StyledText::new(s)
                            .with_highlights(ranges.into_iter().map(|r| (r, matched)))
                            .into_any_element()
                    }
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
                let in_pinned_group = group == Some(self.pinned_group());
                let pin_mark = self.pins.contains(&node) && !in_pinned_group;
                let pin_key = in_pinned_group.then(|| {
                    const KEYS: [&str; 9] = [
                        "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7",
                        "ctrl-8", "ctrl-9",
                    ];
                    self.pins
                        .iter()
                        .position(|&p| p == node)
                        .and_then(|i| KEYS.get(i).copied())
                });
                let pin_key = pin_key.flatten();
                let expand_preview = is_cursor && hit;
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
                                    .when_some(pin_key, |d, k| d.child(kbd(k, &theme, &self.fonts)))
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
                                    .when(!expand_preview, |d| d.truncate())
                                    .when(expand_preview, |d| d.line_height(u(17.0)).pt_0p5())
                                    .font_family(self.fonts.prose.clone())
                                    .text_size(TEXT_SM)
                                    .text_color(if expand_preview {
                                        theme.text_muted
                                    } else {
                                        theme.text_faint
                                    })
                                    .child(detail),
                            ),
                    )
                    .into_any_element()
            }
        };
        div().w_full().px_1p5().child(row).into_any_element()
    }

    // ---- Toolbar ----

    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let fonts = &self.fonts;
        let (theme_icon, theme_tip) = if theme.dark {
            (Icon::Sun, "Switch to Catppuccin Latte")
        } else {
            (Icon::Moon, "Switch to Catppuccin Frappé")
        };
        let canvas_active = self.view_mode == ViewMode::Canvas;
        let mode_pill = |id: &'static str, title: SharedString, active: bool, mode: ViewMode| {
            div()
                .id(id)
                .h(u(24.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(u(6.0))
                .text_size(TEXT_XS)
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .when(active, |d| d.bg(with_alpha(theme.accent, 0.14)))
                .when(!active, |d| d.hover(|s| s.bg(theme.hover)))
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.set_view_mode(mode, cx)),
                )
                .child(title)
        };
        let compare_label = if self.pins.is_empty() {
            SharedString::new_static("Compare")
        } else {
            SharedString::from(format!("Compare {}", self.pins.len()))
        };
        let mode_switch = div()
            .id("view-mode")
            .p_0p5()
            .flex()
            .items_center()
            .gap_0p5()
            .rounded(u(8.0))
            .bg(theme.field)
            .tooltip(tooltip(
                "Canvas / Chains (ctrl-m) / Compare pins (ctrl-e)",
                None,
                &theme,
                fonts,
            ))
            .child(mode_pill(
                "mode-canvas",
                SharedString::new_static("Canvas"),
                canvas_active,
                ViewMode::Canvas,
            ))
            .child(mode_pill(
                "mode-chains",
                SharedString::new_static("Chains"),
                self.view_mode == ViewMode::Chains,
                ViewMode::Chains,
            ))
            .child(mode_pill(
                "mode-compare",
                compare_label,
                self.view_mode == ViewMode::Compare,
                ViewMode::Compare,
            ));

        let copy_mode = div()
            .id("copy-format")
            .h(u(26.0))
            .px_1p5()
            .flex()
            .items_center()
            .rounded(u(6.0))
            .text_size(TEXT_XS)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if self.plain_copy {
                theme.accent
            } else {
                theme.text_muted
            })
            .when(self.plain_copy, |d| d.bg(with_alpha(theme.accent, 0.14)))
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover))
            .tooltip(tooltip(
                if self.plain_copy {
                    "Copying as plain text (click for Markdown)"
                } else {
                    "Copying as Markdown (click for plain text)"
                },
                Some("ctrl-shift-m"),
                &theme,
                fonts,
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_plain_copy(cx)))
            .child(if self.plain_copy { "TXT" } else { "MD" });

        card(&theme)
            .absolute()
            .top(u(GAP))
            .right(u(GAP))
            .h(u(TOOLBAR_HEIGHT))
            .px_1()
            .flex()
            .items_center()
            .gap_0p5()
            .child(mode_switch)
            .child(divider(&theme))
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
                    self.selected.is_some() && canvas_active,
                    false,
                    &theme,
                )
                .tooltip(tooltip(
                    "Frame selection (shift-enter: full derivation)",
                    Some("enter"),
                    &theme,
                    fonts,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.selected.is_some() && this.view_mode == ViewMode::Canvas {
                        this.frame_selection();
                        cx.notify();
                    }
                })),
            )
            .child(
                icon_button("fit", Icon::Maximize, canvas_active, false, &theme)
                    .tooltip(tooltip("Fit whole graph", Some("ctrl-0"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.view_mode == ViewMode::Canvas {
                            this.fit_all(cx);
                        }
                    })),
            )
            .child(divider(&theme))
            .child(
                icon_button(
                    "focus",
                    Icon::EyeOff,
                    canvas_active,
                    self.focus_mode,
                    &theme,
                )
                .tooltip(tooltip(
                    if self.focus_mode {
                        "Show unrelated nodes"
                    } else {
                        "Hide unrelated nodes"
                    },
                    Some("ctrl-h"),
                    &theme,
                    fonts,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.view_mode == ViewMode::Canvas {
                        this.toggle_focus_mode(cx);
                    }
                })),
            )
            .child(
                icon_button(
                    "regions",
                    Icon::Layers,
                    canvas_active,
                    self.show_regions,
                    &theme,
                )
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
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if this.view_mode == ViewMode::Canvas {
                        this.toggle_regions(cx);
                    }
                })),
            )
            .child(copy_mode)
            .child(divider(&theme))
            .child(
                icon_button("reload", Icon::Refresh, !self.reloading, false, &theme)
                    .tooltip(tooltip(
                        "Reload from LearnHarness (auto-updates live)",
                        Some("f5"),
                        &theme,
                        fonts,
                    ))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.reload_graph(true, cx)),
                    ),
            )
            .child(
                icon_button("help", Icon::Keyboard, true, self.help_open, &theme)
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

    fn render_detail(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = self.theme;
        // `top` is in pixels at a scale of 1, for `u`; `max_h` is in window
        // pixels, since it comes from the window's height.
        let top = GAP + TOOLBAR_HEIGHT + 8.0;
        let max_h =
            (f32::from(window.viewport_size().height) - (top + GAP) * self.ui_scale).max(120.0);
        let sel = self.selected?;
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
        let crumbs: Vec<(usize, usize)> = self
            .back
            .iter()
            .enumerate()
            .filter_map(|(i, opt)| opt.map(|n| (i, n)))
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if !crumbs.is_empty() {
            let mut trail = div().flex().flex_wrap().items_center().gap_1();
            for (back_ix, n) in crumbs {
                let name = SharedString::from(graph.nodes[n].name.clone());
                trail = trail
                    .child(
                        div()
                            .id(("crumb", back_ix))
                            .max_w(u(110.0))
                            .truncate()
                            .px_1()
                            .rounded(u(4.0))
                            .text_size(TEXT_XS)
                            .text_color(theme.text_faint)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.hover).text_color(theme.text))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.jump_back_to(back_ix, cx)
                            }))
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(TEXT_XS)
                            .text_color(theme.border)
                            .child("\u{203a}"),
                    );
            }
            body.push(trail.into_any_element());
        }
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
                        .child(ui::prose(&node.statement, &theme)),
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
                        .tooltip(tooltip(
                            "Click: show in sidebar · Shift-click: filter search",
                            None,
                            &theme,
                            fonts,
                        ))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            if e.modifiers().shift {
                                this.filter_chat(c, window, cx);
                            } else {
                                this.show_chat(c, cx);
                            }
                        }))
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

        if let Some(active) = &self.path {
            body.push(self.render_path(sel, active, cx).into_any_element());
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
                        .child(ui::prose(alias, &theme)),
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

        let tab_btn = |id: &'static str, title: &'static str, count: usize, tab: DetailTab| {
            let active = self.detail_tab == tab;
            div()
                .id(id)
                .flex_1()
                .h(u(26.0))
                .px_2()
                .flex()
                .items_center()
                .justify_center()
                .gap_1p5()
                .rounded(u(6.0))
                .text_size(TEXT_XS)
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if active {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .when(active, |d| d.bg(with_alpha(theme.accent, 0.14)))
                .when(!active, |d| d.hover(|s| s.bg(theme.hover)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.detail_tab = tab;
                    this.detail_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
                    cx.notify();
                }))
                .child(title)
                .when(count > 0, |d| {
                    d.child(
                        div()
                            .text_size(TEXT_XS)
                            .text_color(if active {
                                theme.accent
                            } else {
                                theme.text_faint
                            })
                            .child(format!("{count}")),
                    )
                })
        };
        let direct_count = node.concluded_by.len() + node.premise_of.len();
        let deriv_count = self
            .tree
            .iter()
            .filter(|r| matches!(r, TreeRow::Node { .. }))
            .count();
        let cons_count = self
            .consequences
            .iter()
            .filter(|r| matches!(r, TreeRow::Node { .. }))
            .count();
        body.push(
            div()
                .id("detail-tabs")
                .p_0p5()
                .flex()
                .items_center()
                .gap_0p5()
                .rounded(u(8.0))
                .border_1()
                .border_color(theme.border)
                .bg(theme.field)
                .tooltip(tooltip("Switch tabs", Some("[ / ]"), &theme, fonts))
                .child(tab_btn(
                    "tab-direct",
                    "Direct",
                    direct_count,
                    DetailTab::Direct,
                ))
                .child(tab_btn(
                    "tab-deriv",
                    "Derivation",
                    deriv_count,
                    DetailTab::Derivation,
                ))
                .child(tab_btn(
                    "tab-cons",
                    "Consequences",
                    cons_count,
                    DetailTab::Consequences,
                ))
                .into_any_element(),
        );

        let depth = self.trace_depth;
        let make_stepper = || {
            div()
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
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_trace_depth(depth + 1, cx),
                    )),
                )
        };

        match self.detail_tab {
            DetailTab::Direct => {
                // Show key hints 1-9 only at each linked proposition's first occurrence.
                let targets = self.jump_targets();
                let mut numbered = 0u16;
                let mut number = |node: usize| {
                    let i = targets.iter().position(|&t| t == node)?;
                    let bit = 1u16 << i;
                    if numbered & bit != 0 {
                        return None;
                    }
                    numbered |= bit;
                    Some(i + 1)
                };

                let mut link_id = 0usize;
                let mut next_link = || {
                    link_id += 1;
                    ("link", link_id)
                };

                let count = node.concluded_by.len();
                let mut follows = section("Follows from", Some(count), None, &theme);
                if count == 0 {
                    follows =
                        follows.child(muted("No recorded premises: a starting point.", &theme));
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
                        block = block.child(self.node_link(
                            next_link(),
                            p,
                            theme.premise,
                            number(p),
                            true,
                            cx,
                        ));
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
                        true,
                        cx,
                    ));
                    if !others.is_empty() {
                        block = block.child(
                            div()
                                .pl(u(25.0))
                                .pr_1p5()
                                .pb_0p5()
                                .text_size(TEXT_XS)
                                .text_color(theme.text_faint)
                                .child(format!("with {}", others.join(", "))),
                        );
                    }
                    leads = leads.child(block);
                }
                body.push(leads.into_any_element());
            }
            DetailTab::Derivation => {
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
                            "Copy derivation",
                            Some("ctrl-shift-c"),
                            &theme,
                            fonts,
                        ))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.copy_derivation(cx)),
                        ),
                    )
                    .child(make_stepper());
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
            }
            DetailTab::Consequences => {
                let controls = div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        icon_button(
                            "copy-consequences",
                            Icon::Copy,
                            !self.consequences.is_empty(),
                            false,
                            &theme,
                        )
                        .size(u(24.0))
                        .tooltip(tooltip("Copy consequences", None, &theme, fonts))
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.copy_consequences(cx)),
                        ),
                    )
                    .child(make_stepper());
                let mut consequences = section(
                    "Consequences",
                    None,
                    Some(controls.into_any_element()),
                    &theme,
                );
                if self.consequences.is_empty() {
                    consequences =
                        consequences.child(muted("Nothing follows from it yet.", &theme));
                }
                let mut tree = div().flex().flex_col();
                for (i, row) in self.consequences.iter().enumerate() {
                    tree =
                        tree.child(self.tree_row(("consequence", i), row, theme.consequence, cx));
                }
                body.push(consequences.child(tree).into_any_element());
            }
        }

        let accent = theme.accent;
        let resizing = self.resizing == Some(ResizeTarget::Detail);
        let handle = div()
            .id("detail-resize")
            .occlude()
            .absolute()
            .top(u(top + 12.0))
            .bottom(u(GAP + 12.0))
            .right(u(GAP + self.detail_width - 4.0))
            .w(u(8.0))
            .flex()
            .justify_center()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .group("detail-resize")
            .tooltip(tooltip(
                "Drag to resize, double-click to reset",
                None,
                &theme,
                fonts,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        this.detail_width = DETAIL_WIDTH;
                        this.save_state();
                    } else {
                        this.resizing = Some(ResizeTarget::Detail);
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
                    .group_hover("detail-resize", move |s| s.bg(with_alpha(accent, 0.6))),
            );

        let panel = card(&theme)
            .id("detail")
            .absolute()
            .top(u(top))
            .right(u(GAP))
            .w(u(self.detail_width))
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
                    .gap_4()
                    .children(body),
            );

        Some(
            div()
                .absolute()
                .inset_0()
                .child(panel)
                .child(handle)
                .into_any_element(),
        )
    }

    fn tree_row(
        &self,
        id: (&'static str, usize),
        row: &TreeRow,
        color: Hsla,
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
            } => {
                let n = &self.graph.nodes[node];
                div()
                    .id(id)
                    .h(u(26.0))
                    .flex()
                    .items_center()
                    .rounded(u(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.hover))
                    .tooltip(tooltip(n.statement.clone(), None, &theme, &self.fonts))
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
                                    color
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
                                    .child(SharedString::from(n.name.clone())),
                            )
                            .when(repeat, |d| d.child(tag("seen", &theme)))
                            .when(more, |d| d.child(tag("more", &theme))),
                    )
                    .into_any_element()
            }
        }
    }

    fn render_path(&self, from: usize, active: &ActivePath, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let fonts = &self.fonts;
        let mode_pill = active.has_causal.then(|| {
            let causal = active.causal_forward.is_some();
            div()
                .id("path-mode")
                .h(u(22.0))
                .px_1p5()
                .flex()
                .items_center()
                .rounded(u(6.0))
                .border_1()
                .border_color(if causal { theme.accent } else { theme.border })
                .bg(if causal {
                    with_alpha(theme.accent, 0.14)
                } else {
                    theme.field
                })
                .text_size(TEXT_XS)
                .text_color(if causal {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover))
                .tooltip(tooltip(
                    if causal {
                        "Directed derivation (click for shortest undirected)"
                    } else {
                        "Shortest undirected (click for directed derivation)"
                    },
                    None,
                    &theme,
                    fonts,
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_path_mode(cx)))
                .child(if causal { "directed" } else { "any" })
        });
        let controls = div()
            .flex()
            .items_center()
            .gap_1()
            .children(mode_pill)
            .child(
                icon_button("copy-path", Icon::Copy, true, false, &theme)
                    .size(u(24.0))
                    .tooltip(tooltip("Copy path", None, &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_path(cx))),
            )
            .child(
                icon_button("clear-path", Icon::X, true, false, &theme)
                    .size(u(24.0))
                    .tooltip(tooltip("Hide path", Some("esc"), &theme, fonts))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear_path(cx))),
            );
        let mut list = inset_block(&theme).child(self.node_link(
            ("path", 0),
            from,
            theme.selected,
            None,
            false,
            cx,
        ));
        let mut prev = from;
        for (i, step) in active.steps.iter().enumerate() {
            let chain = &self.graph.chains[step.chain];
            let through = if step.supports { prev } else { step.node };
            let others: Vec<&str> = chain
                .premises
                .iter()
                .filter(|&&p| p != through)
                .map(|&p| self.graph.nodes[p].name.as_str())
                .collect();
            let relation: SharedString = match (step.supports, others.is_empty()) {
                (true, true) => SharedString::new_static("supports"),
                (true, false) => format!("with {}, supports", others.join(", ")).into(),
                (false, true) => SharedString::new_static("follows from"),
                (false, false) => format!("follows from, with {}", others.join(", ")).into(),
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
                .child(self.node_link(("path", i + 1), step.node, theme.accent, None, false, cx));
            prev = step.node;
        }
        let title = &self.graph.nodes[active.target].name;
        let kind = match active.causal_forward {
            Some(true) => "directed \u{2192}",
            Some(false) => "directed \u{2190}",
            None => "undirected",
        };
        section(
            "Path",
            Some(active.steps.len()),
            Some(controls.into_any_element()),
            &theme,
        )
        .child(
            div()
                .text_size(TEXT_XS)
                .text_color(theme.text_faint)
                .child(format!("to {title} ({kind})")),
        )
        .child(list)
    }

    fn node_link(
        &self,
        id: (&'static str, usize),
        node: usize,
        color: Hsla,
        number: Option<usize>,
        show_statement: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let theme = self.theme;
        let n = &self.graph.nodes[node];
        let key = number.and_then(|n| DIGITS.get(n.wrapping_sub(1)).copied());
        div()
            .id(id)
            .py_1()
            .px_1p5()
            .flex()
            .flex_col()
            .gap_0p5()
            .rounded(u(6.0))
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover))
            .tooltip(tooltip(n.statement.clone(), None, &theme, &self.fonts))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.select(Some(node), true, true, cx)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(dot(color, 7.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TEXT_SM)
                            .text_color(theme.text)
                            .child(SharedString::from(n.name.clone())),
                    )
                    .when_some(key, |d, key| d.child(kbd(key, &theme, &self.fonts))),
            )
            .when(show_statement && !n.statement.is_empty(), |d| {
                d.child(
                    div()
                        .pl(u(15.0))
                        .truncate()
                        .font_family(self.fonts.prose.clone())
                        .text_size(TEXT_XS)
                        .text_color(theme.text_faint)
                        .child(SharedString::from(n.statement.clone())),
                )
            })
    }

    fn render_help(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let fonts = &self.fonts;
        let max_h = (f32::from(window.viewport_size().height) - 96.0).max(200.0);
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
        let modal = card(&theme)
            .id("help")
            .w(u(380.0))
            .max_h(px(max_h))
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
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
                    .child(line(&["ctrl-k", "ctrl-v"], "Search / paste from anywhere"))
                    .child(line(
                        &["in:chat", "in:pinned", "\"phrase\""],
                        "Filter chat, pins, exact phrase",
                    ))
                    .child(line(
                        &["a | b", "!word", "^pre"],
                        "Search OR, exclude, prefix",
                    ))
                    .child(line(&["ctrl-m", "ctrl-e"], "Chains view / Compare pins"))
                    .child(line(
                        &["up", "down", "left", "right", "space"],
                        "Navigate list / expand Chains",
                    ))
                    .child(line(
                        &["enter", "shift-enter"],
                        "Frame selection / full derivation",
                    ))
                    .child(line(
                        &["j", "k", "[", "]"],
                        "Scroll detail / switch detail tabs",
                    ))
                    .child(line(&["1-9", "alt-1-9"], "Jump to linked proposition"))
                    .child(line(&["ctrl-1-9"], "Jump to pinned proposition"))
                    .child(line(&["alt-left", "alt-right"], "Back, forward"))
                    .child(line(&["ctrl-r"], "Find path (prefers directed)"))
                    .child(line(&["ctrl-d"], "Pin or unpin"))
                    .child(line(&["ctrl-h"], "Focus mode (hide unrelated)"))
                    .child(line(
                        &["ctrl-c", "ctrl-shift-c"],
                        "Copy proposition / derivation",
                    ))
                    .child(line(&["ctrl-shift-m"], "Toggle Markdown / plain copy"))
                    .child(line(&["ctrl-shift-=", "ctrl-shift--"], "Text size"))
                    .child(line(
                        &["ctrl-0", "ctrl-b", "ctrl-g"],
                        "Fit all, sidebar, regions",
                    ))
                    .child(line(
                        &["f5", "ctrl-t", "esc"],
                        "Reload, theme, close/deselect",
                    )),
            );
        div()
            .id("help-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.help_open = false;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(modal)
    }

    fn render_context_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let menu = self.context_menu.as_ref()?;
        let theme = self.theme;
        let fonts = &self.fonts;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        let width = 240.0;
        let s = self.ui_scale;
        let (x, y) = (f32::from(menu.position.x), f32::from(menu.position.y));

        let sep = || {
            div()
                .my_1()
                .h(px(1.0))
                .w_full()
                .bg(with_alpha(theme.border, 0.7))
                .into_any_element()
        };
        type MenuAction = Box<dyn Fn(&mut Viewer, &mut Window, &mut Context<Viewer>)>;
        let item = |id: &'static str,
                    glyph: Icon,
                    text: SharedString,
                    shortcut: Option<&'static str>,
                    color: Hsla,
                    action: MenuAction|
         -> AnyElement {
            div()
                .id(id)
                .h(u(28.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded(u(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(theme.hover))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.context_menu = None;
                    action(this, window, cx);
                    cx.notify();
                }))
                .child(icon(glyph, 13.0, color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(TEXT_SM)
                        .text_color(theme.text)
                        .child(text),
                )
                .when_some(shortcut, |d, k| d.child(kbd(k, &theme, fonts)))
                .into_any_element()
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        match menu.target {
            ContextMenuTarget::Node(node) => {
                let n = &self.graph.nodes[node];
                let pinned = self.pins.contains(&node);
                rows.push(
                    div()
                        .px_2()
                        .py_1()
                        .truncate()
                        .text_size(TEXT_XS)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_faint)
                        .child(SharedString::from(n.name.clone()))
                        .into_any_element(),
                );
                rows.push(sep());
                rows.push(item(
                    "ctx-frame",
                    Icon::Locate,
                    SharedString::new_static(if self.selected == Some(node) {
                        "Frame on canvas"
                    } else {
                        "Select & frame"
                    }),
                    None,
                    theme.text_muted,
                    Box::new(move |this, _, cx| {
                        this.view_mode = ViewMode::Canvas;
                        this.save_state();
                        this.select(Some(node), true, true, cx);
                    }),
                ));
                rows.push(item(
                    "ctx-pin",
                    Icon::Pin,
                    SharedString::new_static(if pinned { "Unpin" } else { "Pin" }),
                    Some("ctrl-d"),
                    if pinned {
                        theme.accent
                    } else {
                        theme.text_muted
                    },
                    Box::new(move |this, _, cx| this.toggle_pin_node(node, cx)),
                ));
                if let Some(sel) = self.selected
                    && sel != node
                {
                    let sel_name = &self.graph.nodes[sel].name;
                    rows.push(item(
                        "ctx-path-to",
                        Icon::Route,
                        SharedString::from(format!("Path from {sel_name}")),
                        None,
                        theme.accent,
                        Box::new(move |this, _, cx| this.set_path_target(node, cx)),
                    ));
                } else {
                    rows.push(item(
                        "ctx-path-from",
                        Icon::Route,
                        SharedString::new_static("Find path from here..."),
                        Some("ctrl-r"),
                        theme.text_muted,
                        Box::new(move |this, window, cx| this.start_path_from(node, window, cx)),
                    ));
                }
                rows.push(item(
                    "ctx-chains",
                    Icon::ListTree,
                    SharedString::new_static("Show chains around this"),
                    None,
                    theme.text_muted,
                    Box::new(move |this, _, cx| this.show_chains_around(node, cx)),
                ));
                rows.push(sep());
                rows.push(item(
                    "ctx-copy-prop",
                    Icon::Copy,
                    SharedString::new_static("Copy proposition"),
                    Some("ctrl-c"),
                    theme.text_muted,
                    Box::new(move |this, _, cx| this.copy_node(node, cx)),
                ));
                rows.push(item(
                    "ctx-copy-stmt",
                    Icon::Copy,
                    SharedString::new_static("Copy statement only"),
                    None,
                    theme.text_muted,
                    Box::new(move |this, _, cx| this.copy_statement(node, cx)),
                ));
                if !n.concluded_by.is_empty() {
                    rows.push(item(
                        "ctx-copy-deriv",
                        Icon::Copy,
                        SharedString::new_static("Copy derivation"),
                        Some("ctrl-shift-c"),
                        theme.premise,
                        Box::new(move |this, _, cx| this.copy_node_derivation(node, cx)),
                    ));
                }
                if !n.premise_of.is_empty() {
                    rows.push(item(
                        "ctx-copy-cons",
                        Icon::Copy,
                        SharedString::new_static("Copy consequences"),
                        None,
                        theme.consequence,
                        Box::new(move |this, _, cx| this.copy_node_consequences(node, cx)),
                    ));
                }
                if let Some(&chat) = n.chats.first() {
                    let chat_title = self.graph.chats[chat].display_title();
                    rows.push(sep());
                    rows.push(item(
                        "ctx-filter-chat",
                        Icon::Filter,
                        SharedString::from(format!("Filter: {chat_title}")),
                        None,
                        theme.region_label(region_hue(&self.graph.chats[chat].id)),
                        Box::new(move |this, window, cx| this.filter_chat(chat, window, cx)),
                    ));
                }
            }
            ContextMenuTarget::Chat(chat) => {
                let title = self.graph.chats[chat].display_title();
                rows.push(
                    div()
                        .px_2()
                        .py_1()
                        .truncate()
                        .text_size(TEXT_XS)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_faint)
                        .child(SharedString::from(title.to_string()))
                        .into_any_element(),
                );
                rows.push(sep());
                rows.push(item(
                    "ctx-chat-filter",
                    Icon::Filter,
                    SharedString::new_static("Search within this chat"),
                    None,
                    theme.accent,
                    Box::new(move |this, window, cx| this.filter_chat(chat, window, cx)),
                ));
                rows.push(item(
                    "ctx-chat-frame",
                    Icon::Locate,
                    SharedString::new_static("Show chat on canvas"),
                    None,
                    theme.text_muted,
                    Box::new(move |this, _, cx| {
                        this.view_mode = ViewMode::Canvas;
                        this.save_state();
                        this.frame_chat(chat, cx);
                    }),
                ));
                rows.push(sep());
                rows.push(item(
                    "ctx-expand-all",
                    Icon::ChevronDown,
                    SharedString::new_static("Expand all chats"),
                    None,
                    theme.text_muted,
                    Box::new(|this, _, cx| this.set_all_groups_collapsed(false, cx)),
                ));
                rows.push(item(
                    "ctx-collapse-all",
                    Icon::ChevronRight,
                    SharedString::new_static("Collapse all chats"),
                    None,
                    theme.text_muted,
                    Box::new(|this, _, cx| this.set_all_groups_collapsed(true, cx)),
                ));
            }
            ContextMenuTarget::Canvas => {
                rows.push(item(
                    "ctx-fit",
                    Icon::Maximize,
                    SharedString::new_static("Fit whole graph"),
                    Some("ctrl-0"),
                    theme.text_muted,
                    Box::new(|this, _, cx| this.fit_all(cx)),
                ));
                if self.highlight.dimming {
                    rows.push(item(
                        "ctx-frame-hl",
                        Icon::Locate,
                        SharedString::new_static("Frame highlighted"),
                        Some("shift-enter"),
                        theme.text_muted,
                        Box::new(|this, _, cx| this.frame_highlighted(cx)),
                    ));
                }
                rows.push(sep());
                rows.push(item(
                    "ctx-focus",
                    Icon::EyeOff,
                    SharedString::new_static(if self.focus_mode {
                        "Show unrelated nodes"
                    } else {
                        "Focus mode (hide unrelated)"
                    }),
                    Some("ctrl-h"),
                    if self.focus_mode {
                        theme.accent
                    } else {
                        theme.text_muted
                    },
                    Box::new(|this, _, cx| this.toggle_focus_mode(cx)),
                ));
                rows.push(item(
                    "ctx-regions",
                    Icon::Layers,
                    SharedString::new_static(if self.show_regions {
                        "Hide chat regions"
                    } else {
                        "Show chat regions"
                    }),
                    Some("ctrl-g"),
                    theme.text_muted,
                    Box::new(|this, _, cx| this.toggle_regions(cx)),
                ));
                rows.push(item(
                    "ctx-reload",
                    Icon::Refresh,
                    SharedString::new_static("Reload from LearnHarness"),
                    Some("f5"),
                    theme.text_muted,
                    Box::new(|this, _, cx| this.reload_graph(true, cx)),
                ));
                if self.selected.is_some() {
                    rows.push(sep());
                    rows.push(item(
                        "ctx-deselect",
                        Icon::X,
                        SharedString::new_static("Clear selection"),
                        Some("esc"),
                        theme.text_muted,
                        Box::new(|this, _, cx| this.clear_selection(cx)),
                    ));
                }
            }
        }

        let panel = card(&theme)
            .id("context-menu")
            .absolute()
            .w(u(width))
            .p_1()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows);
        let panel = if x + width * s > vw - 8.0 {
            panel.right(px((vw - x).max(8.0)))
        } else {
            panel.left(px(x))
        };
        let panel = if y > vh * 0.65 {
            panel.bottom(px((vh - y).max(8.0)))
        } else {
            panel.top(px(y))
        };

        Some(
            div()
                .id("context-menu-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.close_context_menu(cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        this.close_context_menu(cx);
                        cx.stop_propagation();
                    }),
                )
                .child(panel),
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
                    .child(ui::prose(&n.statement, &theme)),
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
        let legend = |color: Hsla, text: &'static str| {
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
                let d = if self.path.is_some() {
                    d.child(legend(theme.selected, "start"))
                        .child(legend(theme.accent, "path"))
                } else if self.searching() && self.selected.is_none() {
                    d.child(legend(theme.matched, "match"))
                } else {
                    d.child(legend(theme.selected, "selected"))
                        .child(legend(theme.premise, "derivation"))
                        .child(legend(theme.consequence, "supports"))
                };
                d.child(div().flex_none().w(px(1.0)).h(u(14.0)).bg(theme.border))
            })
            .when(self.focus_mode && self.view_mode == ViewMode::Canvas, |d| {
                d.child(tag("focus", &theme))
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
        let chains = (self.view_mode == ViewMode::Chains).then(|| self.render_chains_view(cx));
        let compare = (self.view_mode == ViewMode::Compare).then(|| self.render_compare_view(cx));
        let sidebar = self.render_sidebar(window, cx);
        let detail = self.render_detail(window, cx);
        let help = self.help_open.then(|| self.render_help(window, cx));
        let hover_preview = (self.view_mode == ViewMode::Canvas && self.context_menu.is_none())
            .then(|| self.render_hover_preview(window))
            .flatten();
        let context_menu = self.render_context_menu(window, cx);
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
            .children(chains)
            .children(compare)
            .child(self.render_status(window))
            .child(sidebar)
            .child(self.render_toolbar(cx))
            .children(detail)
            .children(empty)
            // Over the panels; takes no pointer input.
            .children(hover_preview)
            .children(context_menu)
            .children(help)
    }
}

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

fn muted(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_size(TEXT_SM)
        .text_color(theme.text_faint)
        .child(text)
}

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
