//! The main window: search panel, graph canvas and chain panel.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use gpui::prelude::*;
use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, FocusHandle, FontWeight, HighlightStyle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NavigationDirection,
    PinchEvent, Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollStrategy,
    SharedString, StyledText, UniformListScrollHandle, Window, canvas, div, point, px,
    uniform_list,
};

use crate::data::Graph;
use crate::graph_view::{self, Camera, Highlight};
use crate::search::{Hit, SearchIndex};
use crate::theme;

const SEARCH_WIDTH: f32 = 340.0;
const DETAIL_WIDTH: f32 = 420.0;
const ROW_HEIGHT: f32 = 46.0;
const CAMERA_ANIMATION: Duration = Duration::from_millis(220);
const DEFAULT_TRACE_DEPTH: usize = 4;
const MAX_TRACE_DEPTH: usize = 12;
const MAX_TREE_ROWS: usize = 400;
const DRAG_THRESHOLD: f32 = 3.0;

struct CameraAnimation {
    from: Camera,
    to: Camera,
    start: Instant,
}

struct Drag {
    origin: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
}

/// A row in the derivation tree of the selected node.
enum TreeRow {
    /// A premise at `depth`. `repeat` marks a node already shown earlier in
    /// the tree; `more` marks a node whose own premises are cut off by the
    /// depth limit.
    Node {
        node: usize,
        depth: usize,
        repeat: bool,
        more: bool,
    },
    /// Header for one of several independent arguments for the same node.
    Argument {
        depth: usize,
        index: usize,
        count: usize,
    },
}

pub struct Viewer {
    graph: Rc<Graph>,
    index: SearchIndex,
    query: String,
    /// When set, the next typed character replaces the whole query.
    replace_query: bool,
    hits: Rc<Vec<Hit>>,
    cursor: usize,
    last_query: Duration,
    list_scroll: UniformListScrollHandle,
    detail_scroll: ScrollHandle,
    selected: Option<usize>,
    back: Vec<usize>,
    forward: Vec<usize>,
    highlight: Rc<Highlight>,
    tree: Vec<TreeRow>,
    trace_depth: usize,
    camera: Camera,
    camera_ready: bool,
    animation: Option<CameraAnimation>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    hovered: Option<usize>,
    search_focus: FocusHandle,
    root_focus: FocusHandle,
}

impl Viewer {
    pub fn new(graph: Graph, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let graph = Rc::new(graph);
        let mut index = SearchIndex::new(&graph);
        let hits = Rc::new(index.query(&graph, ""));
        let search_focus = cx.focus_handle();
        window.focus(&search_focus, cx);
        Self {
            highlight: Rc::new(Highlight::compute(&graph, None, DEFAULT_TRACE_DEPTH)),
            graph,
            index,
            query: String::new(),
            replace_query: false,
            hits,
            cursor: 0,
            last_query: Duration::ZERO,
            list_scroll: UniformListScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            selected: None,
            back: Vec::new(),
            forward: Vec::new(),
            tree: Vec::new(),
            trace_depth: DEFAULT_TRACE_DEPTH,
            camera: Camera {
                center: [0.0, 0.0],
                zoom: 1.0,
            },
            camera_ready: false,
            animation: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            drag: None,
            hovered: None,
            search_focus,
            root_focus: cx.focus_handle(),
        }
    }

    fn canvas_size(&self, window: &Window) -> [f32; 2] {
        match self.canvas_bounds.get() {
            Some(b) => [f32::from(b.size.width), f32::from(b.size.height)],
            None => {
                let vp = window.viewport_size();
                [
                    (f32::from(vp.width) - SEARCH_WIDTH - DETAIL_WIDTH).max(200.0),
                    (f32::from(vp.height) - 28.0).max(200.0),
                ]
            }
        }
    }

    // ---- search ----

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.replace_query = false;
        let start = Instant::now();
        let graph = self.graph.clone();
        self.hits = Rc::new(self.index.query(&graph, &self.query));
        self.last_query = start.elapsed();
        self.cursor = 0;
        self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let last = self.hits.len() as isize - 1;
        self.cursor = (self.cursor as isize + delta).clamp(0, last) as usize;
        self.list_scroll
            .scroll_to_item(self.cursor, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn open_hit(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(hit) = self.hits.get(ix) else {
            return;
        };
        let node = hit.node;
        self.cursor = ix;
        self.select(node, true, true, cx);
    }

    fn focus_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.search_focus, cx);
        self.replace_query = replace && !self.query.is_empty();
        cx.notify();
    }

    fn focus_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        self.replace_query = false;
        cx.notify();
    }

    // ---- selection and navigation ----

    fn select(&mut self, node: usize, record: bool, center: bool, cx: &mut Context<Self>) {
        if record
            && let Some(current) = self.selected
            && current != node
        {
            self.back.push(current);
            self.forward.clear();
        }
        self.selected = Some(node);
        self.refresh_selection();
        self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
        if center {
            self.frame_selection();
        }
        cx.notify();
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(current) = self.selected.take() {
            self.back.push(current);
            self.forward.clear();
        }
        self.refresh_selection();
        cx.notify();
    }

    fn refresh_selection(&mut self) {
        self.highlight = Rc::new(Highlight::compute(
            &self.graph,
            self.selected,
            self.trace_depth,
        ));
        self.tree = match self.selected {
            Some(node) => derivation_rows(&self.graph, node, self.trace_depth),
            None => Vec::new(),
        };
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(node) = self.back.pop() {
            if let Some(current) = self.selected {
                self.forward.push(current);
            }
            self.select(node, false, true, cx);
        }
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(node) = self.forward.pop() {
            if let Some(current) = self.selected {
                self.back.push(current);
            }
            self.select(node, false, true, cx);
        }
    }

    fn set_trace_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.trace_depth = depth.clamp(1, MAX_TRACE_DEPTH);
        self.refresh_selection();
        cx.notify();
    }

    // ---- camera ----

    fn animate_to(&mut self, target: Camera) {
        self.animation = Some(CameraAnimation {
            from: self.camera,
            to: target,
            start: Instant::now(),
        });
    }

    /// Frames the selected node together with its direct premises and the
    /// conclusions it directly supports.
    fn frame_selection(&mut self) {
        let Some(sel) = self.selected else {
            return;
        };
        let graph = &self.graph;
        let mut min = graph.nodes[sel].pos;
        let mut max = min;
        let mut count = 0;
        for n in graph.neighbors(sel) {
            let p = graph.nodes[n].pos;
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
            count += 1;
        }
        let size = self.last_canvas_size();
        let target = if count == 0 {
            Camera {
                center: graph.nodes[sel].pos,
                zoom: self.camera.zoom,
            }
        } else {
            let mut cam = Camera::fit((min, max), size);
            cam.zoom = cam.zoom.min(self.camera.zoom.max(1.5));
            cam
        };
        self.animate_to(target);
    }

    fn last_canvas_size(&self) -> [f32; 2] {
        self.canvas_bounds
            .get()
            .map(|b| [f32::from(b.size.width), f32::from(b.size.height)])
            .unwrap_or([800.0, 600.0])
    }

    fn fit_all(&mut self, cx: &mut Context<Self>) {
        let target = Camera::fit(self.graph.bounds, self.last_canvas_size());
        self.animate_to(target);
        cx.notify();
    }

    // ---- input ----

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();
        let ctrl = m.control || m.platform;

        let handled = if ctrl && !m.alt && matches!(key, "k" | "f" | "l") {
            self.focus_search(true, window, cx);
            true
        } else if m.alt && key == "left" {
            self.go_back(cx);
            true
        } else if m.alt && key == "right" {
            self.go_forward(cx);
            true
        } else if ctrl && key == "0" {
            self.fit_all(cx);
            true
        } else if self.search_focus.is_focused(window) {
            self.search_key(event, window, cx)
        } else {
            self.canvas_key(event, window, cx)
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn search_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let ctrl = m.control || m.platform;
        match ks.key.as_str() {
            "escape" => {
                if self.query.is_empty() {
                    self.focus_canvas(window, cx);
                } else {
                    self.set_query(String::new(), cx);
                }
            }
            "enter" => {
                self.open_hit(self.cursor, cx);
                self.replace_query = true;
            }
            "tab" => self.focus_canvas(window, cx),
            "up" => self.move_cursor(-1, cx),
            "down" => self.move_cursor(1, cx),
            "pageup" => self.move_cursor(-10, cx),
            "pagedown" => self.move_cursor(10, cx),
            "p" if ctrl => self.move_cursor(-1, cx),
            "n" if ctrl => self.move_cursor(1, cx),
            "a" if ctrl => {
                self.replace_query = !self.query.is_empty();
                cx.notify();
            }
            "u" if ctrl => self.set_query(String::new(), cx),
            "backspace" => {
                let next = if self.replace_query {
                    String::new()
                } else if ctrl {
                    delete_word(&self.query)
                } else {
                    let mut q = self.query.clone();
                    q.pop();
                    q
                };
                self.set_query(next, cx);
            }
            "w" if ctrl => {
                let next = delete_word(&self.query);
                self.set_query(next, cx);
            }
            _ => {
                if ctrl {
                    return false;
                }
                let Some(text) = ks.key_char.as_deref() else {
                    return false;
                };
                if text.is_empty() || text.chars().any(char::is_control) {
                    return false;
                }
                let mut next = if self.replace_query {
                    String::new()
                } else {
                    self.query.clone()
                };
                next.push_str(text);
                self.set_query(next, cx);
            }
        }
        true
    }

    fn canvas_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let ctrl = m.control || m.platform;
        let step = 80.0;
        match ks.key.as_str() {
            "escape" => self.clear_selection(cx),
            "tab" | "/" => self.focus_search(true, window, cx),
            "enter" => {
                self.frame_selection();
                cx.notify();
            }
            "backspace" => self.go_back(cx),
            "left" => self.pan(step, 0.0, cx),
            "right" => self.pan(-step, 0.0, cx),
            "up" => self.pan(0.0, step, cx),
            "down" => self.pan(0.0, -step, cx),
            "=" | "+" if ctrl => self.zoom_center(1.25, cx),
            "-" if ctrl => self.zoom_center(0.8, cx),
            _ => {
                if ctrl {
                    return false;
                }
                let Some(text) = ks.key_char.as_deref() else {
                    return false;
                };
                if text.is_empty() || text.trim().is_empty() || text.chars().any(char::is_control) {
                    return false;
                }
                window.focus(&self.search_focus, cx);
                self.set_query(text.to_string(), cx);
            }
        }
        true
    }

    fn pan(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.animation = None;
        self.camera.pan(dx, dy);
        cx.notify();
    }

    fn zoom_center(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(bounds) = self.canvas_bounds.get() {
            self.animation = None;
            self.camera.zoom_at(bounds.center(), &bounds, factor);
            cx.notify();
        }
    }

    fn canvas_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.root_focus, cx);
        self.animation = None;
        self.drag = Some(Drag {
            origin: event.position,
            last: event.position,
            moved: false,
        });
        if event.click_count == 2
            && let Some(bounds) = self.canvas_bounds.get()
            && let Some(node) =
                graph_view::hit_test(&self.graph, &self.camera, &bounds, event.position)
        {
            self.select(node, true, true, cx);
        }
        cx.notify();
    }

    fn canvas_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(drag) = &mut self.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.drag = None;
                return;
            }
            let dx = f32::from(event.position.x - drag.last.x);
            let dy = f32::from(event.position.y - drag.last.y);
            if !drag.moved {
                let tx = f32::from(event.position.x - drag.origin.x);
                let ty = f32::from(event.position.y - drag.origin.y);
                drag.moved = tx * tx + ty * ty > DRAG_THRESHOLD * DRAG_THRESHOLD;
            }
            drag.last = event.position;
            if drag.moved {
                self.camera.pan(dx, dy);
                cx.notify();
            }
            return;
        }
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        let hovered = graph_view::hit_test(&self.graph, &self.camera, &bounds, event.position);
        if hovered != self.hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }

    fn canvas_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved
            && let Some(bounds) = self.canvas_bounds.get()
            && let Some(node) =
                graph_view::hit_test(&self.graph, &self.camera, &bounds, event.position)
        {
            self.select(node, true, false, cx);
        }
        cx.notify();
    }

    fn canvas_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        self.animation = None;
        match event.delta {
            ScrollDelta::Pixels(delta) if !event.modifiers.control => {
                self.camera.pan(f32::from(delta.x), f32::from(delta.y));
            }
            delta => {
                let dy = f32::from(delta.pixel_delta(px(20.0)).y);
                let factor = (dy * 0.006).exp();
                self.camera.zoom_at(event.position, &bounds, factor);
            }
        }
        cx.notify();
    }

    fn canvas_pinch(&mut self, event: &PinchEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        self.animation = None;
        self.camera
            .zoom_at(event.position, &bounds, 1.0 + event.delta);
        cx.notify();
    }

    // ---- rendering ----

    fn render_search(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let focused = self.search_focus.is_focused(window);
        let input = div()
            .id("search-input")
            .track_focus(&self.search_focus)
            .mx_3()
            .mt_3()
            .px_3()
            .h(px(34.0))
            .flex()
            .items_center()
            .rounded_md()
            .border_1()
            .bg(theme::crust())
            .border_color(if focused {
                theme::lavender()
            } else {
                theme::surface0()
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus_search(false, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(if self.query.is_empty() {
                div().flex().items_center().child(caret(focused)).child(
                    div()
                        .text_color(theme::overlay0())
                        .child("Search propositions"),
                )
            } else {
                let text = div().child(SharedString::from(self.query.clone()));
                let text = if self.replace_query && focused {
                    text.bg(theme::alpha(theme::lavender(), 0.3)).rounded_sm()
                } else {
                    text
                };
                div()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(text)
                    .child(caret(focused))
            });

        let summary = if self.query.trim().is_empty() {
            format!("{} propositions", self.graph.nodes.len())
        } else {
            format!(
                "{} matches in {:.1} ms",
                self.hits.len(),
                self.last_query.as_secs_f64() * 1000.0
            )
        };

        let hits = self.hits.clone();
        let graph = self.graph.clone();
        let cursor = self.cursor;
        let list = uniform_list(
            "hits",
            hits.len(),
            cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let hit = &hits[ix];
                        let node = &graph.nodes[hit.node];
                        let name = StyledText::new(SharedString::from(node.name.clone()))
                            .with_highlights(hit.name_ranges.iter().map(|r| {
                                (
                                    r.clone(),
                                    HighlightStyle {
                                        color: Some(theme::peach().into()),
                                        font_weight: Some(FontWeight::BOLD),
                                        ..Default::default()
                                    },
                                )
                            }));
                        div()
                            .id(ix)
                            .h(px(ROW_HEIGHT))
                            .px_3()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .cursor_pointer()
                            .when(ix == cursor, |d| {
                                d.bg(theme::surface0())
                                    .border_l_2()
                                    .border_color(theme::lavender())
                            })
                            .hover(|s| s.bg(theme::alpha(theme::surface0(), 0.6)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                                this.open_hit(ix, cx);
                            }))
                            .child(div().text_sm().truncate().child(name))
                            .child(
                                div()
                                    .text_xs()
                                    .truncate()
                                    .text_color(theme::overlay1())
                                    .child(SharedString::from(node.statement.clone())),
                            )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();

        div()
            .w(px(SEARCH_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::mantle())
            .border_r_1()
            .border_color(theme::surface0())
            .child(input)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(theme::overlay0())
                    .child(summary),
            )
            .child(list)
    }

    fn render_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some(anim) = &self.animation {
            let t = (anim.start.elapsed().as_secs_f32() / CAMERA_ANIMATION.as_secs_f32()).min(1.0);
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
        let camera = self.camera;
        let hovered = self.hovered;
        let bounds_cell = self.canvas_bounds.clone();
        let painter = canvas(
            move |bounds, _window, _cx| bounds_cell.set(Some(bounds)),
            move |bounds, (), window, cx| {
                graph_view::paint(bounds, &graph, camera, &highlight, hovered, window, cx);
            },
        )
        .size_full();

        let toolbar = div()
            .absolute()
            .top_2()
            .right_2()
            .flex()
            .gap_1()
            .child(
                tool_button("back", "< Back", !self.back.is_empty())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_back(cx))),
            )
            .child(
                tool_button("forward", "Forward >", !self.forward.is_empty())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.go_forward(cx))),
            )
            .child(
                tool_button("center", "Center", self.selected.is_some()).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.frame_selection();
                        cx.notify();
                    },
                )),
            )
            .child(
                tool_button("fit", "Fit", true)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.fit_all(cx))),
            );

        let mut container = div()
            .id("canvas")
            .flex_1()
            .h_full()
            .min_w_0()
            .relative()
            .overflow_hidden()
            .bg(theme::base())
            .cursor(if self.drag.as_ref().is_some_and(|d| d.moved) {
                gpui::CursorStyle::ClosedHand
            } else if self.hovered.is_some() {
                gpui::CursorStyle::PointingHand
            } else {
                gpui::CursorStyle::Arrow
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::canvas_mouse_down))
            .on_mouse_move(cx.listener(Self::canvas_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::canvas_mouse_up))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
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
            .child(toolbar);

        if self.graph.nodes.is_empty() {
            container = container.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme::overlay1())
                    .child("The graph is empty."),
            );
        }
        div().flex_1().h_full().min_w_0().flex().child(container)
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let panel = div()
            .id("detail")
            .w(px(DETAIL_WIDTH))
            .h_full()
            .flex_none()
            .overflow_y_scroll()
            .track_scroll(&self.detail_scroll)
            .bg(theme::mantle())
            .border_l_1()
            .border_color(theme::surface0())
            .p_4()
            .flex()
            .flex_col()
            .gap_4();

        let Some(sel) = self.selected else {
            return panel.child(help_text());
        };
        let graph = &self.graph;
        let node = &graph.nodes[sel];

        let mut content: Vec<AnyElement> = Vec::new();
        let mut link_id = 0usize;
        let mut next_link = || {
            link_id += 1;
            ("link", link_id)
        };
        content.push(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::peach())
                        .child(SharedString::from(node.name.clone())),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme::text())
                        .child(SharedString::from(node.statement.clone())),
                )
                .into_any_element(),
        );

        if !node.aliases.is_empty() {
            let mut section = section("Also phrased as");
            for alias in node.aliases.iter().take(6) {
                section = section.child(
                    div()
                        .text_xs()
                        .text_color(theme::subtext0())
                        .pl_2()
                        .border_l_1()
                        .border_color(theme::surface1())
                        .child(SharedString::from(alias.clone())),
                );
            }
            if node.aliases.len() > 6 {
                section = section.child(
                    div()
                        .text_xs()
                        .text_color(theme::overlay0())
                        .child(format!("and {} more", node.aliases.len() - 6)),
                );
            }
            content.push(section.into_any_element());
        }

        let mut follows = section("Follows from");
        if node.concluded_by.is_empty() {
            follows = follows.child(muted("No recorded premises."));
        }
        let count = node.concluded_by.len();
        for (i, &c) in node.concluded_by.iter().enumerate() {
            let chain = &graph.chains[c];
            let mut card = div()
                .flex()
                .flex_col()
                .gap_0p5()
                .p_2()
                .rounded_md()
                .bg(theme::crust());
            if count > 1 {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme::overlay1())
                        .child(format!("Argument {} of {count}", i + 1)),
                );
            }
            for &p in &chain.premises {
                card = card.child(node_link(next_link(), graph, p, theme::blue(), cx));
            }
            follows = follows.child(card);
        }
        content.push(follows.into_any_element());

        let mut leads = section("Leads to");
        if node.premise_of.is_empty() {
            leads = leads.child(muted("Not used as a premise."));
        }
        for &c in &node.premise_of {
            let chain = &graph.chains[c];
            let others: Vec<&str> = chain
                .premises
                .iter()
                .filter(|&&p| p != sel)
                .map(|&p| graph.nodes[p].name.as_str())
                .collect();
            let mut card = div()
                .flex()
                .flex_col()
                .gap_0p5()
                .p_2()
                .rounded_md()
                .bg(theme::crust())
                .child(node_link(
                    next_link(),
                    graph,
                    chain.conclusion,
                    theme::green(),
                    cx,
                ));
            if !others.is_empty() {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme::overlay1())
                        .pl_4()
                        .child(format!("together with {}", others.join(", "))),
                );
            }
            leads = leads.child(card);
        }
        content.push(leads.into_any_element());

        let depth = self.trace_depth;
        let mut derivation = section("Derivation").child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .text_color(theme::overlay1())
                .child(
                    tool_button("depth-down", "-", depth > 1).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_trace_depth(depth - 1, cx),
                    )),
                )
                .child(format!("depth {depth}"))
                .child(
                    tool_button("depth-up", "+", depth < MAX_TRACE_DEPTH).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.set_trace_depth(depth + 1, cx),
                    )),
                ),
        );
        if self.tree.is_empty() {
            derivation = derivation.child(muted("Nothing to trace."));
        }
        for (i, row) in self.tree.iter().enumerate() {
            derivation = derivation.child(match *row {
                TreeRow::Argument {
                    depth,
                    index,
                    count,
                } => div()
                    .pl(px(depth as f32 * 14.0))
                    .text_xs()
                    .text_color(theme::overlay0())
                    .child(format!("argument {index} of {count}"))
                    .into_any_element(),
                TreeRow::Node {
                    node,
                    depth,
                    repeat,
                    more,
                } => {
                    let suffix = if repeat {
                        " (shown above)"
                    } else if more {
                        " ..."
                    } else {
                        ""
                    };
                    div()
                        .id(("tree", i))
                        .pl(px(depth as f32 * 14.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::surface0()))
                        .text_color(if repeat {
                            theme::overlay1()
                        } else {
                            theme::text()
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.select(node, true, true, cx)
                        }))
                        .child(dot(theme::blue()))
                        .child(format!("{}{suffix}", self.graph.nodes[node].name))
                        .into_any_element()
                }
            });
        }
        content.push(derivation.into_any_element());

        panel.children(content)
    }

    fn render_status(&self) -> Div {
        let graph = &self.graph;
        let age = graph
            .modified
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .map(format_age)
            .unwrap_or_else(|| "unknown".into());
        let mut left = format!(
            "{} propositions | {} chains | updated {age} | {}",
            graph.nodes.len(),
            graph.chains.len(),
            graph.dir.display()
        );
        if graph.unplaced > 0 {
            left.push_str(&format!(" | {} without stored position", graph.unplaced));
        }
        div()
            .h(px(28.0))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .bg(theme::crust())
            .text_xs()
            .text_color(theme::overlay1())
            .child(div().truncate().child(left))
            .child(
                div()
                    .flex_none()
                    .child("ctrl-k search | enter open | alt-left/right history | ctrl-0 fit"),
            )
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.camera_ready {
            self.camera = Camera::fit(self.graph.bounds, self.canvas_size(window));
            self.camera_ready = true;
        }
        let search = self.render_search(window, cx);
        let canvas = self.render_canvas(window, cx);
        let detail = self.render_detail(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::base())
            .text_color(theme::text())
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(search)
                    .child(canvas)
                    .child(detail),
            )
            .child(self.render_status())
    }
}

/// Builds the derivation tree below `root`, following premises up to
/// `max_depth` chain steps. Each node is expanded at most once.
fn derivation_rows(graph: &Graph, root: usize, max_depth: usize) -> Vec<TreeRow> {
    fn walk(
        graph: &Graph,
        ix: usize,
        depth: usize,
        max_depth: usize,
        seen: &mut HashSet<usize>,
        rows: &mut Vec<TreeRow>,
    ) {
        let chains = &graph.nodes[ix].concluded_by;
        for (i, &c) in chains.iter().enumerate() {
            if rows.len() >= MAX_TREE_ROWS {
                return;
            }
            if chains.len() > 1 {
                rows.push(TreeRow::Argument {
                    depth,
                    index: i + 1,
                    count: chains.len(),
                });
            }
            for &p in &graph.chains[c].premises {
                if rows.len() >= MAX_TREE_ROWS {
                    return;
                }
                let repeat = !seen.insert(p);
                let has_premises = !graph.nodes[p].concluded_by.is_empty();
                let expand = !repeat && depth + 1 < max_depth;
                rows.push(TreeRow::Node {
                    node: p,
                    depth,
                    repeat,
                    more: !repeat && !expand && has_premises,
                });
                if expand {
                    walk(graph, p, depth + 1, max_depth, seen, rows);
                }
            }
        }
    }

    let mut seen = HashSet::from([root]);
    let mut rows = Vec::new();
    walk(graph, root, 0, max_depth, &mut seen, &mut rows);
    rows
}

fn delete_word(s: &str) -> String {
    let trimmed = s.trim_end();
    match trimmed.rfind(char::is_whitespace) {
        Some(i) => trimmed[..=i].to_string(),
        None => String::new(),
    }
}

fn format_age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
    }
}

fn caret(visible: bool) -> Div {
    div()
        .w(px(1.5))
        .h(px(16.0))
        .ml(px(1.0))
        .when(visible, |d| d.bg(theme::lavender()))
}

fn dot(color: gpui::Rgba) -> Div {
    div().flex_none().size(px(7.0)).rounded_full().bg(color)
}

fn section(title: &'static str) -> Div {
    div().flex().flex_col().gap_1p5().child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::overlay1())
            .child(title.to_uppercase()),
    )
}

fn muted(text: &'static str) -> Div {
    div().text_sm().text_color(theme::overlay0()).child(text)
}

fn tool_button(id: &'static str, label: &'static str, enabled: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_0p5()
        .rounded_md()
        .text_xs()
        .bg(theme::alpha(theme::surface0(), 0.9))
        .text_color(if enabled {
            theme::text()
        } else {
            theme::overlay0()
        })
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::surface1()))
        })
        .child(label)
}

fn node_link(
    id: (&'static str, usize),
    graph: &Graph,
    node: usize,
    color: gpui::Rgba,
    cx: &mut Context<Viewer>,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_1()
        .rounded_sm()
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface0()))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.select(node, true, true, cx)))
        .child(dot(color))
        .child(SharedString::from(graph.nodes[node].name.clone()))
}

fn help_text() -> Div {
    let line = |keys: &'static str, what: &'static str| {
        div()
            .flex()
            .gap_3()
            .text_sm()
            .child(
                div()
                    .w(px(130.0))
                    .flex_none()
                    .text_color(theme::lavender())
                    .child(keys),
            )
            .child(div().text_color(theme::subtext0()).child(what))
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_color(theme::overlay1())
                .text_sm()
                .pb_2()
                .child("Select a proposition to see its chains."),
        )
        .child(line("type anywhere", "search"))
        .child(line("ctrl-k / ctrl-f", "focus search"))
        .child(line("up / down", "move through results"))
        .child(line("enter", "open result / frame selection"))
        .child(line("esc", "clear search, then leave it"))
        .child(line("alt-left / right", "back / forward"))
        .child(line("backspace", "back (outside search)"))
        .child(line("ctrl-0", "fit whole graph"))
        .child(line("drag / wheel", "pan / zoom"))
        .child(line("double-click", "select and frame"))
}
