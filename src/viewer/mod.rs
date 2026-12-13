//! The main window: the graph canvas with its floating panels.
//!
//! The canvas fills the window. Over it float a sidebar listing the
//! propositions, grouped by the chat that produced them; a toolbar for
//! history, framing and the theme; a card describing the selected
//! proposition and the chains around it; and a status pill with the legend.
//!
//! All state lives in [`Viewer`]. This module holds that state and the input
//! handling; the `panels` module renders it.
//!
//! # Selection and history
//!
//! Selecting a proposition highlights its derivation and its direct
//! consequences on the canvas, dims everything else, and shows it in the
//! detail card. Deselecting (`esc` outside the search field, clicking empty
//! canvas, or the card's close button) turns every element back on. Each
//! selection change, deselection included, is recorded in a back/forward
//! history like a browser's.
//!
//! # Chats
//!
//! Every proposition was asserted by one or more chats. The sidebar groups
//! propositions under their chats' titles, and the canvas draws each chat as
//! a colored region around the propositions it introduced (see
//! [`graph_view::Regions`]). A chat's color is the same in both places.

mod chains;
mod compare;
mod panels;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, ClipboardItem, Context, FocusHandle, KeyDownEvent, ListAlignment, ListOffset,
    ListState, MouseButton, MouseDownEvent, MouseMoveEvent, PinchEvent, Pixels, Point, ScrollDelta,
    ScrollEvent, ScrollHandle, SharedString, Window, point, px,
};

use crate::data::{self, Graph, GraphFingerprint, PathStep};
use crate::export::{self, Format};
use crate::graph_view::{self, Camera, Highlight, Insets, Regions, Role};
use crate::search::{Hit, SearchIndex};
use crate::state::{GraphState, State, ViewMode};
use crate::theme::{Theme, ThemeKind};
use crate::ui::{Fonts, GAP};

// Does not clash with LearnHarness chat ids, which have no `@`.
const PINNED_ID: &str = "@pinned";

const MIN_SCALE: f32 = 0.8;
const MAX_SCALE: f32 = 2.0;
const SCALE_STEP: f32 = 0.1;

const SIDEBAR_WIDTH: f32 = 320.0;
const SIDEBAR_MIN_WIDTH: f32 = 240.0;
const SIDEBAR_MAX_WIDTH: f32 = 720.0;
const DETAIL_WIDTH: f32 = 380.0;
const DETAIL_MIN_WIDTH: f32 = 300.0;
const DETAIL_MAX_WIDTH: f32 = 720.0;
const TOOLBAR_HEIGHT: f32 = 38.0;
const STATUS_HEIGHT: f32 = 44.0;
const CAMERA_ANIMATION: Duration = Duration::from_millis(220);
const LIVE_POLL_INTERVAL: Duration = Duration::from_millis(1500);
const MAX_TRACE_DEPTH: usize = 12;
// Cap tree rows so deep derivations do not stall the detail card.
const MAX_TREE_ROWS: usize = 400;
const DRAG_THRESHOLD: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResizeTarget {
    Sidebar,
    Detail,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DetailTab {
    #[default]
    Direct,
    Derivation,
    Consequences,
}

impl DetailTab {
    fn next(self) -> Self {
        match self {
            Self::Direct => Self::Derivation,
            Self::Derivation => Self::Consequences,
            Self::Consequences => Self::Direct,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Direct => Self::Consequences,
            Self::Derivation => Self::Direct,
            Self::Consequences => Self::Derivation,
        }
    }
}

struct ActivePath {
    target: usize,
    steps: Vec<PathStep>,
    // `Some(true)` = `from -> to`, `Some(false)` = `to -> from`, `None` = undirected.
    causal_forward: Option<bool>,
    has_causal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContextMenuTarget {
    Node(usize),
    Chat(usize),
    Canvas,
}

pub(super) struct ContextMenu {
    pub(super) position: Point<Pixels>,
    pub(super) target: ContextMenuTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChainRow {
    Chat { chat: Option<usize>, count: usize },
    Chain { chain: usize, expanded: bool },
}

struct CameraAnimation {
    from: Camera,
    to: Camera,
    start: Instant,
}

struct Drag {
    button: MouseButton,
    origin: Point<Pixels>,
    last: Point<Pixels>,
    // Releases stay clicks until the pointer leaves the drag threshold radius.
    moved: bool,
}

enum TreeRow {
    Node {
        node: usize,
        depth: usize,
        repeat: bool,
        more: bool,
    },
    Argument {
        depth: usize,
        index: usize,
        count: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListRow {
    Group(usize),
    Node {
        node: usize,
        hit: Option<usize>,
        group: Option<usize>,
    },
}

/// The application's root view.
pub struct Viewer {
    graph: Rc<Graph>,
    index: SearchIndex,
    fingerprint: GraphFingerprint,
    reloading: bool,
    query: String,
    // Byte index in `query` where typing/pasting inserts; always on a char boundary.
    query_cursor: usize,
    // When set, the next typed character replaces the whole query.
    replace_query: bool,
    hits: Vec<Hit>,
    hit_by_node: HashMap<usize, usize>,
    query_chats: Vec<String>,
    query_pinned_only: bool,
    scoped_chats: Vec<usize>,
    scoped_pinned: bool,
    last_query: Duration,
    rows: Vec<ListRow>,
    cursor: usize,
    list: ListState,
    collapsed: Vec<bool>,
    chain_rows: Vec<ChainRow>,
    chains_total: usize,
    chain_cursor: usize,
    chain_list: ListState,
    chain_chats_collapsed: Vec<bool>,
    expanded_chains: HashSet<usize>,
    chains_only_selected: bool,
    chains_detailed: bool,
    view_mode: ViewMode,
    detail_scroll: ScrollHandle,
    detail_width: f32,
    detail_tab: DetailTab,
    selected: Option<usize>,
    back: Vec<Option<usize>>,
    forward: Vec<Option<usize>>,
    highlight: Rc<Highlight>,
    tree: Vec<TreeRow>,
    consequences: Vec<TreeRow>,
    trace_depth: usize,
    camera: Camera,
    // Tracks the last auto-fitted (viewport, insets) until the user moves the camera.
    auto_fit: Option<([f32; 2], Insets)>,
    animation: Option<CameraAnimation>,
    canvas_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    drag: Option<Drag>,
    hovered: Option<usize>,
    search_focus: FocusHandle,
    root_focus: FocusHandle,
    theme: Theme,
    fonts: Fonts,
    sidebar_open: bool,
    sidebar_width: f32,
    resizing: Option<ResizeTarget>,
    context_menu: Option<ContextMenu>,
    help_open: bool,
    regions: Rc<Regions>,
    show_regions: bool,
    focus_mode: bool,
    plain_copy: bool,
    flash: Option<SharedString>,
    // Monotonic token so a timer only clears the flash that scheduled it.
    flash_id: u64,
    path: Option<ActivePath>,
    picking_path: bool,
    state: State,
    state_path: Option<PathBuf>,
    state_warned: bool,
    pins: Vec<usize>,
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
        let ui_scale = state.ui_scale.clamp(MIN_SCALE, MAX_SCALE);
        let fingerprint = data::fingerprint(&graph.dir);
        let graph = Rc::new(graph);
        let index = SearchIndex::new(&graph);
        let search_focus = cx.focus_handle();
        window.focus(&search_focus, cx);
        let group_count = graph.chats.len() + 2;
        let chain_chat_count = graph.chats.len() + 1;
        let regions = Rc::new(Regions::new(&graph));
        let mut viewer = Self {
            highlight: Rc::new(Highlight::compute(&graph, None, trace_depth)),
            index,
            fingerprint,
            reloading: false,
            query: String::new(),
            query_cursor: 0,
            replace_query: false,
            hits: Vec::new(),
            hit_by_node: HashMap::new(),
            query_chats: Vec::new(),
            query_pinned_only: false,
            scoped_chats: Vec::new(),
            scoped_pinned: false,
            last_query: Duration::ZERO,
            rows: Vec::new(),
            cursor: 0,
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            // Start expanded only when there is a single chat.
            collapsed: vec![graph.chats.len() > 1; group_count],
            chain_rows: Vec::new(),
            chains_total: 0,
            chain_cursor: 0,
            chain_list: ListState::new(0, ListAlignment::Top, px(400.0)),
            // Start with only one chat expanded when there are several so Chains view is scannable.
            chain_chats_collapsed: vec![graph.chats.len() > 1; chain_chat_count],
            expanded_chains: HashSet::new(),
            chains_only_selected: false,
            chains_detailed: false,
            view_mode: state.view_mode,
            graph,
            detail_scroll: ScrollHandle::new(),
            detail_width: state.detail_width.clamp(DETAIL_MIN_WIDTH, DETAIL_MAX_WIDTH),
            detail_tab: DetailTab::Direct,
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
            resizing: None,
            context_menu: None,
            help_open: false,
            regions,
            show_regions: state.show_regions,
            focus_mode: state.focus_mode,
            plain_copy: state.plain_copy,
            flash: None,
            flash_id: 0,
            path: None,
            picking_path: false,
            state,
            state_path,
            state_warned: false,
            pins: Vec::new(),
            ui_scale,
        };
        if let Some(expanded) = &saved.expanded {
            for g in 0..viewer.group_count() {
                viewer.collapsed[g] = !expanded.iter().any(|id| id == viewer.group_id(g));
            }
        }
        let pinned = viewer.pinned_group();
        viewer.collapsed[pinned] = false;
        viewer.pins = saved
            .pins
            .iter()
            .filter_map(|id| viewer.graph.nodes.iter().position(|n| &n.id == id))
            .collect();
        viewer.rebuild_rows();
        // Restore without framing: the first render fits the whole graph using the real viewport.
        let restored = saved
            .selected
            .and_then(|id| viewer.graph.nodes.iter().position(|n| n.id == id));
        if let Some(node) = restored {
            viewer.selected = Some(node);
            viewer.refresh_selection();
            viewer.reveal_in_list(node, None);
            let open_chat = viewer.graph.nodes[node]
                .chats
                .first()
                .copied()
                .unwrap_or(viewer.graph.chats.len());
            viewer.chain_chats_collapsed[open_chat] = false;
        } else if !viewer.chain_chats_collapsed.is_empty() {
            viewer.chain_chats_collapsed[0] = false;
        }
        viewer.rebuild_chain_rows();
        viewer.start_live_watch(cx);
        viewer
    }

    fn start_live_watch(&self, cx: &mut Context<Self>) {
        let dir = self.graph.dir.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIVE_POLL_INTERVAL).await;
                let probe_dir = dir.clone();
                let fp = cx
                    .background_executor()
                    .spawn(async move { data::fingerprint(&probe_dir) })
                    .await;
                let alive = this.update(cx, |this, cx| {
                    if !this.reloading && fp != this.fingerprint {
                        this.reload_graph(false, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn reload_graph(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.reloading {
            return;
        }
        self.reloading = true;
        let dir = self.graph.dir.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let fp = data::fingerprint(&dir);
                    let graph = Graph::load(&dir)?;
                    let index = SearchIndex::new(&graph);
                    let regions = Regions::new(&graph);
                    anyhow::Ok((graph, index, regions, fp))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.reloading = false;
                match loaded {
                    Ok((graph, index, regions, fp)) => {
                        this.apply_reload(graph, index, regions, fp, manual, cx);
                    }
                    Err(e) if manual => {
                        this.flash(format!("Reload failed: {e}"), cx);
                    }
                    Err(_) => {}
                }
            });
        })
        .detach();
    }

    fn apply_reload(
        &mut self,
        new_graph: Graph,
        new_index: SearchIndex,
        new_regions: Regions,
        fp: GraphFingerprint,
        manual: bool,
        cx: &mut Context<Self>,
    ) {
        let old = self.graph.clone();
        let dn = new_graph.nodes.len() as isize - old.nodes.len() as isize;
        let dc = new_graph.chains.len() as isize - old.chains.len() as isize;

        let new_node_by_id: HashMap<&str, usize> = new_graph
            .nodes
            .iter()
            .enumerate()
            .map(|(ix, n)| (n.id.as_str(), ix))
            .collect();
        let remap_node =
            |ix: usize| -> Option<usize> { new_node_by_id.get(old.nodes[ix].id.as_str()).copied() };

        let selected = self.selected.and_then(remap_node);
        let pins: Vec<usize> = self.pins.iter().copied().filter_map(remap_node).collect();
        let back: Vec<Option<usize>> = self
            .back
            .iter()
            .filter_map(|opt| match opt {
                Some(ix) => remap_node(*ix).map(Some),
                None => Some(None),
            })
            .collect();
        let forward: Vec<Option<usize>> = self
            .forward
            .iter()
            .filter_map(|opt| match opt {
                Some(ix) => remap_node(*ix).map(Some),
                None => Some(None),
            })
            .collect();
        let path_target = self
            .path
            .as_ref()
            .and_then(|p| remap_node(p.target).map(|t| (t, p.causal_forward.is_some())));
        let scoped_chat_ids: HashSet<String> = self
            .scoped_chats
            .iter()
            .map(|&c| old.chats[c].id.clone())
            .collect();

        let expanded_ids: HashSet<String> = (0..self.group_count())
            .filter(|&g| !self.collapsed[g])
            .map(|g| self.group_id(g).to_string())
            .collect();
        let collapsed_chain_chat_ids: HashSet<String> = (0..old.chats.len())
            .filter(|&c| self.chain_chats_collapsed[c])
            .map(|c| old.chats[c].id.clone())
            .collect();
        let expanded_chain_ids: HashSet<String> = self
            .expanded_chains
            .iter()
            .map(|&ci| old.chains[ci].id.clone())
            .collect();

        let new_group_count = new_graph.chats.len() + 2;
        let mut collapsed = vec![new_graph.chats.len() > 1; new_group_count];
        for (c, chat) in new_graph.chats.iter().enumerate() {
            collapsed[c] = !expanded_ids.contains(&chat.id);
        }
        collapsed[new_graph.chats.len()] = !expanded_ids.contains(GraphState::ORPHANS);
        collapsed[new_graph.chats.len() + 1] = false;

        let mut chain_chats_collapsed = vec![false; new_graph.chats.len() + 1];
        for (c, chat) in new_graph.chats.iter().enumerate() {
            chain_chats_collapsed[c] = collapsed_chain_chat_ids.contains(&chat.id);
        }
        let expanded_chains: HashSet<usize> = new_graph
            .chains
            .iter()
            .enumerate()
            .filter(|(_, ch)| expanded_chain_ids.contains(&ch.id))
            .map(|(ci, _)| ci)
            .collect();

        let scoped_chats: Vec<usize> = new_graph
            .chats
            .iter()
            .enumerate()
            .filter(|(_, ch)| scoped_chat_ids.contains(&ch.id))
            .map(|(c, _)| c)
            .collect();

        self.graph = Rc::new(new_graph);
        self.index = new_index;
        self.regions = Rc::new(new_regions);
        self.fingerprint = fp;
        self.selected = selected;
        self.pins = pins;
        self.scoped_chats = scoped_chats;
        self.back = back;
        self.forward = forward;
        self.collapsed = collapsed;
        self.chain_chats_collapsed = chain_chats_collapsed;
        self.expanded_chains = expanded_chains;
        self.hovered = None;
        self.context_menu = None;
        self.path = path_target.and_then(|(target, want_causal)| {
            let sel = self.selected?;
            self.compute_path(sel, target, want_causal)
        });

        self.run_search();
        self.refresh_selection();
        self.rebuild_rows();
        self.rebuild_chain_rows();

        let message = if dn != 0 || dc != 0 {
            let fmt_delta = |d: isize, unit: &str| {
                if d > 0 {
                    format!("+{d} {unit}")
                } else {
                    format!("{d} {unit}")
                }
            };
            match (dn != 0, dc != 0) {
                (true, true) => format!(
                    "Live update: {}, {}",
                    fmt_delta(dn, "props"),
                    fmt_delta(dc, "chains")
                ),
                (true, false) => format!("Live update: {}", fmt_delta(dn, "propositions")),
                (false, true) => format!("Live update: {}", fmt_delta(dc, "chains")),
                (false, false) => unreachable!(),
            }
        } else if manual {
            "Reloaded graph".to_string()
        } else {
            "Graph updated".to_string()
        };
        self.flash(message, cx);
    }

    fn group_id(&self, g: usize) -> &str {
        if g == self.pinned_group() {
            return PINNED_ID;
        }
        self.graph
            .chats
            .get(g)
            .map_or(GraphState::ORPHANS, |c| c.id.as_str())
    }

    fn save_state(&mut self) {
        self.state.sidebar_open = self.sidebar_open;
        self.state.sidebar_width = self.sidebar_width;
        self.state.detail_width = self.detail_width;
        self.state.show_regions = self.show_regions;
        self.state.focus_mode = self.focus_mode;
        self.state.plain_copy = self.plain_copy;
        self.state.view_mode = self.view_mode;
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

    fn insets(&self) -> Insets {
        // Panel sizes are in pixels at scale 1 (see `ui::u`).
        let s = self.ui_scale;
        Insets {
            left: if self.sidebar_open {
                (self.sidebar_width + GAP * 2.0) * s
            } else {
                GAP * s
            },
            top: GAP * s,
            right: if self.selected.is_some() {
                (self.detail_width + GAP * 2.0) * s
            } else {
                GAP * s
            },
            bottom: STATUS_HEIGHT * s,
        }
    }

    fn change_scale(&mut self, delta: Option<f32>, cx: &mut Context<Self>) {
        let next = match delta {
            // Round to 0.1 steps to prevent float drift on repeated presses.
            Some(d) => ((self.ui_scale + d) * 10.0).round() / 10.0,
            None => 1.0,
        };
        self.ui_scale = next.clamp(MIN_SCALE, MAX_SCALE);
        self.save_state();
        self.flash(format!("Text size {:.0}%", self.ui_scale * 100.0), cx);
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty() || !self.scoped_chats.is_empty() || self.scoped_pinned
    }

    // Chats, then orphans, then pinned (counting the last two even when empty).
    fn group_count(&self) -> usize {
        self.graph.chats.len() + 2
    }

    fn pinned_group(&self) -> usize {
        self.graph.chats.len() + 1
    }

    fn group_nodes(&self, g: usize) -> &[usize] {
        if g == self.pinned_group() {
            return &self.pins;
        }
        match self.graph.chats.get(g) {
            Some(chat) => &chat.nodes,
            None => &self.graph.orphans,
        }
    }

    fn primary_group(&self, node: usize) -> usize {
        self.graph.nodes[node]
            .chats
            .first()
            .copied()
            .unwrap_or(self.graph.chats.len())
    }

    fn rebuild_rows(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.clear();
        if self.searching() {
            rows.extend(self.hits.iter().enumerate().map(|(i, h)| ListRow::Node {
                node: h.node,
                hit: Some(i),
                group: None,
            }));
        } else {
            let pinned = self.pinned_group();
            for g in std::iter::once(pinned).chain(0..pinned) {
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
        self.rows = rows;
    }

    fn scroll_list_to_top(&mut self) {
        self.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.0),
        });
    }

    fn run_search(&mut self) {
        self.hit_by_node.clear();
        if self.searching() {
            let start = Instant::now();
            self.hits = self.index.query_filtered(
                &self.graph,
                &self.query,
                &self.pins,
                &self.scoped_chats,
                self.scoped_pinned,
            );
            self.last_query = start.elapsed();
            for (i, h) in self.hits.iter().enumerate() {
                self.hit_by_node.insert(h.node, i);
            }
            let parsed = crate::search::parse_query(&self.query);
            self.query_chats = parsed.chats;
            self.query_pinned_only = parsed.pinned_only;
        } else {
            self.hits.clear();
            self.query_chats.clear();
            self.query_pinned_only = false;
            self.last_query = Duration::ZERO;
        }
    }

    fn set_query(&mut self, query: String, cursor: Option<usize>, cx: &mut Context<Self>) {
        self.query = query;
        self.query_cursor = cursor
            .map(|c| clamp_char_boundary(&self.query, c))
            .unwrap_or(self.query.len());
        self.replace_query = false;
        self.refresh_search(cx);
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.run_search();
        self.cursor = 0;
        self.refresh_selection();
        self.rebuild_rows();
        self.rebuild_chain_rows();
        self.scroll_list_to_top();
        if !self.searching()
            && let Some(node) = self.selected
        {
            self.reveal_in_list(node, None);
        }
        cx.notify();
    }

    fn filter_chat(&mut self, chat: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.scoped_chats.iter().position(|&c| c == chat) {
            self.scoped_chats.remove(i);
        } else {
            self.scoped_chats.push(chat);
        }
        self.sidebar_open = true;
        window.focus(&self.search_focus, cx);
        self.refresh_search(cx);
    }

    fn remove_chat_filter(&mut self, chat: usize, cx: &mut Context<Self>) {
        if let Some(i) = self.scoped_chats.iter().position(|&c| c == chat) {
            self.scoped_chats.remove(i);
            self.refresh_search(cx);
        }
    }

    fn toggle_pinned_filter(&mut self, cx: &mut Context<Self>) {
        self.scoped_pinned = !self.scoped_pinned;
        self.refresh_search(cx);
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.scoped_chats.clear();
        self.scoped_pinned = false;
        self.refresh_search(cx);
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

    fn show_chat(&mut self, g: usize, cx: &mut Context<Self>) {
        self.sidebar_open = true;
        if self.searching() {
            self.query.clear();
            self.query_cursor = 0;
            self.scoped_chats.clear();
            self.scoped_pinned = false;
            self.run_search();
            self.refresh_selection();
            self.rebuild_rows();
            self.rebuild_chain_rows();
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
        self.query_cursor = self.query.len();
        self.replace_query = replace && !self.query.is_empty();
        cx.notify();
    }

    fn focus_canvas(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        self.replace_query = false;
        cx.notify();
    }

    fn set_all_groups_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.searching() {
            return;
        }
        let pinned = self.pinned_group();
        self.collapsed[..pinned].fill(collapsed);
        self.rebuild_rows();
        self.save_state();
        cx.notify();
    }

    pub(super) fn open_context_menu(
        &mut self,
        position: Point<Pixels>,
        target: ContextMenuTarget,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu { position, target });
        cx.notify();
    }

    fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    fn show_chains_around(&mut self, node: usize, cx: &mut Context<Self>) {
        self.chains_only_selected = true;
        self.view_mode = ViewMode::Chains;
        self.save_state();
        self.select(Some(node), true, false, cx);
        self.rebuild_chain_rows();
        cx.notify();
    }

    fn copy_statement(&mut self, node: usize, cx: &mut Context<Self>) {
        let text = self.graph.nodes[node].statement.clone();
        self.write_copied(text, "statement", cx);
    }

    fn copy_node_derivation(&mut self, node: usize, cx: &mut Context<Self>) {
        if !self.graph.nodes[node].concluded_by.is_empty() {
            let text =
                export::derivation_fmt(&self.graph, node, self.trace_depth, self.copy_format());
            self.write_copied(text, "derivation", cx);
        }
    }

    fn copy_node_consequences(&mut self, node: usize, cx: &mut Context<Self>) {
        if !self.graph.nodes[node].premise_of.is_empty() {
            let text =
                export::consequences_fmt(&self.graph, node, self.trace_depth, self.copy_format());
            self.write_copied(text, "consequences", cx);
        }
    }

    fn toggle_pin_node(&mut self, node: usize, cx: &mut Context<Self>) {
        if self.pins.contains(&node) {
            self.unpin_node(node, cx);
        } else {
            self.pins.push(node);
            if self.query_pinned_only || self.scoped_pinned {
                self.refresh_search(cx);
            } else if !self.searching() {
                self.rebuild_rows();
            }
            self.save_state();
            self.flash("Pinned", cx);
        }
    }

    fn start_path_from(&mut self, node: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select(Some(node), true, false, cx);
        self.start_path_pick(window, cx);
    }

    fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        } else if self.help_open {
            self.help_open = false;
            cx.notify();
        } else if self.picking_path {
            self.cancel_path_pick(cx);
        } else if !self.query.is_empty() {
            self.set_query(String::new(), Some(0), cx);
        } else if !self.scoped_chats.is_empty() || self.scoped_pinned {
            self.clear_filters(cx);
        } else if self.path.is_some() {
            self.clear_path(cx);
            if self.search_focus.is_focused(window) {
                self.focus_canvas(window, cx);
            }
        } else if self.selected.is_some() {
            self.clear_selection(cx);
            if self.search_focus.is_focused(window) {
                self.focus_canvas(window, cx);
            }
        } else if self.search_focus.is_focused(window) {
            self.focus_canvas(window, cx);
        }
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        if !self.sidebar_open && self.search_focus.is_focused(window) {
            window.focus(&self.root_focus, cx);
        }
        self.save_state();
        cx.notify();
    }

    fn end_resize(&mut self, cx: &mut Context<Self>) {
        self.resizing = None;
        self.save_state();
        cx.notify();
    }

    fn resize_panel(&mut self, x: Pixels, window: &Window, cx: &mut Context<Self>) {
        let Some(target) = self.resizing else {
            return;
        };
        let s = self.ui_scale;
        let vw = f32::from(window.viewport_size().width);
        match target {
            ResizeTarget::Sidebar => {
                let max =
                    ((vw - 200.0) / s - GAP * 2.0).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH);
                let width = (f32::from(x) / s - GAP).clamp(SIDEBAR_MIN_WIDTH, max);
                if width != self.sidebar_width {
                    self.sidebar_width = width;
                    cx.notify();
                }
            }
            ResizeTarget::Detail => {
                let max = ((vw - 200.0) / s - GAP * 2.0).clamp(DETAIL_MIN_WIDTH, DETAIL_MAX_WIDTH);
                let width = ((vw - f32::from(x)) / s - GAP).clamp(DETAIL_MIN_WIDTH, max);
                if width != self.detail_width {
                    self.detail_width = width;
                    cx.notify();
                }
            }
        }
    }

    fn copy_format(&self) -> Format {
        if self.plain_copy {
            Format::Plain
        } else {
            Format::Markdown
        }
    }

    fn write_copied(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if self.plain_copy {
            self.flash(format!("Copied {what} (plain)"), cx);
        } else {
            self.flash(format!("Copied {what}"), cx);
        }
    }

    fn toggle_plain_copy(&mut self, cx: &mut Context<Self>) {
        self.plain_copy = !self.plain_copy;
        self.save_state();
        self.flash(
            if self.plain_copy {
                "Copy format: plain text"
            } else {
                "Copy format: Markdown"
            },
            cx,
        );
    }

    fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        self.focus_mode = !self.focus_mode;
        self.save_state();
        self.flash(
            if self.focus_mode {
                "Focus mode: hiding unrelated"
            } else {
                "Focus mode: off"
            },
            cx,
        );
    }

    fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        if self.view_mode == mode {
            return;
        }
        self.view_mode = mode;
        self.save_state();
        if mode == ViewMode::Chains {
            self.rebuild_chain_rows();
        }
        cx.notify();
    }

    fn toggle_view_mode(&mut self, cx: &mut Context<Self>) {
        let next = match self.view_mode {
            ViewMode::Canvas => ViewMode::Chains,
            ViewMode::Chains | ViewMode::Compare => ViewMode::Canvas,
        };
        self.set_view_mode(next, cx);
    }

    fn toggle_compare_mode(&mut self, cx: &mut Context<Self>) {
        let next = if self.view_mode == ViewMode::Compare {
            ViewMode::Canvas
        } else {
            ViewMode::Compare
        };
        self.set_view_mode(next, cx);
    }

    fn scroll_detail(&mut self, dy: f32, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        let cur = self.detail_scroll.offset();
        let max_y = f32::from(self.detail_scroll.max_offset().y).max(0.0);
        let next_y = (f32::from(cur.y) + dy).clamp(-max_y, 0.0);
        self.detail_scroll.set_offset(point(cur.x, px(next_y)));
        cx.notify();
    }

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

    fn copy_proposition(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected {
            self.copy_node(sel, cx);
        }
    }

    pub(super) fn copy_node(&mut self, node: usize, cx: &mut Context<Self>) {
        let text = export::proposition_fmt(&self.graph.nodes[node], self.copy_format());
        self.write_copied(text, "proposition", cx);
    }

    fn copy_derivation(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected
            && !self.tree.is_empty()
        {
            let text =
                export::derivation_fmt(&self.graph, sel, self.trace_depth, self.copy_format());
            self.write_copied(text, "derivation", cx);
        }
    }

    fn copy_all_pins(&mut self, cx: &mut Context<Self>) {
        if self.pins.is_empty() {
            return;
        }
        let text = export::propositions(&self.graph, &self.pins, self.copy_format());
        let label = format!("{} pinned", self.pins.len());
        self.write_copied(text, &label, cx);
    }

    pub(super) fn copy_chain(&mut self, chain: usize, cx: &mut Context<Self>) {
        let text = export::chain(&self.graph, chain, self.copy_format());
        self.write_copied(text, "chain", cx);
    }

    fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected {
            self.toggle_pin_node(sel, cx);
        }
    }

    pub(super) fn unpin_node(&mut self, node: usize, cx: &mut Context<Self>) {
        if let Some(i) = self.pins.iter().position(|&p| p == node) {
            self.pins.remove(i);
            if self.query_pinned_only || self.scoped_pinned {
                self.refresh_search(cx);
            } else if !self.searching() {
                self.rebuild_rows();
            }
            self.save_state();
            self.flash("Unpinned", cx);
        }
    }

    pub(super) fn clear_pins(&mut self, cx: &mut Context<Self>) {
        if self.pins.is_empty() {
            return;
        }
        self.pins.clear();
        if self.query_pinned_only || self.scoped_pinned {
            self.refresh_search(cx);
        } else if !self.searching() {
            self.rebuild_rows();
        }
        self.save_state();
        self.flash("Cleared pins", cx);
    }

    fn jump_pin(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(&node) = self.pins.get(n.wrapping_sub(1)) {
            self.select(Some(node), true, true, cx);
        }
    }

    fn copy_consequences(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected
            && !self.consequences.is_empty()
        {
            let text =
                export::consequences_fmt(&self.graph, sel, self.trace_depth, self.copy_format());
            self.write_copied(text, "consequences", cx);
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
        if (self.detail_tab == DetailTab::Derivation && self.tree.is_empty())
            || (self.detail_tab == DetailTab::Consequences && self.consequences.is_empty())
        {
            self.detail_tab = DetailTab::Direct;
        }
        if self.chains_only_selected {
            self.rebuild_chain_rows();
        }
        self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
        if let Some(node) = node {
            self.reveal_in_list(node, None);
            if center && self.view_mode == ViewMode::Canvas {
                self.frame_selection();
            }
        }
        cx.notify();
    }

    fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.select(None, true, false, cx);
    }

    fn refresh_selection(&mut self) {
        self.highlight = Rc::new(match (&self.path, self.selected) {
            (Some(active), Some(sel)) => Highlight::path(&self.graph, sel, &active.steps),
            (_, Some(_)) => Highlight::compute(&self.graph, self.selected, self.trace_depth),
            (_, None) if self.searching() => {
                let matched: Vec<usize> = self.hits.iter().map(|h| h.node).collect();
                Highlight::search(&self.graph, &matched)
            }
            (_, None) => Highlight::compute(&self.graph, None, self.trace_depth),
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

    // First nine distinct 1-step neighbors in detail-card order, bound to keys 1-9.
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
        let mut out = Vec::with_capacity(9);
        for n in premises.chain(conclusions) {
            if !out.contains(&n) {
                out.push(n);
                if out.len() == 9 {
                    break;
                }
            }
        }
        out
    }

    fn jump(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some(&node) = self.jump_targets().get(n.wrapping_sub(1)) {
            self.select(Some(node), true, true, cx);
        }
    }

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

    fn jump_back_to(&mut self, back_ix: usize, cx: &mut Context<Self>) {
        if back_ix >= self.back.len() {
            return;
        }
        let target = self.back[back_ix];
        self.forward.push(self.selected);
        for entry in self.back.drain(back_ix + 1..).rev() {
            self.forward.push(entry);
        }
        self.back.pop();
        self.select(target, false, true, cx);
    }

    fn compute_path(&self, sel: usize, target: usize, prefer_causal: bool) -> Option<ActivePath> {
        let causal = self.graph.shortest_causal_path(sel, target);
        let has_causal = causal.is_some();
        if prefer_causal && let Some((steps, forward)) = causal {
            return Some(ActivePath {
                target,
                steps,
                causal_forward: Some(forward),
                has_causal: true,
            });
        }
        let steps = self.graph.shortest_path(sel, target)?;
        let causal_forward = if steps.iter().all(|s| s.supports) {
            Some(true)
        } else if steps.iter().all(|s| !s.supports) {
            Some(false)
        } else {
            None
        };
        Some(ActivePath {
            target,
            steps,
            causal_forward,
            has_causal,
        })
    }

    pub(super) fn set_path_target(&mut self, target: usize, cx: &mut Context<Self>) {
        self.picking_path = false;
        self.replace_query = true;
        let Some(sel) = self.selected else {
            return;
        };
        if target == sel {
            cx.notify();
            return;
        }
        match self.compute_path(sel, target, true) {
            Some(active) => {
                self.path = Some(active);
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

    fn toggle_path_mode(&mut self, cx: &mut Context<Self>) {
        let (Some(sel), Some(active)) = (self.selected, &self.path) else {
            return;
        };
        let next_causal = active.causal_forward.is_none();
        if let Some(updated) = self.compute_path(sel, active.target, next_causal) {
            self.path = Some(updated);
            self.refresh_selection();
            self.frame_path();
            cx.notify();
        }
    }

    fn clear_path(&mut self, cx: &mut Context<Self>) {
        self.path = None;
        self.refresh_selection();
        cx.notify();
    }

    fn frame_path(&mut self) {
        let (Some(sel), Some(active)) = (self.selected, &self.path) else {
            return;
        };
        let bounds = bounds_of(
            std::iter::once(self.graph.nodes[sel].pos)
                .chain(active.steps.iter().map(|s| self.graph.nodes[s.node].pos)),
        )
        .expect("sel is always included");
        let target = Camera::fit(bounds, self.last_canvas_size(), self.insets());
        self.animate_to(target);
    }

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        if let (Some(sel), Some(active)) = (self.selected, &self.path) {
            let text = export::path_fmt(&self.graph, sel, &active.steps, self.copy_format());
            self.write_copied(text, "path", cx);
        }
    }

    fn frame_highlighted(&mut self, cx: &mut Context<Self>) {
        let Some(bounds) = bounds_of(
            self.highlight
                .nodes
                .iter()
                .enumerate()
                .filter(|&(_, &r)| r != Role::None)
                .map(|(ix, _)| self.graph.nodes[ix].pos),
        ) else {
            return;
        };
        let target = Camera::fit(bounds, self.last_canvas_size(), self.insets());
        self.animate_to(target);
        cx.notify();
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

    fn animate_to(&mut self, target: Camera) {
        self.auto_fit = None;
        self.animation = Some(CameraAnimation {
            from: self.camera,
            to: target,
            start: Instant::now(),
        });
    }

    // Frames the selection and its 1-step neighbors without zooming out past
    // the current zoom (capped at 1.5) so one long edge does not lose context.
    fn frame_selection(&mut self) {
        let Some(sel) = self.selected else {
            return;
        };
        let graph = &self.graph;
        let mut count = 0usize;
        let bounds = bounds_of(std::iter::once(graph.nodes[sel].pos).chain(
            graph.neighbors(sel).map(|n| {
                count += 1;
                graph.nodes[n].pos
            }),
        ))
        .expect("sel is always included");
        let size = self.last_canvas_size();
        let insets = self.insets();
        let target = if count == 0 {
            Camera::centered_at(graph.nodes[sel].pos, self.camera.zoom, insets)
        } else {
            let (min, max) = bounds;
            let fitted = Camera::fit(bounds, size, insets);
            let zoom = fitted.zoom.min(self.camera.zoom.max(1.5));
            Camera::centered_at(
                [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
                zoom,
                insets,
            )
        };
        self.animate_to(target);
    }

    fn last_canvas_size(&self) -> [f32; 2] {
        self.canvas_bounds
            .get()
            .map(|b| [f32::from(b.size.width), f32::from(b.size.height)])
            .unwrap_or([800.0, 600.0])
    }

    fn frame_chat(&mut self, chat: usize, cx: &mut Context<Self>) {
        let Some(bounds) = bounds_of(
            self.graph.chats[chat]
                .nodes
                .iter()
                .map(|&ix| self.graph.nodes[ix].pos),
        ) else {
            return;
        };
        let target = Camera::fit(bounds, self.last_canvas_size(), self.insets());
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

        let handled = if key == "escape" {
            self.handle_escape(window, cx);
            true
        } else if key == "f5" {
            self.reload_graph(true, cx);
            true
        } else if ctrl && !m.alt && matches!(key, "k" | "f" | "l") {
            self.focus_search(true, window, cx);
            true
        } else if ctrl && key == "b" {
            self.toggle_sidebar(window, cx);
            true
        } else if ctrl && key == "t" {
            self.toggle_theme(cx);
            true
        } else if ctrl && m.shift && matches!(key, "m" | "M") {
            self.toggle_plain_copy(cx);
            true
        } else if ctrl && key == "m" {
            self.toggle_view_mode(cx);
            true
        } else if ctrl && key == "e" {
            self.toggle_compare_mode(cx);
            true
        } else if ctrl && key == "v" {
            self.paste_into_search(window, cx);
            true
        } else if ctrl && key == "h" {
            self.toggle_focus_mode(cx);
            true
        } else if ctrl && key == "r" {
            if self.picking_path {
                self.cancel_path_pick(cx);
            } else {
                self.start_path_pick(window, cx);
            }
            true
        } else if ctrl && matches!(key, "c" | "C") {
            if self.search_focus.is_focused(window) && self.replace_query && !self.query.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(self.query.clone()));
                self.flash("Copied query", cx);
                true
            } else if self.selected.is_some() {
                if m.shift {
                    self.copy_derivation(cx);
                } else {
                    self.copy_proposition(cx);
                }
                true
            } else {
                false
            }
        } else if let Some(n) = digit(key).filter(|_| ctrl && !m.alt && !m.shift) {
            self.jump_pin(n, cx);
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

    fn paste_into_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(raw) = item.text() else {
            return;
        };
        let cleaned: String = raw
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            return;
        }
        if self.search_focus.is_focused(window) {
            self.insert_query_text(&cleaned, cx);
        } else {
            self.sidebar_open = true;
            window.focus(&self.search_focus, cx);
            self.set_query(cleaned, None, cx);
        }
    }

    fn insert_query_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let (mut next, pos) = if self.replace_query {
            (String::new(), 0)
        } else {
            (
                self.query.clone(),
                clamp_char_boundary(&self.query, self.query_cursor),
            )
        };
        next.insert_str(pos, text);
        self.set_query(next, Some(pos + text.len()), cx);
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
            "home" => {
                self.replace_query = false;
                self.query_cursor = 0;
                cx.notify();
            }
            "end" => {
                self.replace_query = false;
                self.query_cursor = self.query.len();
                cx.notify();
            }
            "left" => {
                if !self.query.is_empty() {
                    if self.replace_query {
                        self.replace_query = false;
                        self.query_cursor = 0;
                    } else {
                        self.query_cursor = prev_char_boundary(&self.query, self.query_cursor);
                    }
                    cx.notify();
                } else if let Some(g) = self.cursor_group() {
                    self.set_group_collapsed(g, true, cx);
                }
            }
            "right" => {
                if !self.query.is_empty() {
                    if self.replace_query {
                        self.replace_query = false;
                        self.query_cursor = self.query.len();
                    } else {
                        self.query_cursor = next_char_boundary(&self.query, self.query_cursor);
                    }
                    cx.notify();
                } else if let Some(&ListRow::Group(g)) = self.rows.get(self.cursor) {
                    self.set_group_collapsed(g, false, cx);
                }
            }
            "p" if ctrl => self.move_cursor(-1, cx),
            "n" if ctrl => self.move_cursor(1, cx),
            "a" if ctrl => {
                self.replace_query = !self.query.is_empty();
                self.query_cursor = self.query.len();
                cx.notify();
            }
            "u" if ctrl => self.set_query(String::new(), Some(0), cx),
            "delete" => {
                if self.replace_query {
                    self.set_query(String::new(), Some(0), cx);
                } else if self.query_cursor < self.query.len() {
                    let cur = clamp_char_boundary(&self.query, self.query_cursor);
                    let end = next_char_boundary(&self.query, cur);
                    let mut next = self.query.clone();
                    next.replace_range(cur..end, "");
                    self.set_query(next, Some(cur), cx);
                }
            }
            "backspace" => {
                if self.replace_query {
                    self.set_query(String::new(), Some(0), cx);
                } else if self.query_cursor > 0 {
                    let cur = clamp_char_boundary(&self.query, self.query_cursor);
                    if ctrl {
                        let kept = delete_word(&self.query[..cur]);
                        let mut next = kept.clone();
                        next.push_str(&self.query[cur..]);
                        self.set_query(next, Some(kept.len()), cx);
                    } else {
                        let prev = prev_char_boundary(&self.query, cur);
                        let mut next = self.query.clone();
                        next.replace_range(prev..cur, "");
                        self.set_query(next, Some(prev), cx);
                    }
                }
            }
            "w" if ctrl => {
                let cur = clamp_char_boundary(&self.query, self.query_cursor);
                let kept = delete_word(&self.query[..cur]);
                let mut next = kept.clone();
                next.push_str(&self.query[cur..]);
                self.set_query(next, Some(kept.len()), cx);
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
                self.insert_query_text(text, cx);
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
        let chains_mode = self.view_mode == ViewMode::Chains;
        match ks.key.as_str() {
            "tab" | "/" => self.focus_search(true, window, cx),
            "enter" => {
                if chains_mode {
                    self.activate_chain_row(self.chain_cursor, cx);
                } else if m.shift {
                    self.frame_highlighted(cx);
                } else {
                    self.frame_selection();
                    cx.notify();
                }
            }
            "space" if chains_mode => self.toggle_chain_cursor(cx),
            "backspace" => self.go_back(cx),
            "left" => {
                if chains_mode {
                    self.collapse_chain_cursor(cx);
                } else {
                    self.pan(step, 0.0, cx);
                }
            }
            "right" => {
                if chains_mode {
                    self.expand_chain_cursor(cx);
                } else {
                    self.pan(-step, 0.0, cx);
                }
            }
            "up" => {
                if chains_mode {
                    self.move_chain_cursor(-1, cx);
                } else {
                    self.pan(0.0, step, cx);
                }
            }
            "down" => {
                if chains_mode {
                    self.move_chain_cursor(1, cx);
                } else {
                    self.pan(0.0, -step, cx);
                }
            }
            "pageup" => {
                if chains_mode {
                    self.move_chain_cursor(-8, cx);
                } else {
                    self.scroll_detail(180.0, cx);
                }
            }
            "pagedown" => {
                if chains_mode {
                    self.move_chain_cursor(8, cx);
                } else {
                    self.scroll_detail(-180.0, cx);
                }
            }
            "j" if !ctrl && !m.alt && self.selected.is_some() => {
                self.scroll_detail(-90.0, cx);
            }
            "k" if !ctrl && !m.alt && self.selected.is_some() => {
                self.scroll_detail(90.0, cx);
            }
            "[" if !ctrl && !m.alt && self.selected.is_some() => {
                self.detail_tab = self.detail_tab.prev();
                self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }
            "]" if !ctrl && !m.alt && self.selected.is_some() => {
                self.detail_tab = self.detail_tab.next();
                self.detail_scroll.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }
            "=" | "+" if ctrl => self.zoom_center(1.25, cx),
            "-" if ctrl => self.zoom_center(0.8, cx),
            key if !ctrl && let Some(n) = digit(key) => {
                self.jump(n, cx);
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
                self.set_query(text.to_string(), None, cx);
            }
        }
        true
    }

    fn hit_test(&self, bounds: &Bounds<Pixels>, pos: Point<Pixels>) -> Option<usize> {
        let hide_unrelated = self.focus_mode && self.highlight.dimming;
        graph_view::hit_test_matching(&self.graph, &self.camera, bounds, pos, |ix| {
            !hide_unrelated || self.highlight.nodes[ix] != Role::None
        })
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
        self.context_menu = None;
        window.focus(&self.root_focus, cx);
        self.animation = None;
        if event.modifiers.alt
            && event.button == MouseButton::Left
            && let Some(bounds) = self.canvas_bounds.get()
            && let Some(node) = self.hit_test(&bounds, event.position)
        {
            self.toggle_pin_node(node, cx);
            return;
        }
        self.drag = Some(Drag {
            button: event.button,
            origin: event.position,
            last: event.position,
            moved: false,
        });
        if event.button == MouseButton::Left
            && event.click_count == 2
            && !self.picking_path
            && let Some(bounds) = self.canvas_bounds.get()
        {
            if let Some(node) = self.hit_test(&bounds, event.position) {
                self.select(Some(node), true, true, cx);
            } else if self.show_regions {
                let world = self.camera.to_world(event.position, &bounds);
                if let Some(chat) = self.regions.hit_test(world) {
                    self.frame_chat(chat, cx);
                }
            }
        }
        cx.notify();
    }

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
        let hovered = self.hit_test(&bounds, event.position);
        if hovered != self.hovered {
            self.hovered = hovered;
            cx.notify();
        }
    }

    fn drag_move(
        &mut self,
        position: Point<Pixels>,
        pressed: Option<MouseButton>,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        if pressed != Some(drag.button) {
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

    fn drag_end(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        if !drag.moved
            && let Some(bounds) = self.canvas_bounds.get()
        {
            match (drag.button, self.hit_test(&bounds, position)) {
                (MouseButton::Middle, Some(node)) => self.toggle_pin_node(node, cx),
                (MouseButton::Middle, None) => {}
                (_, Some(node)) if self.picking_path => self.set_path_target(node, cx),
                (_, Some(node)) => self.select(Some(node), true, false, cx),
                (_, None) if self.picking_path => self.cancel_path_pick(cx),
                (_, None) => self.clear_selection(cx),
            }
        }
        cx.notify();
    }

    fn canvas_right_click(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self
            .canvas_bounds
            .get()
            .and_then(|b| self.hit_test(&b, event.position))
            .map_or(ContextMenuTarget::Canvas, ContextMenuTarget::Node);
        self.open_context_menu(event.position, target, cx);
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

fn bounds_of(points: impl IntoIterator<Item = [f32; 2]>) -> Option<([f32; 2], [f32; 2])> {
    let mut iter = points.into_iter();
    let first = iter.next()?;
    let (mut min, mut max) = (first, first);
    for p in iter {
        min[0] = min[0].min(p[0]);
        min[1] = min[1].min(p[1]);
        max[0] = max[0].max(p[0]);
        max[1] = max[1].max(p[1]);
    }
    Some((min, max))
}

fn clamp_char_boundary(s: &str, mut ix: usize) -> usize {
    ix = ix.min(s.len());
    while ix > 0 && !s.is_char_boundary(ix) {
        ix -= 1;
    }
    ix
}

fn prev_char_boundary(s: &str, ix: usize) -> usize {
    let mut i = clamp_char_boundary(s, ix);
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, ix: usize) -> usize {
    let mut i = clamp_char_boundary(s, ix);
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn digit(key: &str) -> Option<usize> {
    match key.as_bytes() {
        [d @ b'1'..=b'9'] => Some(usize::from(d - b'0')),
        _ => None,
    }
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

    #[test]
    fn cursor_navigation_respects_utf8_boundaries() {
        let s = "a\u{e6}b";
        assert_eq!(next_char_boundary(s, 0), 1);
        assert_eq!(next_char_boundary(s, 1), 3);
        assert_eq!(next_char_boundary(s, 3), 4);
        assert_eq!(prev_char_boundary(s, 4), 3);
        assert_eq!(prev_char_boundary(s, 3), 1);
        assert_eq!(prev_char_boundary(s, 1), 0);
        assert_eq!(clamp_char_boundary(s, 2), 1);
    }
}
