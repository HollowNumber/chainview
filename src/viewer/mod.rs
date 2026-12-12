//! The main window: the graph canvas with its floating panels.
//!
//! The canvas fills the window. Over it float a sidebar listing the
//! propositions, grouped by the chat that produced them; a toolbar for
//! history, framing and the theme; a card describing the selected
//! proposition and the chains around it; and a status pill with the legend.
//!
//! All state lives in [`Viewer`]. This module holds that state and the input
//! handling; the [`panels`] module renders it.
//!
//! # Selection and history
//!
//! # Chats
//!
//! Every proposition was asserted by one or more chats. The sidebar groups
//! propositions under their chats' titles, and the canvas draws each chat as
//! a colored region around the propositions it introduced (see
//! [`graph_view::Regions`]). A chat's color is the same in both places.
//!
//! Selecting a proposition highlights its derivation and its direct
//! consequences on the canvas, dims everything else, and shows it in the
//! detail card. Deselecting (`esc` outside the search field, clicking empty
//! canvas, or the card's close button) turns every element back on. Each
//! selection change, deselection included, is recorded in a back/forward
//! history like a browser's.

mod panels;

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, PinchEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, ScrollHandle, SharedString, Window, point, px,
};

use crate::data::{Graph, PathStep};
use crate::export;
use crate::graph_view::{self, Camera, Highlight, Insets, Regions};
use crate::search::{Hit, SearchIndex};
use crate::state::{GraphState, State};
use crate::theme::{Theme, ThemeKind};
use crate::ui::{Fonts, GAP};

/// The id under which the pinned group's expanded state is remembered. It
/// does not clash with LearnHarness chat ids, which have no `@`.
const PINNED_ID: &str = "@pinned";

/// Smallest interface scale.
const MIN_SCALE: f32 = 0.8;
/// Largest interface scale.
const MAX_SCALE: f32 = 2.0;
/// How much one key press changes the interface scale.
const SCALE_STEP: f32 = 0.1;

/// Width of the sidebar when the viewer opens, and after double-clicking
/// its resize handle.
const SIDEBAR_WIDTH: f32 = 320.0;
/// Narrowest the sidebar can be dragged.
const SIDEBAR_MIN_WIDTH: f32 = 240.0;
/// Widest the sidebar can be dragged, before the window-size limit.
const SIDEBAR_MAX_WIDTH: f32 = 720.0;
/// Width of the detail card.
const DETAIL_WIDTH: f32 = 380.0;
/// Height of the toolbar card, which the detail card sits below.
const TOOLBAR_HEIGHT: f32 = 38.0;
/// Height reserved along the bottom edge for the status pill.
const STATUS_HEIGHT: f32 = 44.0;
/// Duration of the camera's glide to a new target.
const CAMERA_ANIMATION: Duration = Duration::from_millis(220);
/// Largest derivation depth the stepper allows.
const MAX_TRACE_DEPTH: usize = 12;
/// Rows after which the derivation tree is cut off, to keep huge
/// derivations from stalling the detail card.
const MAX_TREE_ROWS: usize = 400;
/// Distance in pixels the pointer must travel before a press becomes a drag
/// rather than a click.
const DRAG_THRESHOLD: f32 = 3.0;

/// A camera glide in progress.
struct CameraAnimation {
    from: Camera,
    to: Camera,
    start: Instant,
}

/// A mouse press on the canvas that may turn into a pan.
struct Drag {
    /// Where the press started.
    origin: Point<Pixels>,
    /// Where the pointer was at the last move event.
    last: Point<Pixels>,
    /// Whether the pointer has left the [`DRAG_THRESHOLD`] radius. Until it
    /// has, releasing the button counts as a click.
    moved: bool,
}

/// A row in the derivation tree of the selected node.
enum TreeRow {
    /// A premise, indented by `depth`.
    Node {
        /// Index of the premise.
        node: usize,
        /// Nesting level, 0 for direct premises of the selection.
        depth: usize,
        /// The node already appears earlier in the tree and is not expanded
        /// again here.
        repeat: bool,
        /// The node has premises of its own that the depth limit cut off.
        more: bool,
    },
    /// Header for one of several independent arguments for the same node.
    Argument {
        /// Nesting level of the argument's premises.
        depth: usize,
        /// 1-based position among the node's arguments.
        index: usize,
        /// Number of arguments the node has.
        count: usize,
    },
}

/// A row in the sidebar list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListRow {
    /// The heading of a group, by group index (see [`Viewer::group_nodes`]).
    Group(usize),
    /// A proposition.
    Node {
        /// Index of the node.
        node: usize,
        /// Index into [`Viewer::hits`] when the list shows search results,
        /// used to highlight the matched characters.
        hit: Option<usize>,
        /// Index of the group the row is listed under, when grouped.
        group: Option<usize>,
    },
}

/// The application's root view.
pub struct Viewer {
    graph: Rc<Graph>,
    index: SearchIndex,
    query: String,
    /// When set, the next typed character replaces the whole query.
    replace_query: bool,
    hits: Rc<Vec<Hit>>,
    /// How long the last query took, shown next to the result count.
    last_query: Duration,
    /// The sidebar's rows: search results while searching, otherwise the
    /// group headings with the propositions of every expanded group.
    rows: Rc<Vec<ListRow>>,
    /// Index into `rows` of the keyboard cursor.
    cursor: usize,
    list: ListState,
    /// Whether each group is collapsed, indexed by group.
    collapsed: Vec<bool>,
    detail_scroll: ScrollHandle,
    selected: Option<usize>,
    /// Earlier selections, most recent last. `None` records a deselection.
    back: Vec<Option<usize>>,
    /// Selections undone by going back, most recent last.
    forward: Vec<Option<usize>>,
    highlight: Rc<Highlight>,
    tree: Vec<TreeRow>,
    /// The consequence tree of the selection: what it leads to, and on.
    consequences: Vec<TreeRow>,
    trace_depth: usize,
    camera: Camera,
    /// The canvas size and insets the camera was last fitted to, while it
    /// still shows that automatic fit. The window manager may resize the
    /// window after it opens, and the sidebar changes the insets, so the fit
    /// is redone whenever either changes, until the user first moves the
    /// camera and this becomes `None`. Starts out with an impossible size so
    /// the first render fits.
    auto_fit: Option<([f32; 2], Insets)>,
    animation: Option<CameraAnimation>,
    /// The canvas's bounds as of the last paint, shared with the paint
    /// callback that records them.
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    hovered: Option<usize>,
    search_focus: FocusHandle,
    root_focus: FocusHandle,
    theme: Theme,
    fonts: Fonts,
    sidebar_open: bool,
    /// Current width of the sidebar.
    sidebar_width: f32,
    /// Whether the sidebar's resize handle is being dragged.
    resizing: bool,
    /// Whether the shortcut card is shown while nothing is selected.
    help_open: bool,
    regions: Rc<Regions>,
    /// Whether chat regions are drawn on the canvas.
    show_regions: bool,
    /// A short confirmation shown in the status pill, such as after a copy.
    flash: Option<SharedString>,
    /// Incremented for every flash, so a timer only clears its own.
    flash_id: u64,
    /// The path from the selection to a chosen target, while one is shown:
    /// the target and the steps leading to it.
    path: Option<(usize, Vec<PathStep>)>,
    /// Whether the next proposition picked becomes the path's target
    /// instead of the selection.
    picking_path: bool,
    /// What is remembered between runs, as last loaded or saved.
    state: State,
    /// Where `state` is saved, or `None` if there is nowhere to save it.
    state_path: Option<PathBuf>,
    /// Whether a failed save has been reported, so it is reported once.
    state_warned: bool,
    /// Pinned nodes, in the order they were pinned.
    pins: Vec<usize>,
    /// Interface scale, between [`MIN_SCALE`] and [`MAX_SCALE`].
    ui_scale: f32,
}

impl Viewer {
    /// Creates the view for `graph`, drawn with `fonts`.
    ///
    /// Settings and the graph's last selection and expanded chats are
    /// restored from the state file (see [`State`]). Without a saved theme,
    /// the theme follows the window's light or dark appearance. The search
    /// field starts focused, so typing immediately searches.
    pub fn new(graph: Graph, fonts: Fonts, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let state_path = State::default_path();
        let state = state_path.as_deref().map(State::load).unwrap_or_default();
        let saved = state.graph(&graph.dir);
        let theme = state
            .theme
            .unwrap_or_else(|| ThemeKind::for_appearance(window.appearance()))
            .theme();
        let trace_depth = state.trace_depth.clamp(1, MAX_TRACE_DEPTH);
        let graph = Rc::new(graph);
        let mut index = SearchIndex::new(&graph);
        let hits = Rc::new(index.query(&graph, ""));
        let search_focus = cx.focus_handle();
        window.focus(&search_focus, cx);
        let group_count = graph.chats.len() + 2;
        let regions = Rc::new(Regions::new(&graph));
        let mut viewer = Self {
            highlight: Rc::new(Highlight::compute(&graph, None, trace_depth)),
            index,
            query: String::new(),
            replace_query: false,
            hits,
            last_query: Duration::ZERO,
            rows: Rc::new(Vec::new()),
            cursor: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            // With a single group there is nothing to choose between, so it
            // starts open; with several, the headings give an overview.
            collapsed: vec![graph.chats.len() > 1; group_count],
            graph,
            detail_scroll: ScrollHandle::new(),
            selected: None,
            back: Vec::new(),
            forward: Vec::new(),
            tree: Vec::new(),
            consequences: Vec::new(),
            trace_depth,
            camera: Camera {
                center: [0.0, 0.0],
                zoom: 1.0,
            },
            auto_fit: Some(([0.0, 0.0], Insets::ZERO)),
            animation: None,
            canvas_bounds: Rc::new(Cell::new(None)),
            drag: None,
            hovered: None,
            search_focus,
            root_focus: cx.focus_handle(),
            theme,
            fonts,
            sidebar_open: state.sidebar_open,
            sidebar_width: state
                .sidebar_width
                .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH),
            resizing: false,
            help_open: true,
            regions,
            show_regions: state.show_regions,
            flash: None,
            flash_id: 0,
            path: None,
            picking_path: false,
            state,
            state_path,
            state_warned: false,
            pins: Vec::new(),
            ui_scale: 1.0,
        };
        viewer.ui_scale = viewer.state.ui_scale.clamp(MIN_SCALE, MAX_SCALE);
        if let Some(expanded) = &saved.expanded {
            for g in 0..viewer.group_count() {
                viewer.collapsed[g] = !expanded.iter().any(|id| id == viewer.group_id(g));
            }
        }
        // Pins are the shortlist; they always start in view.
        let pinned = viewer.pinned_group();
        viewer.collapsed[pinned] = false;
        viewer.pins = saved
            .pins
            .iter()
            .filter_map(|id| viewer.graph.nodes.iter().position(|n| &n.id == id))
            .collect();
        viewer.rebuild_rows();
        // Restore the selection without framing it: the first render fits
        // the whole graph, and a glide started now would be computed for a
        // window size not yet known.
        let restored = saved
            .selected
            .and_then(|id| viewer.graph.nodes.iter().position(|n| n.id == id));
        if let Some(node) = restored {
            viewer.selected = Some(node);
            viewer.refresh_selection();
            viewer.reveal_in_list(node, None);
        }
        viewer
    }

    /// Returns the id under which group `g` is remembered: its chat's id,
    /// [`GraphState::ORPHANS`], or [`PINNED_ID`].
    fn group_id(&self, g: usize) -> &str {
        if g == self.pinned_group() {
            return PINNED_ID;
        }
        self.graph
            .chats
            .get(g)
            .map_or(GraphState::ORPHANS, |c| c.id.as_str())
    }

    /// Records the current settings, selection and expanded groups, and
    /// writes them to the state file.
    ///
    /// A failed write is reported on stderr the first time only; the viewer
    /// works the same without saved state.
    fn save_state(&mut self) {
        self.state.sidebar_open = self.sidebar_open;
        self.state.sidebar_width = self.sidebar_width;
        self.state.show_regions = self.show_regions;
        self.state.trace_depth = self.trace_depth;
        self.state.ui_scale = self.ui_scale;
        let selected = self.selected.map(|n| self.graph.nodes[n].id.clone());
        let expanded: Vec<String> = (0..self.group_count())
            .filter(|&g| !self.collapsed[g])
            .map(|g| self.group_id(g).to_string())
            .collect();
        let pins = self
            .pins
            .iter()
            .map(|&n| self.graph.nodes[n].id.clone())
            .collect();
        let saved = self.state.graph_mut(&self.graph.dir);
        saved.selected = selected;
        saved.expanded = Some(expanded);
        saved.pins = pins;
        let Some(path) = &self.state_path else {
            return;
        };
        if let Err(e) = self.state.save(path)
            && !self.state_warned
        {
            eprintln!("chainview: could not save state to {}: {e}", path.display());
            self.state_warned = true;
        }
    }

    /// Returns the margins of the canvas hidden behind the floating panels,
    /// in window pixels.
    fn insets(&self) -> Insets {
        // Panel sizes are in pixels at a scale of 1 (see `ui::u`).
        let s = self.ui_scale;
        Insets {
            left: if self.sidebar_open {
                (self.sidebar_width + GAP * 2.0) * s
            } else {
                GAP * s
            },
            top: GAP * s,
            right: if self.selected.is_some() {
                (DETAIL_WIDTH + GAP * 2.0) * s
            } else {
                GAP * s
            },
            bottom: STATUS_HEIGHT * s,
        }
    }

    /// Changes the interface scale by `delta`, or resets it to 1 if `delta`
    /// is `None`.
    fn change_scale(&mut self, delta: Option<f32>, cx: &mut Context<Self>) {
        let next = match delta {
            // Rounded to whole steps so repeated presses land on round
            // percentages instead of accumulating float error.
            Some(d) => ((self.ui_scale + d) * 10.0).round() / 10.0,
            None => 1.0,
        };
        self.ui_scale = next.clamp(MIN_SCALE, MAX_SCALE);
        self.save_state();
        self.flash(format!("Text size {:.0}%", self.ui_scale * 100.0), cx);
    }

    // ---- Sidebar and search ----

    /// Returns whether the sidebar shows search results rather than groups.
    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// Returns the number of groups: one per chat, then the nodes with no
    /// chat, then the pinned nodes, counting the last two even when empty.
    fn group_count(&self) -> usize {
        self.graph.chats.len() + 2
    }

    /// Returns the index of the group of pinned nodes.
    fn pinned_group(&self) -> usize {
        self.graph.chats.len() + 1
    }

    /// Returns the nodes listed under group `g`: chat `g` for `g` below the
    /// number of chats, then the nodes with no chat, then the pins.
    fn group_nodes(&self, g: usize) -> &[usize] {
        if g == self.pinned_group() {
            return &self.pins;
        }
        match self.graph.chats.get(g) {
            Some(chat) => &chat.nodes,
            None => &self.graph.orphans,
        }
    }

    /// Returns the group a node is listed under first: its first chat, or
    /// the no-chat group.
    fn primary_group(&self, node: usize) -> usize {
        self.graph.nodes[node]
            .chats
            .first()
            .copied()
            .unwrap_or(self.graph.chats.len())
    }

    /// Recomputes the sidebar rows from the query, hits and collapsed groups.
    ///
    /// Resets the list's measurements, and clamps the cursor to the new
    /// rows. The caller decides where to scroll.
    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        if self.searching() {
            rows.extend(self.hits.iter().enumerate().map(|(i, h)| ListRow::Node {
                node: h.node,
                hit: Some(i),
                group: None,
            }));
        } else {
            // Pins come first: they are the propositions the user expects
            // to need.
            let pinned = self.pinned_group();
            let order = std::iter::once(pinned).chain(0..pinned);
            for g in order {
                let nodes = self.group_nodes(g);
                if nodes.is_empty() {
                    continue;
                }
                rows.push(ListRow::Group(g));
                if !self.collapsed[g] {
                    rows.extend(nodes.iter().map(|&node| ListRow::Node {
                        node,
                        hit: None,
                        group: Some(g),
                    }));
                }
            }
        }
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        self.list.reset(rows.len());
        self.rows = Rc::new(rows);
    }

    fn scroll_list_to_top(&mut self) {
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        self.replace_query = false;
        let start = Instant::now();
        let graph = self.graph.clone();
        self.hits = Rc::new(self.index.query(&graph, &self.query));
        self.last_query = start.elapsed();
        self.cursor = 0;
        self.rebuild_rows();
        self.scroll_list_to_top();
        if !self.searching()
            && let Some(node) = self.selected
        {
            // Back in the grouped list, pick up where the selection is.
            self.reveal_in_list(node, None);
        }
        cx.notify();
    }

    fn move_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() as isize - 1;
        self.cursor = (self.cursor as isize + delta).clamp(0, last) as usize;
        self.list.scroll_to_reveal_item(self.cursor);
        cx.notify();
    }

    /// Acts on sidebar row `ix`: toggles a group, or selects and frames a
    /// proposition.
    fn activate_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(&row) = self.rows.get(ix) else {
            return;
        };
        self.cursor = ix;
        match row {
            ListRow::Group(g) => self.set_group_collapsed(g, !self.collapsed[g], cx),
            ListRow::Node { node, .. } if self.picking_path => self.set_path_target(node, cx),
            ListRow::Node { node, .. } => self.select(Some(node), true, true, cx),
        }
    }

    /// Collapses or expands group `g`, keeping the cursor on its heading.
    fn set_group_collapsed(&mut self, g: usize, collapsed: bool, cx: &mut Context<Self>) {
        if self.searching() || self.collapsed[g] == collapsed {
            return;
        }
        self.collapsed[g] = collapsed;
        self.rebuild_rows();
        self.save_state();
        if let Some(ix) = self.rows.iter().position(|r| *r == ListRow::Group(g)) {
            self.cursor = ix;
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    /// Returns the group of the row under the cursor, if the list is grouped.
    fn cursor_group(&self) -> Option<usize> {
        match self.rows.get(self.cursor)? {
            ListRow::Group(g) => Some(*g),
            ListRow::Node { group, .. } => *group,
        }
    }

    /// Moves the list cursor to `node` and scrolls it into view.
    ///
    /// In the grouped list, the node is revealed under `group`, or under its
    /// first chat if `group` is `None`, expanding that group if needed. Does
    /// nothing if the node is not among the current search results.
    fn reveal_in_list(&mut self, node: usize, group: Option<usize>) {
        if !self.searching() {
            let g = group.unwrap_or_else(|| self.primary_group(node));
            if self.collapsed[g] {
                self.collapsed[g] = false;
                self.rebuild_rows();
            }
        }
        let found = self.rows.iter().position(|r| match *r {
            ListRow::Node {
                node: n, group: g, ..
            } => n == node && (group.is_none() || g == group),
            ListRow::Group(_) => false,
        });
        if let Some(ix) = found {
            self.cursor = ix;
            self.list.scroll_to_reveal_item(ix);
        }
    }

    /// Opens the sidebar on chat group `g` with the selection revealed in
    /// it, clearing any search.
    fn show_chat(&mut self, g: usize, cx: &mut Context<Self>) {
        self.sidebar_open = true;
        if self.searching() {
            self.query.clear();
            self.hits = Rc::new(Vec::new());
            self.rebuild_rows();
        }
        match self.selected {
            Some(node) => self.reveal_in_list(node, Some(g)),
            None => self.set_group_collapsed(g, false, cx),
        }
        cx.notify();
    }

    fn focus_search(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = true;
        window.focus(&self.search_focus, cx);
        self.replace_query = replace && !self.query.is_empty();
        cx.notify();
    }

    fn focus_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        self.replace_query = false;
        cx.notify();
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        if !self.sidebar_open && self.search_focus.is_focused(window) {
            window.focus(&self.root_focus, cx);
        }
        self.save_state();
        cx.notify();
    }

    /// Ends a drag of the sidebar's resize handle and remembers the width.
    fn end_resize(&mut self, cx: &mut Context<Self>) {
        self.resizing = false;
        self.save_state();
        cx.notify();
    }

    /// Sets the sidebar width for the resize handle at window x-coordinate
    /// `x`, keeping at least 200 pixels of canvas visible.
    fn resize_sidebar(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        // The width is kept in pixels at a scale of 1, like other panel
        // sizes, so convert from window pixels first.
        let s = self.ui_scale;
        let max = ((f32::from(window.viewport_size().width) - 200.0) / s - GAP * 2.0)
            .clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
        let width = (f32::from(x) / s - GAP).clamp(SIDEBAR_MIN_WIDTH, max);
        if width != self.sidebar_width {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    /// Shows `message` in the status pill for a moment.
    fn flash(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.flash = Some(message.into());
        self.flash_id += 1;
        let id = self.flash_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1600))
                .await;
            let _ = this.update(cx, |this, cx| {
                // A newer flash replaced this one and owns the clearing.
                if this.flash_id == id {
                    this.flash = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Copies the selected proposition to the clipboard as Markdown.
    fn copy_proposition(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected {
            let text = export::proposition(&self.graph.nodes[sel]);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.flash("Copied proposition", cx);
        }
    }

    /// Copies the selected proposition's derivation, to the current trace
    /// depth, to the clipboard as a Markdown outline.
    fn copy_derivation(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected {
            let text = export::derivation(&self.graph, sel, self.trace_depth);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.flash("Copied derivation", cx);
        }
    }

    /// Pins the selection if it is not pinned, and unpins it if it is.
    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let Some(sel) = self.selected else {
            return;
        };
        let message = if let Some(i) = self.pins.iter().position(|&p| p == sel) {
            self.pins.remove(i);
            "Unpinned"
        } else {
            self.pins.push(sel);
            "Pinned"
        };
        if !self.searching() {
            self.rebuild_rows();
        }
        self.save_state();
        self.flash(message, cx);
    }

    /// Copies the selected proposition's consequence tree, to the current
    /// depth, to the clipboard as a Markdown outline.
    fn copy_consequences(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected {
            let text = export::consequences(&self.graph, sel, self.trace_depth);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.flash("Copied consequences", cx);
        }
    }

    fn toggle_regions(&mut self, cx: &mut Context<Self>) {
        self.show_regions = !self.show_regions;
        self.save_state();
        cx.notify();
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme = self.theme.kind.toggled().theme();
        // Remembered only once chosen, so until then the theme keeps
        // following the system appearance.
        self.state.theme = Some(self.theme.kind);
        self.save_state();
        cx.notify();
    }

    // ---- Selection and navigation ----

    /// Selects `node`, or deselects if it is `None`.
    ///
    /// With `record`, the previous selection is pushed onto the back history
    /// and the forward history is cleared. With `center`, the camera glides
    /// to frame the new selection.
    fn select(&mut self, node: Option<usize>, record: bool, center: bool, cx: &mut Context<Self>) {
        if node == self.selected {
            if center {
                self.frame_selection();
                cx.notify();
            }
            return;
        }
        if record {
            self.back.push(self.selected);
            self.forward.clear();
        }
        self.selected = node;
        self.path = None;
        self.picking_path = false;
        self.save_state();
        self.refresh_selection();
        self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
        if let Some(node) = node {
            self.reveal_in_list(node, None);
            if center {
                self.frame_selection();
            }
        }
        cx.notify();
    }

    /// Deselects, turning every node and chain back on.
    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.select(None, true, false, cx);
    }

    /// Recomputes the highlight and the derivation and consequence trees
    /// for the selection.
    fn refresh_selection(&mut self) {
        self.highlight = Rc::new(match (&self.path, self.selected) {
            (Some((_, steps)), Some(sel)) => Highlight::path(&self.graph, sel, steps),
            _ => Highlight::compute(&self.graph, self.selected, self.trace_depth),
        });
        (self.tree, self.consequences) = match self.selected {
            Some(node) => (
                derivation_rows(&self.graph, node, self.trace_depth),
                consequence_rows(&self.graph, node, self.trace_depth),
            ),
            None => (Vec::new(), Vec::new()),
        };
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.back.pop() {
            self.forward.push(self.selected);
            self.select(target, false, true, cx);
        }
    }

    /// Returns the propositions one step from the selection, in the order
    /// the detail card lists them: the premises of each argument for it,
    /// then the conclusions it supports. Each appears once, at its first
    /// position. The first nine are what the number keys jump to.
    fn jump_targets(&self) -> Vec<usize> {
        let Some(sel) = self.selected else {
            return Vec::new();
        };
        let node = &self.graph.nodes[sel];
        let premises = node
            .concluded_by
            .iter()
            .flat_map(|&c| self.graph.chains[c].premises.iter().copied());
        let conclusions = node
            .premise_of
            .iter()
            .map(|&c| self.graph.chains[c].conclusion);
        let mut out = Vec::new();
        for n in premises.chain(conclusions) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    /// Selects and frames the `n`th (1-based) entry of
    /// [`Viewer::jump_targets`], if there is one.
    fn jump(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(&node) = self.jump_targets().get(n.wrapping_sub(1)) {
            self.select(Some(node), true, true, cx);
        }
    }

    /// Starts picking the target of a path from the selection: the next
    /// proposition chosen in the sidebar or on the canvas becomes the
    /// target. Does nothing without a selection.
    fn start_path_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        self.picking_path = true;
        self.focus_search(true, window, cx);
    }

    fn cancel_path_pick(&mut self, cx: &mut Context<Self>) {
        self.picking_path = false;
        cx.notify();
    }

    /// Finds and shows the path from the selection to `target`, framing it,
    /// or reports that there is none.
    fn set_path_target(&mut self, target: usize, cx: &mut Context<Self>) {
        self.picking_path = false;
        self.replace_query = true;
        let Some(sel) = self.selected else {
            return;
        };
        if target == sel {
            cx.notify();
            return;
        }
        match self.graph.shortest_path(sel, target) {
            Some(steps) => {
                self.path = Some((target, steps));
                self.refresh_selection();
                self.frame_path();
                cx.notify();
            }
            None => {
                let name = self.graph.nodes[target].name.clone();
                self.flash(format!("No chain of reasoning connects to {name}"), cx);
            }
        }
    }

    /// Hides the path, returning to the selection's own highlight.
    fn clear_path(&mut self, cx: &mut Context<Self>) {
        self.path = None;
        self.refresh_selection();
        cx.notify();
    }

    /// Glides the camera to frame the selection and the whole path.
    fn frame_path(&mut self) {
        let (Some(sel), Some((_, steps))) = (self.selected, &self.path) else {
            return;
        };
        let mut min = self.graph.nodes[sel].pos;
        let mut max = min;
        for step in steps {
            let p = self.graph.nodes[step.node].pos;
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        let target = Camera::fit((min, max), self.last_canvas_size(), self.insets());
        self.animate_to(target);
    }

    /// Copies the shown path to the clipboard as a Markdown list.
    fn copy_path(&mut self, cx: &mut Context<Self>) {
        if let (Some(sel), Some((_, steps))) = (self.selected, &self.path) {
            let text = export::path(&self.graph, sel, steps);
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.flash("Copied path", cx);
        }
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.forward.pop() {
            self.back.push(self.selected);
            self.select(target, false, true, cx);
        }
    }

    fn set_trace_depth(&mut self, depth: usize, cx: &mut Context<Self>) {
        self.trace_depth = depth.clamp(1, MAX_TRACE_DEPTH);
        self.refresh_selection();
        self.save_state();
        cx.notify();
    }

    // ---- Camera ----

    fn animate_to(&mut self, target: Camera) {
        self.auto_fit = None;
        self.animation = Some(CameraAnimation {
            from: self.camera,
            to: target,
            start: Instant::now(),
        });
    }

    /// Glides the camera to frame the selected node together with its
    /// direct premises and the conclusions it directly supports.
    ///
    /// The camera never zooms out past the current zoom to fit distant
    /// neighbors, unless the current zoom is above 1.5; zooming far out to
    /// frame one long edge would lose the reader's place.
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
        let insets = self.insets();
        let target = if count == 0 {
            Camera::centered_at(graph.nodes[sel].pos, self.camera.zoom, insets)
        } else {
            let fitted = Camera::fit((min, max), size, insets);
            let zoom = fitted.zoom.min(self.camera.zoom.max(1.5));
            Camera::centered_at(
                [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
                zoom,
                insets,
            )
        };
        self.animate_to(target);
    }

    /// Returns the canvas size as of the last paint, or a guess before the
    /// first one.
    fn last_canvas_size(&self) -> [f32; 2] {
        self.canvas_bounds
            .get()
            .map(|b| [f32::from(b.size.width), f32::from(b.size.height)])
            .unwrap_or([800.0, 600.0])
    }

    /// Glides the camera to frame every node of chat `chat`.
    fn frame_chat(&mut self, chat: usize, cx: &mut Context<Self>) {
        let nodes = &self.graph.chats[chat].nodes;
        let Some(&first) = nodes.first() else {
            return;
        };
        let mut min = self.graph.nodes[first].pos;
        let mut max = min;
        for &ix in nodes {
            let p = self.graph.nodes[ix].pos;
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        let target = Camera::fit((min, max), self.last_canvas_size(), self.insets());
        self.animate_to(target);
        cx.notify();
    }

    fn fit_all(&mut self, cx: &mut Context<Self>) {
        let target = Camera::fit(self.graph.bounds, self.last_canvas_size(), self.insets());
        self.animate_to(target);
        cx.notify();
    }

    // ---- Input ----

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = ks.modifiers;
        let key = ks.key.as_str();
        let ctrl = m.control || m.platform;

        let handled = if ctrl && !m.alt && matches!(key, "k" | "f" | "l") {
            self.focus_search(true, window, cx);
            true
        } else if ctrl && key == "b" {
            self.toggle_sidebar(window, cx);
            true
        } else if ctrl && key == "t" {
            self.toggle_theme(cx);
            true
        } else if ctrl && key == "r" {
            if self.picking_path {
                self.cancel_path_pick(cx);
            } else {
                self.start_path_pick(window, cx);
            }
            true
        } else if ctrl && matches!(key, "c" | "C") && self.selected.is_some() {
            if m.shift {
                self.copy_derivation(cx);
            } else {
                self.copy_proposition(cx);
            }
            true
        } else if let Some(n) = digit(key).filter(|_| m.alt && !ctrl) {
            // Alt-digits work from the search field too, where plain digits
            // are typed into the query.
            self.jump(n, cx);
            true
        } else if ctrl && m.shift && matches!(key, "=" | "+") {
            self.change_scale(Some(SCALE_STEP), cx);
            true
        } else if ctrl && m.shift && matches!(key, "-" | "_") {
            self.change_scale(Some(-SCALE_STEP), cx);
            true
        } else if ctrl && m.shift && matches!(key, "0" | ")") {
            self.change_scale(None, cx);
            true
        } else if ctrl && key == "d" {
            self.toggle_pin(cx);
            true
        } else if ctrl && key == "g" {
            self.toggle_regions(cx);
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

    /// Handles a key press while the search field has focus. Returns whether
    /// the key was used.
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
                if !self.query.is_empty() {
                    self.set_query(String::new(), cx);
                } else if self.picking_path {
                    self.cancel_path_pick(cx);
                } else {
                    self.focus_canvas(window, cx);
                }
            }
            "enter" => {
                let was_searching = self.searching();
                self.activate_row(self.cursor, cx);
                // After opening a result, typing starts a fresh search
                // instead of extending the one that found it.
                self.replace_query = was_searching;
            }
            "tab" => self.focus_canvas(window, cx),
            "up" => self.move_cursor(-1, cx),
            "down" => self.move_cursor(1, cx),
            "pageup" => self.move_cursor(-10, cx),
            "pagedown" => self.move_cursor(10, cx),
            "left" => {
                if let Some(g) = self.cursor_group() {
                    self.set_group_collapsed(g, true, cx);
                }
            }
            "right" => {
                if let Some(&ListRow::Group(g)) = self.rows.get(self.cursor) {
                    self.set_group_collapsed(g, false, cx);
                }
            }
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

    /// Handles a key press while the canvas has focus. Returns whether the
    /// key was used.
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
            "escape" => {
                if self.picking_path {
                    self.cancel_path_pick(cx);
                } else if self.path.is_some() {
                    self.clear_path(cx);
                } else {
                    self.clear_selection(cx);
                }
            }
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
            key if !ctrl && digit(key).is_some() => {
                self.jump(digit(key).expect("checked by the guard"), cx);
            }
            _ if ks.key_char.as_deref() == Some("?") => {
                self.help_open = !self.help_open;
                cx.notify();
            }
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
                // Typing on the canvas starts a search, as in the sidebar.
                self.sidebar_open = true;
                window.focus(&self.search_focus, cx);
                self.set_query(text.to_string(), cx);
            }
        }
        true
    }

    fn pan(&mut self, dx: f32, dy: f32, cx: &mut Context<Self>) {
        self.animation = None;
        self.auto_fit = None;
        self.camera.pan(dx, dy);
        cx.notify();
    }

    fn zoom_center(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(bounds) = self.canvas_bounds.get() {
            self.animation = None;
            self.auto_fit = None;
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
            && !self.picking_path
            && let Some(bounds) = self.canvas_bounds.get()
            && let Some(node) =
                graph_view::hit_test(&self.graph, &self.camera, &bounds, event.position)
        {
            self.select(Some(node), true, true, cx);
        }
        cx.notify();
    }

    /// Updates the hovered node as the pointer moves over the canvas.
    ///
    /// Panning is handled by [`Viewer::drag_move`] instead, which keeps
    /// receiving moves while the pointer is over a panel.
    fn canvas_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.drag.is_some() {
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

    /// Pans the camera for a pointer move during a press on the canvas.
    fn drag_move(
        &mut self,
        position: Point<Pixels>,
        pressed: Option<MouseButton>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        if pressed != Some(MouseButton::Left) {
            // The release happened outside the window, so no up event came.
            self.drag = None;
            cx.notify();
            return;
        }
        let dx = f32::from(position.x - drag.last.x);
        let dy = f32::from(position.y - drag.last.y);
        if !drag.moved {
            let tx = f32::from(position.x - drag.origin.x);
            let ty = f32::from(position.y - drag.origin.y);
            drag.moved = tx * tx + ty * ty > DRAG_THRESHOLD * DRAG_THRESHOLD;
        }
        drag.last = position;
        if drag.moved {
            self.auto_fit = None;
            self.camera.pan(dx, dy);
            cx.notify();
        }
    }

    /// Ends a press on the canvas. A press that never became a drag is a
    /// click: on a node it selects the node, and on empty canvas it
    /// deselects.
    fn drag_end(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved
            && let Some(bounds) = self.canvas_bounds.get()
        {
            match graph_view::hit_test(&self.graph, &self.camera, &bounds, position) {
                Some(node) if self.picking_path => self.set_path_target(node, cx),
                Some(node) => self.select(Some(node), true, false, cx),
                None if self.picking_path => self.cancel_path_pick(cx),
                None => self.clear_selection(cx),
            }
        }
        cx.notify();
    }

    fn canvas_scroll(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(bounds) = self.canvas_bounds.get() else {
            return;
        };
        self.animation = None;
        self.auto_fit = None;
        match event.delta {
            // Touchpads report pixel deltas, and two-finger scrolling there
            // means panning. Mouse wheels report lines and zoom instead, as
            // does any scroll with ctrl held (which is also how pinches
            // arrive on some platforms).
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
        self.auto_fit = None;
        self.camera
            .zoom_at(event.position, &bounds, 1.0 + event.delta);
        cx.notify();
    }
}

/// Builds the derivation tree of `root`, following premises back for at most
/// `max_depth` chain steps.
///
/// Each node is expanded at most once; later occurrences are listed with
/// `repeat` set. The tree is cut off after [`MAX_TREE_ROWS`] rows.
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

/// Builds the consequence tree of `root`: the conclusions of the chains it
/// is a premise of, then theirs, for at most `max_depth` chain steps.
///
/// The mirror of [`derivation_rows`]: each node is expanded at most once,
/// later occurrences are listed with `repeat` set, and the tree is cut off
/// after [`MAX_TREE_ROWS`] rows. Every chain leads to a single conclusion,
/// so there are no argument headings.
fn consequence_rows(graph: &Graph, root: usize, max_depth: usize) -> Vec<TreeRow> {
    fn walk(
        graph: &Graph,
        ix: usize,
        depth: usize,
        max_depth: usize,
        seen: &mut HashSet<usize>,
        rows: &mut Vec<TreeRow>,
    ) {
        for &c in &graph.nodes[ix].premise_of {
            if rows.len() >= MAX_TREE_ROWS {
                return;
            }
            let next = graph.chains[c].conclusion;
            let repeat = !seen.insert(next);
            let has_more = !graph.nodes[next].premise_of.is_empty();
            let expand = !repeat && depth + 1 < max_depth;
            rows.push(TreeRow::Node {
                node: next,
                depth,
                repeat,
                more: !repeat && !expand && has_more,
            });
            if expand {
                walk(graph, next, depth + 1, max_depth, seen, rows);
            }
        }
    }

    let mut seen = HashSet::from([root]);
    let mut rows = Vec::new();
    walk(graph, root, 0, max_depth, &mut seen, &mut rows);
    rows
}

/// Returns the number keyed by `key` if it is one of `1` to `9`.
fn digit(key: &str) -> Option<usize> {
    match key.as_bytes() {
        [d @ b'1'..=b'9'] => Some(usize::from(d - b'0')),
        _ => None,
    }
}

/// Returns `s` with its last word removed, keeping the whitespace before it,
/// as `ctrl-w` does in a terminal.
fn delete_word(s: &str) -> String {
    let trimmed = s.trim_end();
    match trimmed.rfind(char::is_whitespace) {
        Some(i) => trimmed[..=i].to_string(),
        None => String::new(),
    }
}

/// Formats how long ago something happened, given the elapsed time `d`.
fn format_age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => format!("{} days ago", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digit_accepts_one_to_nine() {
        assert_eq!(digit("1"), Some(1));
        assert_eq!(digit("9"), Some(9));
        assert_eq!(digit("0"), None);
        assert_eq!(digit("12"), None);
        assert_eq!(digit("a"), None);
    }

    #[test]
    fn delete_word_keeps_preceding_space() {
        assert_eq!(delete_word("page table"), "page ");
        assert_eq!(delete_word("page table  "), "page ");
        assert_eq!(delete_word("page"), "");
        assert_eq!(delete_word(""), "");
    }

    #[test]
    fn format_age_picks_unit() {
        assert_eq!(format_age(Duration::from_secs(5)), "just now");
        assert_eq!(format_age(Duration::from_secs(150)), "2 min ago");
        assert_eq!(format_age(Duration::from_secs(7200)), "2 h ago");
        assert_eq!(format_age(Duration::from_secs(3 * 86_400)), "3 days ago");
    }
}
