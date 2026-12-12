//! Camera math, highlighting and painting for the graph canvas.

use std::collections::VecDeque;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, FillOptions, FillRule, Hsla, PathBuilder, PathStyle,
    Pixels, Point, TextAlign, TextRun, Window, point, px, quad, size,
};

use crate::data::Graph;
use crate::theme;

pub const MIN_ZOOM: f32 = 0.002;
pub const MAX_ZOOM: f32 = 40.0;

/// Maps world coordinates to canvas coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// World point shown at the center of the canvas.
    pub center: [f32; 2],
    /// Screen pixels per world unit.
    pub zoom: f32,
}

impl Camera {
    /// Returns a camera that shows all of `bounds` inside a viewport of
    /// `viewport` pixels, leaving a margin.
    pub fn fit(bounds: ([f32; 2], [f32; 2]), viewport: [f32; 2]) -> Self {
        let (min, max) = bounds;
        let w = (max[0] - min[0]).max(1.0);
        let h = (max[1] - min[1]).max(1.0);
        let margin = 60.0;
        let zx = (viewport[0] - margin * 2.0).max(50.0) / w;
        let zy = (viewport[1] - margin * 2.0).max(50.0) / h;
        Self {
            center: [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
            zoom: zx.min(zy).clamp(MIN_ZOOM, MAX_ZOOM),
        }
    }

    pub fn to_screen(self, p: [f32; 2], canvas: &Bounds<Pixels>) -> [f32; 2] {
        let c = canvas_center(canvas);
        [
            c[0] + (p[0] - self.center[0]) * self.zoom,
            c[1] + (p[1] - self.center[1]) * self.zoom,
        ]
    }

    pub fn to_world(self, s: Point<Pixels>, canvas: &Bounds<Pixels>) -> [f32; 2] {
        let c = canvas_center(canvas);
        [
            self.center[0] + (f32::from(s.x) - c[0]) / self.zoom,
            self.center[1] + (f32::from(s.y) - c[1]) / self.zoom,
        ]
    }

    /// Scales by `factor`, keeping the world point under `anchor` fixed.
    pub fn zoom_at(&mut self, anchor: Point<Pixels>, canvas: &Bounds<Pixels>, factor: f32) {
        let world = self.to_world(anchor, canvas);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let c = canvas_center(canvas);
        self.center = [
            world[0] - (f32::from(anchor.x) - c[0]) / self.zoom,
            world[1] - (f32::from(anchor.y) - c[1]) / self.zoom,
        ];
    }

    /// Moves the view by a screen-space delta.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.center[0] -= dx / self.zoom;
        self.center[1] -= dy / self.zoom;
    }

    /// Interpolates between two cameras. Zoom is interpolated
    /// geometrically so the motion feels uniform.
    pub fn lerp(a: Camera, b: Camera, t: f32) -> Camera {
        Camera {
            center: [
                a.center[0] + (b.center[0] - a.center[0]) * t,
                a.center[1] + (b.center[1] - a.center[1]) * t,
            ],
            zoom: (a.zoom.ln() + (b.zoom.ln() - a.zoom.ln()) * t).exp(),
        }
    }
}

fn canvas_center(canvas: &Bounds<Pixels>) -> [f32; 2] {
    [
        f32::from(canvas.origin.x) + f32::from(canvas.size.width) / 2.0,
        f32::from(canvas.origin.y) + f32::from(canvas.size.height) / 2.0,
    ]
}

/// How a node or chain relates to the selected node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    None,
    /// The selected node itself.
    Selected,
    /// Part of the derivation leading to the selected node.
    Premise,
    /// A conclusion the selected node directly supports.
    Consequence,
}

/// Per-node and per-chain roles relative to the current selection.
#[derive(Default)]
pub struct Highlight {
    pub selected: Option<usize>,
    pub nodes: Vec<Role>,
    pub chains: Vec<Role>,
}

impl Highlight {
    /// Marks the derivation of `selected` up to `depth` chain steps, and the
    /// conclusions it directly supports.
    pub fn compute(graph: &Graph, selected: Option<usize>, depth: usize) -> Self {
        let mut nodes = vec![Role::None; graph.nodes.len()];
        let mut chains = vec![Role::None; graph.chains.len()];
        let Some(sel) = selected else {
            return Self {
                selected,
                nodes,
                chains,
            };
        };
        nodes[sel] = Role::Selected;

        let mut queue = VecDeque::from([(sel, 0usize)]);
        while let Some((ix, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            for &c in &graph.nodes[ix].concluded_by {
                if chains[c] != Role::None {
                    continue;
                }
                chains[c] = Role::Premise;
                for &p in &graph.chains[c].premises {
                    if nodes[p] == Role::None {
                        nodes[p] = Role::Premise;
                        queue.push_back((p, d + 1));
                    }
                }
            }
        }

        for &c in &graph.nodes[sel].premise_of {
            if chains[c] == Role::None {
                chains[c] = Role::Consequence;
            }
            let conclusion = graph.chains[c].conclusion;
            if nodes[conclusion] == Role::None {
                nodes[conclusion] = Role::Consequence;
            }
        }

        Self {
            selected,
            nodes,
            chains,
        }
    }

    fn active(&self) -> bool {
        self.selected.is_some()
    }
}

/// Screen radius of a node at the given zoom.
pub fn node_radius(zoom: f32) -> f32 {
    (5.0 * zoom.sqrt()).clamp(3.5, 10.0)
}

/// Returns the node under `pos`, if any.
pub fn hit_test(
    graph: &Graph,
    camera: &Camera,
    canvas: &Bounds<Pixels>,
    pos: Point<Pixels>,
) -> Option<usize> {
    let reach = node_radius(camera.zoom) + 5.0;
    let (mx, my) = (f32::from(pos.x), f32::from(pos.y));
    let mut best: Option<(f32, usize)> = None;
    for (ix, node) in graph.nodes.iter().enumerate() {
        let s = camera.to_screen(node.pos, canvas);
        let d2 = (s[0] - mx).powi(2) + (s[1] - my).powi(2);
        if d2 <= reach * reach && best.is_none_or(|(b, _)| d2 < b) {
            best = Some((d2, ix));
        }
    }
    best.map(|(_, ix)| ix)
}

/// A fill path builder using the non-zero rule, so overlapping shapes with
/// the same winding merge instead of cancelling out.
fn union_builder() -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }))
}

/// Line segments and arrowheads that share a style, collected into one path.
///
/// Segments are emitted as thin rectangles rather than stroked, which keeps
/// building the path cheap when there are thousands of edges.
struct EdgeBatch {
    path: PathBuilder,
    half_width: f32,
    empty: bool,
}

impl EdgeBatch {
    fn new(width: f32) -> Self {
        Self {
            path: union_builder(),
            half_width: width / 2.0,
            empty: true,
        }
    }

    fn segment(&mut self, a: [f32; 2], b: [f32; 2]) {
        let (dir, len) = direction(a, b);
        if len < 0.5 {
            return;
        }
        let n = [-dir[1] * self.half_width, dir[0] * self.half_width];
        self.path.move_to(point(px(a[0] + n[0]), px(a[1] + n[1])));
        self.path.line_to(point(px(b[0] + n[0]), px(b[1] + n[1])));
        self.path.line_to(point(px(b[0] - n[0]), px(b[1] - n[1])));
        self.path.line_to(point(px(a[0] - n[0]), px(a[1] - n[1])));
        self.path.close();
        self.empty = false;
    }

    fn arrowhead(&mut self, tip: [f32; 2], dir: [f32; 2], len: f32) {
        let (dx, dy) = (dir[0], dir[1]);
        let w = len * 0.45;
        let base = [tip[0] - dx * len, tip[1] - dy * len];
        self.path
            .move_to(point(px(base[0] - dy * w), px(base[1] + dx * w)));
        self.path.line_to(point(px(tip[0]), px(tip[1])));
        self.path
            .line_to(point(px(base[0] + dy * w), px(base[1] - dx * w)));
        self.path.close();
        self.empty = false;
    }

    fn paint(self, color: Hsla, window: &mut Window) {
        if !self.empty
            && let Ok(path) = self.path.build()
        {
            window.paint_path(path, color);
        }
    }
}

/// Returns `b - a` normalized, and its length.
fn direction(a: [f32; 2], b: [f32; 2]) -> ([f32; 2], f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        ([0.0, 0.0], 0.0)
    } else {
        ([dx / len, dy / len], len)
    }
}

/// Visible-area test for a segment, using its bounding box.
fn segment_visible(a: [f32; 2], b: [f32; 2], view: &[f32; 4]) -> bool {
    a[0].max(b[0]) >= view[0]
        && a[0].min(b[0]) <= view[2]
        && a[1].max(b[1]) >= view[1]
        && a[1].min(b[1]) <= view[3]
}

/// Above this many visible nodes, unhighlighted nodes are drawn as one path.
const NODE_BATCH_LIMIT: usize = 600;
/// Labels are drawn for every visible node when at most this many are visible.
const LABEL_ALL_LIMIT: usize = 160;
/// Upper bound on labels drawn for highlighted nodes in dense views.
const LABEL_FOCUS_LIMIT: usize = 90;
const LABEL_MAX_CHARS: usize = 48;

/// Paints the graph into `canvas`.
pub fn paint(
    canvas: Bounds<Pixels>,
    graph: &Graph,
    camera: Camera,
    hl: &Highlight,
    hovered: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    window.with_content_mask(Some(ContentMask { bounds: canvas }), |window| {
        paint_inner(canvas, graph, camera, hl, hovered, window, cx);
    });
}

fn paint_inner(
    canvas: Bounds<Pixels>,
    graph: &Graph,
    camera: Camera,
    hl: &Highlight,
    hovered: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let pad = 40.0;
    let view = [
        f32::from(canvas.origin.x) - pad,
        f32::from(canvas.origin.y) - pad,
        f32::from(canvas.origin.x + canvas.size.width) + pad,
        f32::from(canvas.origin.y + canvas.size.height) + pad,
    ];
    let r = node_radius(camera.zoom);
    let screen: Vec<[f32; 2]> = graph
        .nodes
        .iter()
        .map(|n| camera.to_screen(n.pos, &canvas))
        .collect();
    let in_view =
        |p: [f32; 2]| p[0] >= view[0] && p[0] <= view[2] && p[1] >= view[1] && p[1] <= view[3];

    let active = hl.active();
    let mut dim = EdgeBatch::new(1.0);
    let mut premise = EdgeBatch::new(1.8);
    let mut consequence = EdgeBatch::new(1.8);
    let head = (r * 1.4).clamp(5.0, 10.0);

    // Arrowheads on unhighlighted edges are noise once nodes are small.
    let dim_heads = r >= 4.5;
    for (ci, chain) in graph.chains.iter().enumerate() {
        let role = hl.chains[ci];
        let with_head = dim_heads || role != Role::None;
        let batch = match role {
            Role::Premise => &mut premise,
            Role::Consequence => &mut consequence,
            _ => &mut dim,
        };
        let target = screen[chain.conclusion];
        let (start, from_junction) = if chain.premises.len() == 1 {
            (screen[chain.premises[0]], false)
        } else {
            let junction = camera.to_screen(chain.junction, &canvas);
            for &p in &chain.premises {
                let source = screen[p];
                if !segment_visible(source, junction, &view) {
                    continue;
                }
                let (dir, len) = direction(source, junction);
                if len > r {
                    batch.segment([source[0] + dir[0] * r, source[1] + dir[1] * r], junction);
                }
            }
            (junction, true)
        };
        if !segment_visible(start, target, &view) {
            continue;
        }
        let (dir, len) = direction(start, target);
        let lead = if from_junction { 0.0 } else { r };
        if len <= lead + r + 1.0 {
            continue;
        }
        let a = [start[0] + dir[0] * lead, start[1] + dir[1] * lead];
        let tip = [
            target[0] - dir[0] * (r + 1.0),
            target[1] - dir[1] * (r + 1.0),
        ];
        if with_head && len > lead + r + head + 1.0 {
            let b = [tip[0] - dir[0] * head * 0.8, tip[1] - dir[1] * head * 0.8];
            batch.segment(a, b);
            batch.arrowhead(tip, dir, head);
        } else {
            batch.segment(a, tip);
        }
    }

    let dim_color = if active {
        theme::alpha(theme::surface1(), 0.45)
    } else {
        theme::alpha(theme::overlay0(), 0.6)
    };
    dim.paint(dim_color, window);
    premise.paint(theme::alpha(theme::blue(), 0.9), window);
    consequence.paint(theme::alpha(theme::green(), 0.9), window);

    let visible = screen.iter().filter(|&&s| in_view(s)).count();
    // Thousands of quads are slow to submit, so in dense views the plain
    // nodes go into a single path instead.
    let batch_plain = visible > NODE_BATCH_LIMIT;
    let plain_color = if active {
        theme::alpha(theme::surface2(), 0.9)
    } else {
        theme::alpha(theme::lavender(), 0.85)
    };
    let mut plain = union_builder();
    let mut has_plain = false;
    let mut emphasized: Vec<usize> = Vec::new();
    for (ix, &s) in screen.iter().enumerate() {
        if !in_view(s) {
            continue;
        }
        if hl.nodes[ix] != Role::None || hovered == Some(ix) {
            emphasized.push(ix);
        } else if batch_plain {
            octagon(&mut plain, s, r);
            has_plain = true;
        } else {
            paint_node(window, s, r, plain_color, false);
        }
    }
    if has_plain && let Ok(path) = plain.build() {
        window.paint_path(path, plain_color);
    }
    emphasized.sort_by_key(|&ix| hl.nodes[ix] == Role::Selected || hovered == Some(ix));
    for ix in emphasized {
        let (fill, rr) = match hl.nodes[ix] {
            Role::Selected => (theme::alpha(theme::peach(), 1.0), r * 1.6),
            Role::Premise => (theme::alpha(theme::blue(), 1.0), r * 1.15),
            Role::Consequence => (theme::alpha(theme::green(), 1.0), r * 1.15),
            Role::None => (plain_color, r),
        };
        let ring = hovered == Some(ix) || hl.nodes[ix] == Role::Selected;
        paint_node(window, screen[ix], rr, fill, ring);
    }

    let label_limit = if active {
        LABEL_ALL_LIMIT / 3
    } else {
        LABEL_ALL_LIMIT
    };
    let label_dim = visible <= label_limit;
    let font = window.text_style().font();
    let font_size = px(12.0);
    let line_height = px(16.0);
    let mut order: Vec<usize> = Vec::new();
    order.extend(hl.selected);
    order.extend(hovered);
    order.extend(
        (0..graph.nodes.len()).filter(|&ix| !matches!(hl.nodes[ix], Role::None | Role::Selected)),
    );
    if label_dim {
        order.extend((0..graph.nodes.len()).filter(|&ix| hl.nodes[ix] == Role::None));
    }

    let mut drawn = vec![false; graph.nodes.len()];
    let mut occupied: Vec<[f32; 4]> = Vec::new();
    let mut focus_labels = 0usize;
    for ix in order {
        if drawn[ix] || !in_view(screen[ix]) {
            continue;
        }
        drawn[ix] = true;
        let role = hl.nodes[ix];
        let pinned = role == Role::Selected || hovered == Some(ix);
        let emphasized = pinned || role != Role::None;
        if emphasized && !pinned {
            if focus_labels >= LABEL_FOCUS_LIMIT {
                continue;
            }
            focus_labels += 1;
        }

        let name = &graph.nodes[ix].name;
        let label: String = if name.chars().count() > LABEL_MAX_CHARS {
            let mut s: String = name.chars().take(LABEL_MAX_CHARS - 3).collect();
            s.push_str("...");
            s
        } else {
            name.clone()
        };
        let color = if emphasized {
            theme::alpha(theme::text(), 1.0)
        } else if active {
            theme::alpha(theme::overlay1(), 0.8)
        } else {
            theme::alpha(theme::subtext0(), 0.9)
        };
        let run = TextRun {
            len: label.len(),
            font: font.clone(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(label.into(), font_size, &[run], None);
        let rr = if role == Role::Selected { r * 1.6 } else { r };
        let x = screen[ix][0] + rr + 5.0;
        let y = screen[ix][1] - f32::from(line_height) / 2.0;
        let rect = [
            x - 3.0,
            y,
            x + f32::from(shaped.width) + 3.0,
            y + f32::from(line_height),
        ];
        let overlaps = occupied
            .iter()
            .any(|o| rect[0] < o[2] && rect[2] > o[0] && rect[1] < o[3] && rect[3] > o[1]);
        if overlaps && !pinned {
            continue;
        }
        occupied.push(rect);

        let origin = point(px(x), px(y));
        if emphasized {
            let bg = Bounds {
                origin: point(px(rect[0]), px(rect[1])),
                size: size(px(rect[2] - rect[0]), line_height),
            };
            window.paint_quad(quad(
                bg,
                px(4.0),
                theme::alpha(theme::crust(), 0.85),
                px(0.0),
                theme::alpha(theme::base(), 0.0),
                BorderStyle::Solid,
            ));
        }
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

fn paint_node(window: &mut Window, center: [f32; 2], r: f32, fill: Hsla, ring: bool) {
    let bounds = Bounds {
        origin: point(px(center[0] - r), px(center[1] - r)),
        size: size(px(r * 2.0), px(r * 2.0)),
    };
    let (border, border_color) = if ring {
        (2.0, theme::alpha(theme::text(), 1.0))
    } else {
        (0.0, theme::alpha(theme::base(), 0.0))
    };
    window.paint_quad(quad(
        bounds,
        px(r),
        fill,
        px(border),
        border_color,
        BorderStyle::Solid,
    ));
}

/// Adds a regular octagon approximating a circle of radius `r`.
fn octagon(builder: &mut PathBuilder, center: [f32; 2], r: f32) {
    const K: f32 = 0.382_683_43;
    const L: f32 = 0.923_879_5;
    let pts = [
        (L, K),
        (K, L),
        (-K, L),
        (-L, K),
        (-L, -K),
        (-K, -L),
        (K, -L),
        (L, -K),
    ];
    builder.move_to(point(
        px(center[0] + pts[0].0 * r),
        px(center[1] + pts[0].1 * r),
    ));
    for &(x, y) in &pts[1..] {
        builder.line_to(point(px(center[0] + x * r), px(center[1] + y * r)));
    }
    builder.close();
}
