//! Camera math, highlighting and painting for the graph canvas.
//!
//! The canvas shows the graph in *world* coordinates, the units stored in
//! `positions.json`, through a [`Camera`] that maps them to *screen* pixels.
//! When a proposition is selected, [`Highlight`] assigns every node and chain
//! a [`Role`] relative to it, and [`paint`] dims everything that has none, so
//! only what bears on the selection stands out. With nothing selected, every
//! element is drawn at full strength.
//!
//! Behind the graph, each chat is drawn as a soft colored *region* covering
//! its propositions and the chains between them, labeled with the chat's
//! title, so the graph reads as a map of which conversation taught what.
//! [`Regions`] holds that geometry, computed once per graph.
//!
//! The canvas fills the whole window, and the viewer's cards float over its
//! edges. [`Insets`] describe how much of each edge is covered, so that
//! [`Camera::fit`] can frame content in the part that is still visible.

use std::collections::VecDeque;

use gpui::{
    App, BorderStyle, Bounds, ContentMask, FillOptions, FillRule, Hsla, PathBuilder, PathStyle,
    Pixels, Point, ShapedLine, TextAlign, TextRun, Window, point, px, quad, size,
};

use crate::data::{Graph, PathStep};
use crate::theme::{Theme, with_alpha};

/// The smallest zoom, in screen pixels per world unit, a camera allows.
pub const MIN_ZOOM: f32 = 0.002;
/// The largest zoom, in screen pixels per world unit, a camera allows.
pub const MAX_ZOOM: f32 = 40.0;

/// Screen-space margins of the canvas that are covered by other interface
/// elements, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// Covered width along the left edge.
    pub left: f32,
    /// Covered height along the top edge.
    pub top: f32,
    /// Covered width along the right edge.
    pub right: f32,
    /// Covered height along the bottom edge.
    pub bottom: f32,
}

impl Insets {
    /// No covered margins.
    pub const ZERO: Insets = Insets {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };

    /// Returns the offset of the uncovered region's center from the
    /// canvas's center.
    fn center_offset(self) -> [f32; 2] {
        [
            (self.left - self.right) / 2.0,
            (self.top - self.bottom) / 2.0,
        ]
    }
}

/// A view onto the graph: which world point is centered, and at what scale.
///
/// Screen coordinates are window pixels, as in gpui's [`Bounds`] and
/// [`Point`], so conversions take the canvas bounds to find its center.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// World point shown at the center of the canvas.
    pub center: [f32; 2],
    /// Screen pixels per world unit.
    pub zoom: f32,
}

impl Camera {
    /// Returns a camera that shows the world-space box `bounds`, given as
    /// `(min, max)`, as large as possible on a canvas of `viewport` pixels
    /// without letting it reach the margins covered by `insets`.
    ///
    /// A further 60 pixel margin is kept free around the box. The zoom is
    /// clamped to [`MIN_ZOOM`]`..=`[`MAX_ZOOM`], so a box that is too large or
    /// too small to fit exactly is shown at the nearest allowed zoom,
    /// centered in the uncovered region.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::graph_view::{Camera, Insets};
    ///
    /// // A 100x100 box on a 320x320 canvas leaves 200 pixels after margins.
    /// let cam = Camera::fit(([0.0, 0.0], [100.0, 100.0]), [320.0, 320.0], Insets::ZERO);
    /// assert_eq!(cam.zoom, 2.0);
    /// assert_eq!(cam.center, [50.0, 50.0]);
    ///
    /// // Covering 100 pixels on the left shifts the box right by half that.
    /// let insets = Insets { left: 100.0, ..Insets::ZERO };
    /// let cam = Camera::fit(([0.0, 0.0], [100.0, 100.0]), [420.0, 320.0], insets);
    /// assert_eq!(cam.zoom, 2.0);
    /// assert_eq!(cam.center, [25.0, 50.0]);
    /// ```
    pub fn fit(bounds: ([f32; 2], [f32; 2]), viewport: [f32; 2], insets: Insets) -> Self {
        let (min, max) = bounds;
        let w = (max[0] - min[0]).max(1.0);
        let h = (max[1] - min[1]).max(1.0);
        let margin = 60.0;
        let free_w = viewport[0] - insets.left - insets.right;
        let free_h = viewport[1] - insets.top - insets.bottom;
        let zx = (free_w - margin * 2.0).max(50.0) / w;
        let zy = (free_h - margin * 2.0).max(50.0) / h;
        let zoom = zx.min(zy).clamp(MIN_ZOOM, MAX_ZOOM);
        Self::centered_at(
            [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
            zoom,
            insets,
        )
    }

    /// Returns a camera at `zoom` that shows world point `p` in the center of
    /// the region not covered by `insets`.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::graph_view::{Camera, Insets};
    ///
    /// let cam = Camera::centered_at([10.0, 10.0], 2.0, Insets::ZERO);
    /// assert_eq!(cam.center, [10.0, 10.0]);
    ///
    /// // With 40 pixels covered at the top, the point sits 20 pixels lower.
    /// let cam = Camera::centered_at([10.0, 10.0], 2.0, Insets { top: 40.0, ..Insets::ZERO });
    /// assert_eq!(cam.center, [10.0, 0.0]);
    /// ```
    pub fn centered_at(p: [f32; 2], zoom: f32, insets: Insets) -> Self {
        let off = insets.center_offset();
        Self {
            center: [p[0] - off[0] / zoom, p[1] - off[1] / zoom],
            zoom,
        }
    }

    /// Converts world point `p` to screen coordinates on `canvas`.
    ///
    /// The inverse of this method is [`Camera::to_world`].
    pub fn to_screen(self, p: [f32; 2], canvas: &Bounds<Pixels>) -> [f32; 2] {
        let c = canvas_center(canvas);
        [
            c[0] + (p[0] - self.center[0]) * self.zoom,
            c[1] + (p[1] - self.center[1]) * self.zoom,
        ]
    }

    /// Converts screen point `s` on `canvas` to world coordinates.
    ///
    /// The inverse of this method is [`Camera::to_screen`].
    pub fn to_world(self, s: Point<Pixels>, canvas: &Bounds<Pixels>) -> [f32; 2] {
        let c = canvas_center(canvas);
        [
            self.center[0] + (f32::from(s.x) - c[0]) / self.zoom,
            self.center[1] + (f32::from(s.y) - c[1]) / self.zoom,
        ]
    }

    /// Multiplies the zoom by `factor`, keeping the world point under the
    /// screen point `anchor` where it is.
    ///
    /// The resulting zoom is clamped to [`MIN_ZOOM`]`..=`[`MAX_ZOOM`]; at the
    /// limits the call changes nothing.
    pub fn zoom_at(&mut self, anchor: Point<Pixels>, canvas: &Bounds<Pixels>, factor: f32) {
        let world = self.to_world(anchor, canvas);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let c = canvas_center(canvas);
        self.center = [
            world[0] - (f32::from(anchor.x) - c[0]) / self.zoom,
            world[1] - (f32::from(anchor.y) - c[1]) / self.zoom,
        ];
    }

    /// Moves the view so the content shifts by (`dx`, `dy`) screen pixels.
    ///
    /// Positive `dx` moves content right, as when dragging it with the
    /// mouse.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.center[0] -= dx / self.zoom;
        self.center[1] -= dy / self.zoom;
    }

    /// Returns the camera a fraction `t` of the way from `a` to `b`.
    ///
    /// The center moves linearly, but the zoom is interpolated
    /// geometrically: zooming from 1 to 4 passes 2 at the halfway point, not
    /// 2.5, so each frame of an animation changes scale by the same ratio.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::graph_view::Camera;
    ///
    /// let a = Camera { center: [0.0, 0.0], zoom: 1.0 };
    /// let b = Camera { center: [10.0, 0.0], zoom: 4.0 };
    /// let mid = Camera::lerp(a, b, 0.5);
    /// assert_eq!(mid.center, [5.0, 0.0]);
    /// assert!((mid.zoom - 2.0).abs() < 1e-6);
    /// ```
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

#[derive(Clone, Copy)]
struct Projection {
    ox: f32,
    oy: f32,
    zoom: f32,
}

impl Projection {
    fn new(camera: Camera, canvas: &Bounds<Pixels>) -> Self {
        let c = canvas_center(canvas);
        Self {
            ox: c[0] - camera.center[0] * camera.zoom,
            oy: c[1] - camera.center[1] * camera.zoom,
            zoom: camera.zoom,
        }
    }

    #[inline]
    fn map(self, p: [f32; 2]) -> [f32; 2] {
        [self.ox + p[0] * self.zoom, self.oy + p[1] * self.zoom]
    }
}

/// How a node or chain relates to the selected node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Unrelated to the selection, or nothing is selected.
    #[default]
    None,
    /// The selected node itself.
    Selected,
    /// Part of the derivation leading to the selected node.
    Premise,
    /// A conclusion the selected node directly supports.
    Consequence,
    /// On the path from the selected node to a chosen target (see
    /// [`Highlight::path`]).
    Path,
    /// Matches the active search query (see [`Highlight::search`]).
    SearchMatch,
}

/// The role of every node and chain relative to the current selection.
pub struct Highlight {
    /// Index of the selected node, if any.
    pub selected: Option<usize>,
    /// Whether elements with [`Role::None`] are dimmed (or hidden in focus mode).
    pub dimming: bool,
    /// Role of each node, indexed like [`Graph::nodes`].
    pub nodes: Vec<Role>,
    /// Role of each chain, indexed like [`Graph::chains`].
    pub chains: Vec<Role>,
}

impl Highlight {
    /// Computes the roles for `selected` in `graph`.
    ///
    /// The selected node gets [`Role::Selected`]. Its derivation, followed
    /// backwards through concluding chains for at most `depth` steps, gets
    /// [`Role::Premise`], and every chain it is a premise of, along with that
    /// chain's conclusion, gets [`Role::Consequence`]. A node in both the
    /// derivation and the consequences counts as a premise. With `selected`
    /// set to `None`, every role is [`Role::None`].
    ///
    /// This is a breadth-first search, so it takes `O(nodes + chains)` time
    /// for the reached part of the graph, plus allocating the two role
    /// vectors.
    ///
    /// # Panics
    ///
    /// Panics if `selected` is not a valid index into [`Graph::nodes`].
    pub fn compute(graph: &Graph, selected: Option<usize>, depth: usize) -> Self {
        let mut nodes = vec![Role::None; graph.nodes.len()];
        let mut chains = vec![Role::None; graph.chains.len()];
        let Some(sel) = selected else {
            return Self {
                selected,
                dimming: false,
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
            dimming: true,
            nodes,
            chains,
        }
    }

    /// Computes the roles for a path through `graph` from node `from` along
    /// `steps`, as returned by [`Graph::shortest_path`].
    ///
    /// `from` gets [`Role::Selected`]; every node and chain on the path,
    /// including the target, gets [`Role::Path`]; everything else gets
    /// [`Role::None`] and is drawn dimmed.
    ///
    /// # Panics
    ///
    /// Panics if `from` or any step refers to a node or chain not in
    /// `graph`.
    pub fn path(graph: &Graph, from: usize, steps: &[PathStep]) -> Self {
        let mut nodes = vec![Role::None; graph.nodes.len()];
        let mut chains = vec![Role::None; graph.chains.len()];
        nodes[from] = Role::Selected;
        for step in steps {
            nodes[step.node] = Role::Path;
            chains[step.chain] = Role::Path;
        }
        Self {
            selected: Some(from),
            dimming: true,
            nodes,
            chains,
        }
    }

    /// Marks every node in `matched` (and chains connecting matched nodes) as
    /// [`Role::SearchMatch`], dimming everything else.
    pub fn search(graph: &Graph, matched: &[usize]) -> Self {
        let mut nodes = vec![Role::None; graph.nodes.len()];
        let mut chains = vec![Role::None; graph.chains.len()];
        for &ix in matched {
            if ix < nodes.len() {
                nodes[ix] = Role::SearchMatch;
            }
        }
        for (ci, chain) in graph.chains.iter().enumerate() {
            if nodes[chain.conclusion] == Role::SearchMatch
                && chain
                    .premises
                    .iter()
                    .any(|&p| nodes[p] == Role::SearchMatch)
            {
                chains[ci] = Role::SearchMatch;
            }
        }
        Self {
            selected: None,
            dimming: true,
            nodes,
            chains,
        }
    }
}

/// The world-space outlines of the chat regions.
///
/// Regions follow LearnHarness: a node belongs to the region of its *birth
/// chat*, the first chat that asserted it, so regions never share nodes, and
/// chats with fewer than [`MIN_REGION_SIZE`] nodes get no region.
///
/// Each region is drawn as a solid blob. It starts as the outline of a
/// smooth density field with a Gaussian bump on every member node, so nearby
/// members melt into one rounded shape. That outline is then *closed*: grown
/// outward, filled in, and shrunk back by the same amount, which bridges
/// narrow gaps and bays between parts of the chat. Any hole left inside is
/// filled too. A chat whose nodes sit in genuinely separate parts of the
/// layout still gets one blob per part. Node positions never change while
/// the viewer runs, so the outlines are traced once here and only
/// transformed when painted.
pub struct Regions {
    /// One region per chat with enough nodes, in [`Graph::chats`] order.
    pub regions: Vec<Region>,
}

/// The blob of one chat.
pub struct Region {
    /// Index into [`Graph::chats`].
    pub chat: usize,
    /// Hue of the region, in degrees (see [`crate::theme::region_hue`]).
    pub hue: f32,
    /// Closed outlines of the blob's body, one per separate part, in world
    /// coordinates. They never nest or overlap.
    pub body: Outlines,
    /// Closed outlines of the faint halo around the body, like `body`.
    pub halo: Outlines,
    /// World-space bounding box of the halo, as `(min, max)`.
    pub bounds: ([f32; 2], [f32; 2]),
    /// Centroid of the member nodes, where the label goes.
    pub center: [f32; 2],
    /// Distance from `center` to the farthest member, in world units.
    pub extent: f32,
}

/// The fewest nodes a chat needs to get a region, as in LearnHarness.
pub const MIN_REGION_SIZE: usize = 3;
/// Density at which the blob's body ends, before closing. A lone node's
/// bump reaches this level 1.2 bump widths from its center.
const BODY_LEVEL: f32 = 0.5;
/// Radius of the closing, in bump widths. Gaps and bays narrower than twice
/// this are filled; parts of a chat farther apart stay separate blobs.
const CLOSE_RADIUS: f32 = 2.5;
/// Width of the halo around the body, in bump widths.
const HALO_MARGIN: f32 = 0.8;

impl Regions {
    /// Computes the regions of `graph`.
    ///
    /// The width of each node's bump is set from the typical distance
    /// between the chat's members, so a cluster merges into one blob
    /// whatever the layout's scale. Tracing samples the field on a grid of
    /// about 100 cells along the region's longer side, so this takes time
    /// proportional to the members times the grid cells each one covers;
    /// a few milliseconds for a few hundred nodes.
    pub fn new(graph: &Graph) -> Self {
        let mut members: Vec<Vec<[f32; 2]>> = vec![Vec::new(); graph.chats.len()];
        for node in &graph.nodes {
            if let Some(&c) = node.chats.first() {
                members[c].push(node.pos);
            }
        }
        let regions = members
            .into_iter()
            .enumerate()
            .filter(|(_, m)| m.len() >= MIN_REGION_SIZE)
            .map(|(c, points)| {
                let k = points.len() as f32;
                let center = points
                    .iter()
                    .fold([0.0f32; 2], |acc, p| [acc[0] + p[0] / k, acc[1] + p[1] / k]);
                let extent = points
                    .iter()
                    .map(|p| dist_sq(*p, center))
                    .fold(0.0, f32::max)
                    .sqrt();
                let (body, halo) = trace_blob(&points, bump_width(&points));
                let mut min = [f32::INFINITY; 2];
                let mut max = [f32::NEG_INFINITY; 2];
                for p in halo.iter().flatten() {
                    for i in 0..2 {
                        min[i] = min[i].min(p[i]);
                        max[i] = max[i].max(p[i]);
                    }
                }
                Region {
                    chat: c,
                    hue: crate::theme::region_hue(&graph.chats[c].id),
                    body,
                    halo,
                    bounds: (min, max),
                    center,
                    extent,
                }
            })
            .collect();
        Self { regions }
    }

    /// Returns the chat index of the smallest region whose body contains world
    /// point `p`, if any.
    pub fn hit_test(&self, p: [f32; 2]) -> Option<usize> {
        self.regions
            .iter()
            .filter(|r| {
                let (min, max) = r.bounds;
                p[0] >= min[0]
                    && p[0] <= max[0]
                    && p[1] >= min[1]
                    && p[1] <= max[1]
                    && r.body.iter().any(|poly| point_in_polygon(p, poly))
            })
            .min_by(|a, b| a.extent.total_cmp(&b.extent))
            .map(|r| r.chat)
    }
}

fn point_in_polygon(p: [f32; 2], poly: &[[f32; 2]]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let a = poly[i];
        let b = poly[j];
        if ((a[1] > p[1]) != (b[1] > p[1]))
            && (p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0])
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[inline]
fn dist_sq(a: [f32; 2], b: [f32; 2]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

// Two bumps merge when closer than ~3.4 sigma, so scaling by the median
// nearest-neighbor distance merges clusters while leaving outliers separate.
// Clamped at 20 world units (LearnHarness's region dilation).
fn bump_width(points: &[[f32; 2]]) -> f32 {
    let mut nearest_sq: Vec<f32> = points
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            points
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &q)| dist_sq(p, q))
                .fold(f32::INFINITY, f32::min)
        })
        .filter(|d| d.is_finite())
        .collect();
    if nearest_sq.is_empty() {
        return 30.0;
    }
    let mid = nearest_sq.len() / 2;
    let median = nearest_sq
        .select_nth_unstable_by(mid, |a, b| a.total_cmp(b))
        .1
        .sqrt();
    (median * 0.75).max(20.0)
}

/// Closed outlines in world coordinates, one point list per outline.
pub type Outlines = Vec<Vec<[f32; 2]>>;

fn trace_blob(points: &[[f32; 2]], sigma: f32) -> (Outlines, Outlines) {
    let field = Field::sample(points, sigma);
    let mut body = field.mask(BODY_LEVEL);
    let mut dist_buf = Vec::new();
    field.close(&mut body, CLOSE_RADIUS * sigma / field.cell, &mut dist_buf);
    let halo = field.dilate(&body, HALO_MARGIN * sigma / field.cell, &mut dist_buf);
    // One Chaikin pass suffices at this grid resolution; a second doubles vertex count for no gain.
    let smooth = |loops: Outlines| -> Outlines { loops.into_iter().map(|l| chaikin(&l)).collect() };
    let mut blur_tmp = Vec::new();
    let mut links = vec![[CONTOUR_EMPTY; 2]; field.cols * field.rows * 2];
    let mut touched = Vec::new();
    let body_out = smooth(field.outline(
        &body,
        &mut dist_buf,
        &mut blur_tmp,
        &mut links,
        &mut touched,
    ));
    let halo_out = smooth(field.outline(
        &halo,
        &mut dist_buf,
        &mut blur_tmp,
        &mut links,
        &mut touched,
    ));
    (body_out, halo_out)
}

const CONTOUR_EMPTY: u32 = u32::MAX;

struct Field {
    origin: [f32; 2],
    cell: f32,
    cols: usize,
    rows: usize,
    values: Vec<f32>,
}

impl Field {
    // 6-sigma padding leaves room for the body (1.2), closing (2.5), and halo (0.8)
    // so every outline closes strictly inside the grid.
    fn sample(points: &[[f32; 2]], sigma: f32) -> Self {
        let pad = sigma * 6.0;
        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        for p in points {
            for i in 0..2 {
                min[i] = min[i].min(p[i] - pad);
                max[i] = max[i].max(p[i] + pad);
            }
        }
        let longest = (max[0] - min[0]).max(max[1] - min[1]);
        // Cap cell size at sigma / 3 so small blobs stay rounded instead of polygonal.
        let cell = (longest / 100.0).min(sigma / 3.0);
        let cols = ((max[0] - min[0]) / cell).ceil() as usize + 1;
        let rows = ((max[1] - min[1]) / cell).ceil() as usize + 1;
        let mut values = vec![0.0f32; cols * rows];
        let inv = 1.0 / (2.0 * sigma * sigma);
        // Beyond 3.5 sigma a bump is below 0.25% of its peak.
        let reach = (sigma * 3.5 / cell).ceil() as isize;
        let mut ex = Vec::with_capacity((2 * reach + 1) as usize);
        for p in points {
            let cx = ((p[0] - min[0]) / cell).round() as isize;
            let cy = ((p[1] - min[1]) / cell).round() as isize;
            let x0 = (cx - reach).max(0) as usize;
            let x1 = (cx + reach).min(cols as isize - 1) as usize;
            let y0 = (cy - reach).max(0) as usize;
            let y1 = (cy + reach).min(rows as isize - 1) as usize;
            // Factor the 2D Gaussian into exp(-wx^2 * inv) * exp(-wy^2 * inv).
            ex.clear();
            for x in x0..=x1 {
                let wx = min[0] + x as f32 * cell - p[0];
                ex.push((-wx * wx * inv).exp());
            }
            for y in y0..=y1 {
                let wy = min[1] + y as f32 * cell - p[1];
                let ey = (-wy * wy * inv).exp();
                let row = &mut values[y * cols + x0..=y * cols + x1];
                for (v, &e) in row.iter_mut().zip(&ex) {
                    *v += ey * e;
                }
            }
        }
        Self {
            origin: min,
            cell,
            cols,
            rows,
            values,
        }
    }

    fn mask(&self, level: f32) -> Vec<bool> {
        self.values.iter().map(|&v| v >= level).collect()
    }

    // Two-pass chamfer transform (1, sqrt(2)), overestimating Euclidean distance by <= ~8%.
    fn distance_to(&self, mask: &[bool], target: bool, d: &mut Vec<f32>) {
        const DIAG: f32 = std::f32::consts::SQRT_2;
        let (cols, rows) = (self.cols, self.rows);
        d.clear();
        d.extend(
            mask.iter()
                .map(|&m| if m == target { 0.0 } else { f32::INFINITY }),
        );
        if cols == 0 || rows == 0 {
            return;
        }
        // Forward pass: row 0, then remaining rows with split slices to keep inner loop branchless.
        for x in 1..cols {
            d[x] = d[x].min(d[x - 1] + 1.0);
        }
        for y in 1..rows {
            let (above, rest) = d.split_at_mut(y * cols);
            let prev = &above[(y - 1) * cols..];
            let curr = &mut rest[..cols];
            curr[0] = curr[0].min(prev[0] + 1.0);
            if cols > 1 {
                curr[0] = curr[0].min(prev[1] + DIAG);
                for x in 1..cols - 1 {
                    curr[x] = curr[x]
                        .min(curr[x - 1] + 1.0)
                        .min(prev[x] + 1.0)
                        .min(prev[x - 1] + DIAG)
                        .min(prev[x + 1] + DIAG);
                }
                let last = cols - 1;
                curr[last] = curr[last]
                    .min(curr[last - 1] + 1.0)
                    .min(prev[last] + 1.0)
                    .min(prev[last - 1] + DIAG);
            }
        }
        // Backward pass.
        let last_row = (rows - 1) * cols;
        for x in (0..cols - 1).rev() {
            d[last_row + x] = d[last_row + x].min(d[last_row + x + 1] + 1.0);
        }
        for y in (0..rows - 1).rev() {
            let (top, below) = d.split_at_mut((y + 1) * cols);
            let curr = &mut top[y * cols..];
            let next = &below[..cols];
            let last = cols - 1;
            curr[last] = curr[last].min(next[last] + 1.0);
            if cols > 1 {
                curr[last] = curr[last].min(next[last - 1] + DIAG);
                for x in (1..last).rev() {
                    curr[x] = curr[x]
                        .min(curr[x + 1] + 1.0)
                        .min(next[x] + 1.0)
                        .min(next[x + 1] + DIAG)
                        .min(next[x - 1] + DIAG);
                }
                curr[0] = curr[0]
                    .min(curr[1] + 1.0)
                    .min(next[0] + 1.0)
                    .min(next[1] + DIAG);
            }
        }
    }

    fn dilate(&self, mask: &[bool], radius: f32, dist_buf: &mut Vec<f32>) -> Vec<bool> {
        self.distance_to(mask, true, dist_buf);
        dist_buf.iter().map(|&d| d <= radius).collect()
    }

    // Morphological closing plus hole filling: bridges gaps narrower than 2 * radius.
    fn close(&self, mask: &mut [bool], radius: f32, dist_buf: &mut Vec<f32>) {
        let mut outside = Vec::new();
        let mut stack = Vec::new();
        let mut grown = self.dilate(mask, radius, dist_buf);
        self.fill_holes(&mut grown, &mut outside, &mut stack);
        self.distance_to(&grown, false, dist_buf);
        for (m, &d) in mask.iter_mut().zip(dist_buf.iter()) {
            // Retain original samples so chamfer rounding cannot erode thin features away.
            *m = *m || d > radius;
        }
        self.fill_holes(mask, &mut outside, &mut stack);
    }

    fn fill_holes(&self, mask: &mut [bool], outside: &mut Vec<bool>, stack: &mut Vec<usize>) {
        let (cols, rows) = (self.cols, self.rows);
        outside.clear();
        outside.resize(mask.len(), false);
        stack.clear();
        #[inline]
        fn seed(i: usize, mask: &[bool], outside: &mut [bool], stack: &mut Vec<usize>) {
            if !mask[i] && !outside[i] {
                outside[i] = true;
                stack.push(i);
            }
        }
        for x in 0..cols {
            seed(x, mask, outside, stack);
            seed((rows - 1) * cols + x, mask, outside, stack);
        }
        for y in 1..rows.saturating_sub(1) {
            seed(y * cols, mask, outside, stack);
            seed(y * cols + cols - 1, mask, outside, stack);
        }
        while let Some(i) = stack.pop() {
            let (x, y) = (i % cols, i / cols);
            if x > 0 {
                seed(i - 1, mask, outside, stack);
            }
            if x + 1 < cols {
                seed(i + 1, mask, outside, stack);
            }
            if y > 0 {
                seed(i - cols, mask, outside, stack);
            }
            if y + 1 < rows {
                seed(i + cols, mask, outside, stack);
            }
        }
        for (m, &o) in mask.iter_mut().zip(outside.iter()) {
            *m = !o;
        }
    }

    // Two 3x3 box-blur passes soften the binary mask before marching squares so
    // contours interpolate smoothly instead of stair-stepping along grid lines.
    fn outline(
        &self,
        mask: &[bool],
        values: &mut Vec<f32>,
        tmp: &mut Vec<f32>,
        links: &mut [[u32; 2]],
        touched: &mut Vec<u32>,
    ) -> Vec<Vec<[f32; 2]>> {
        let (cols, rows) = (self.cols, self.rows);
        values.clear();
        values.extend(mask.iter().map(|&m| f32::from(u8::from(m))));
        tmp.resize(values.len(), 0.0);
        for _ in 0..2 {
            // Separable 3x3 box blur: 1D horizontal then 1D vertical average.
            if cols == 1 {
                tmp.copy_from_slice(values);
            } else {
                for y in 0..rows {
                    let src = &values[y * cols..(y + 1) * cols];
                    let dst = &mut tmp[y * cols..(y + 1) * cols];
                    dst[0] = (src[0] + src[1]) * 0.5;
                    for x in 1..cols - 1 {
                        dst[x] = (src[x - 1] + src[x] + src[x + 1]) * (1.0 / 3.0);
                    }
                    dst[cols - 1] = (src[cols - 2] + src[cols - 1]) * 0.5;
                }
            }
            if rows == 1 {
                values.copy_from_slice(tmp);
            } else {
                for x in 0..cols {
                    values[x] = (tmp[x] + tmp[cols + x]) * 0.5;
                }
                for y in 1..rows - 1 {
                    let prev = &tmp[(y - 1) * cols..y * cols];
                    let curr = &tmp[y * cols..(y + 1) * cols];
                    let next = &tmp[(y + 1) * cols..(y + 2) * cols];
                    let dst = &mut values[y * cols..(y + 1) * cols];
                    for x in 0..cols {
                        dst[x] = (prev[x] + curr[x] + next[x]) * (1.0 / 3.0);
                    }
                }
                let last = (rows - 1) * cols;
                for x in 0..cols {
                    values[last + x] = (tmp[last - cols + x] + tmp[last + x]) * 0.5;
                }
            }
        }
        self.contours_with(values, 0.5, links, touched)
    }

    #[cfg(test)]
    fn contours(&self, level: f32) -> Vec<Vec<[f32; 2]>> {
        let mut links = vec![[CONTOUR_EMPTY; 2]; self.cols * self.rows * 2];
        let mut touched = Vec::new();
        self.contours_with(&self.values, level, &mut links, &mut touched)
    }

    // Marching squares with linear edge interpolation. `links` must be filled with
    // `CONTOUR_EMPTY` on entry and is restored to that state before returning.
    fn contours_with(
        &self,
        values: &[f32],
        level: f32,
        links: &mut [[u32; 2]],
        touched: &mut Vec<u32>,
    ) -> Vec<Vec<[f32; 2]>> {
        let cols = self.cols;
        let edge_id = |x: usize, y: usize, horizontal: bool| -> u32 {
            (((y * cols + x) << 1) | usize::from(horizontal)) as u32
        };
        let crossing = |id: u32| -> [f32; 2] {
            let horizontal = (id & 1) != 0;
            let cell_ix = (id >> 1) as usize;
            let (x, y) = (cell_ix % cols, cell_ix / cols);
            let (x2, y2) = if horizontal { (x + 1, y) } else { (x, y + 1) };
            let a = values[cell_ix];
            let b = values[y2 * cols + x2];
            let t = ((level - a) / (b - a)).clamp(0.0, 1.0);
            [
                self.origin[0] + (x as f32 + (x2 - x) as f32 * t) * self.cell,
                self.origin[1] + (y as f32 + (y2 - y) as f32 * t) * self.cell,
            ]
        };

        touched.clear();
        let mut link = |a: u32, b: u32| {
            for (u, v) in [(a, b), (b, a)] {
                let slot = &mut links[u as usize];
                if slot[0] == CONTOUR_EMPTY {
                    slot[0] = v;
                    touched.push(u);
                } else {
                    slot[1] = v;
                }
            }
        };
        for y in 0..self.rows - 1 {
            let r0 = &values[y * cols..(y + 1) * cols];
            let r1 = &values[(y + 1) * cols..(y + 2) * cols];
            let mut tl = r0[0] >= level;
            let mut bl = r1[0] >= level;
            for x in 0..cols - 1 {
                let tr = r0[x + 1] >= level;
                let br = r1[x + 1] >= level;
                let case = (tl as u8) << 3 | (tr as u8) << 2 | (br as u8) << 1 | bl as u8;
                if case != 0 && case != 15 {
                    let top = edge_id(x, y, true);
                    let bottom = edge_id(x, y + 1, true);
                    let left = edge_id(x, y, false);
                    let right = edge_id(x + 1, y, false);
                    match case {
                        1 | 14 => link(left, bottom),
                        2 | 13 => link(bottom, right),
                        3 | 12 => link(left, right),
                        4 | 11 => link(top, right),
                        6 | 9 => link(top, bottom),
                        7 | 8 => link(left, top),
                        // Disambiguate saddles using the cell mean.
                        5 | 10 => {
                            let mean = (r0[x] + r0[x + 1] + r1[x + 1] + r1[x]) * 0.25;
                            if (mean >= level) == (case == 5) {
                                link(left, top);
                                link(bottom, right);
                            } else {
                                link(top, right);
                                link(left, bottom);
                            }
                        }
                        _ => unreachable!("four corner bits"),
                    }
                }
                tl = tr;
                bl = br;
            }
        }

        // Grid borders are below `level` (see `sample`), so every crossing has
        // degree 2 and every component is a closed loop.
        let mut loops = Vec::new();
        for &start in touched.iter() {
            let slot = &mut links[start as usize];
            if slot[0] == CONTOUR_EMPTY {
                continue;
            }
            let first = slot[0];
            *slot = [CONTOUR_EMPTY, CONTOUR_EMPTY];
            let mut outline = vec![crossing(start)];
            let mut prev = start;
            let mut cur = first;
            while cur != start {
                let slot = &mut links[cur as usize];
                if slot[0] == CONTOUR_EMPTY {
                    break;
                }
                let [a, b] = *slot;
                *slot = [CONTOUR_EMPTY, CONTOUR_EMPTY];
                outline.push(crossing(cur));
                let next = if a != prev { a } else { b };
                if next == CONTOUR_EMPTY {
                    break;
                }
                prev = cur;
                cur = next;
            }
            if outline.len() >= 3 {
                loops.push(outline);
            }
        }
        loops
    }
}

fn chaikin(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let n = points.len();
    let mut out = Vec::with_capacity(n * 2);
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        out.push([a[0] * 0.75 + b[0] * 0.25, a[1] * 0.75 + b[1] * 0.25]);
        out.push([a[0] * 0.25 + b[0] * 0.75, a[1] * 0.25 + b[1] * 0.75]);
    }
    out
}

/// Everything [`paint`] draws, as of one frame.
#[derive(Clone, Copy)]
pub struct Scene<'a> {
    /// The graph to draw.
    pub graph: &'a Graph,
    /// The view onto it.
    pub camera: Camera,
    /// Roles relative to the selection.
    pub highlight: &'a Highlight,
    /// The node under the pointer, if any.
    pub hovered: Option<usize>,
    /// The chat regions to draw behind the graph, or `None` to draw none.
    pub regions: Option<&'a Regions>,
    /// The colors to draw with.
    pub theme: &'a Theme,
    /// Interface scale; label text is drawn this many times its base size.
    pub text_scale: f32,
    /// When set alongside an active highlight, hides unrelated nodes and edges.
    pub focus_mode: bool,
}

/// Returns the screen radius, in pixels, of a node drawn at `zoom`.
///
/// The radius grows with the square root of the zoom so nodes stay legible
/// when zoomed out without becoming blobs when zoomed in, and is clamped to
/// `3.5..=10.0`.
pub fn node_radius(zoom: f32) -> f32 {
    (5.0 * zoom.sqrt()).clamp(3.5, 10.0)
}

/// Returns the node drawn under screen point `pos`, if any.
///
/// The clickable area extends 5 pixels beyond each node's drawn radius. If
/// several nodes are in reach, the one whose center is closest wins. This
/// checks every node, so it takes `O(n)` time.
pub fn hit_test(
    graph: &Graph,
    camera: &Camera,
    canvas: &Bounds<Pixels>,
    pos: Point<Pixels>,
) -> Option<usize> {
    hit_test_matching(graph, camera, canvas, pos, |_| true)
}

/// Like [`hit_test`], considering only nodes for which `accept` returns `true`.
pub fn hit_test_matching(
    graph: &Graph,
    camera: &Camera,
    canvas: &Bounds<Pixels>,
    pos: Point<Pixels>,
    mut accept: impl FnMut(usize) -> bool,
) -> Option<usize> {
    let world = camera.to_world(pos, canvas);
    let reach = (node_radius(camera.zoom) + 5.0) / camera.zoom;
    let reach_sq = reach * reach;
    let mut best: Option<(f32, usize)> = None;
    for (ix, node) in graph.nodes.iter().enumerate() {
        if !accept(ix) {
            continue;
        }
        let d2 = dist_sq(node.pos, world);
        if d2 <= reach_sq && best.is_none_or(|(b, _)| d2 < b) {
            best = Some((d2, ix));
        }
    }
    best.map(|(_, ix)| ix)
}

// Non-zero winding lets overlapping same-winding shapes merge instead of cancelling.
fn union_builder() -> PathBuilder {
    PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
        fill_rule: FillRule::NonZero,
    }))
}

// Segments are emitted as filled quads rather than stroked to keep path tessellation cheap.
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

fn direction(a: [f32; 2], b: [f32; 2]) -> ([f32; 2], f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        ([0.0, 0.0], 0.0)
    } else {
        ([dx / len, dy / len], len)
    }
}

#[inline]
fn segment_visible(a: [f32; 2], b: [f32; 2], view: &[f32; 4]) -> bool {
    a[0].max(b[0]) >= view[0]
        && a[0].min(b[0]) <= view[2]
        && a[1].max(b[1]) >= view[1]
        && a[1].min(b[1]) <= view[3]
}

#[inline]
fn rects_overlap(a: &[f32; 4], b: &[f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

/// Above this many visible nodes, unhighlighted nodes are drawn as one path.
const NODE_BATCH_LIMIT: usize = 600;
/// Labels are drawn for every visible node when at most this many are visible.
const LABEL_ALL_LIMIT: usize = 160;
/// Upper bound on labels drawn for highlighted nodes in dense views.
const LABEL_FOCUS_LIMIT: usize = 90;
/// Labels longer than this many characters are truncated with an ellipsis.
const LABEL_MAX_CHARS: usize = 48;
/// Region labels are drawn only for regions at least this many pixels
/// across on screen; smaller ones would be covered by their own label.
const REGION_LABEL_MIN_EXTENT: f32 = 50.0;

/// Paints `scene` into `canvas`.
///
/// From back to front: chat regions, edges, nodes, region labels and node
/// labels. Elements with a role in the scene's highlight are drawn in their
/// role's color and on top; if there is a selection, everything else,
/// regions included, is dimmed. The hovered node is emphasized and always
/// labeled. Drawing is clipped to `canvas`, and anything outside it is
/// skipped early.
///
/// In dense views, not every label is drawn: labels are placed in priority
/// order (selection, hovered node, regions, highlighted nodes, the rest) and
/// a label that would overlap one already placed is dropped.
pub fn paint(canvas: Bounds<Pixels>, scene: &Scene, window: &mut Window, cx: &mut App) {
    window.with_content_mask(Some(ContentMask { bounds: canvas }), |window| {
        paint_inner(canvas, scene, window, cx);
    });
}

fn paint_inner(canvas: Bounds<Pixels>, scene: &Scene, window: &mut Window, cx: &mut App) {
    let Scene {
        graph,
        camera,
        highlight: hl,
        hovered,
        regions,
        theme,
        text_scale,
        focus_mode,
    } = *scene;
    // Keep a margin outside the canvas so edges and labels do not pop in while panning.
    let pad = 40.0;
    let view = [
        f32::from(canvas.origin.x) - pad,
        f32::from(canvas.origin.y) - pad,
        f32::from(canvas.origin.x + canvas.size.width) + pad,
        f32::from(canvas.origin.y + canvas.size.height) + pad,
    ];
    let proj = Projection::new(camera, &canvas);
    let r = node_radius(camera.zoom);
    let screen: Vec<[f32; 2]> = graph.nodes.iter().map(|n| proj.map(n.pos)).collect();
    let in_view =
        |p: [f32; 2]| p[0] >= view[0] && p[0] <= view[2] && p[1] >= view[1] && p[1] <= view[3];

    let active = hl.dimming;
    let hide_unrelated = active && focus_mode;
    if let Some(regions) = regions {
        paint_regions(regions, proj, &view, active, hide_unrelated, theme, window);
    }

    let mut dim = EdgeBatch::new(1.0);
    let mut premise = EdgeBatch::new(1.8);
    let mut consequence = EdgeBatch::new(1.8);
    let mut path = EdgeBatch::new(2.6);
    let mut matched = EdgeBatch::new(1.8);
    let head = (r * 1.4).clamp(5.0, 10.0);

    // Arrowheads on unhighlighted edges are noise once nodes are small.
    let dim_heads = r >= 4.5;
    for (ci, chain) in graph.chains.iter().enumerate() {
        let role = hl.chains[ci];
        if hide_unrelated && role == Role::None {
            continue;
        }
        let with_head = dim_heads || role != Role::None;
        let batch = match role {
            Role::Premise => &mut premise,
            Role::Consequence => &mut consequence,
            Role::Path => &mut path,
            Role::SearchMatch => &mut matched,
            _ => &mut dim,
        };
        let target = screen[chain.conclusion];
        let (start, from_junction) = if chain.premises.len() == 1 {
            (screen[chain.premises[0]], false)
        } else {
            let junction = proj.map(chain.junction);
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
        with_alpha(theme.edge_dim, 0.6)
    } else {
        with_alpha(theme.edge, 0.65)
    };
    dim.paint(dim_color, window);
    matched.paint(with_alpha(theme.matched, 0.85), window);
    premise.paint(with_alpha(theme.premise, 0.9), window);
    consequence.paint(with_alpha(theme.consequence, 0.9), window);
    path.paint(with_alpha(theme.accent, 0.95), window);

    let visible = screen
        .iter()
        .enumerate()
        .filter(|&(ix, &s)| in_view(s) && (!hide_unrelated || hl.nodes[ix] != Role::None))
        .count();
    // Batch plain nodes into one path in dense views to avoid submitting thousands of quads.
    let batch_plain = visible > NODE_BATCH_LIMIT;
    let plain_color = if active {
        with_alpha(theme.node_dim, 0.9)
    } else {
        with_alpha(theme.node, 0.9)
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
        } else if hide_unrelated {
            continue;
        } else if batch_plain {
            octagon(&mut plain, s, r);
            has_plain = true;
        } else {
            paint_node(window, s, r, plain_color, None);
        }
    }
    if has_plain && let Ok(path) = plain.build() {
        window.paint_path(path, plain_color);
    }
    // Paint selected and hovered nodes last so they stay on top.
    emphasized.sort_by_key(|&ix| hl.nodes[ix] == Role::Selected || hovered == Some(ix));
    for ix in emphasized {
        let (fill, rr) = match hl.nodes[ix] {
            Role::Selected => (theme.selected, r * 1.6),
            Role::Premise => (theme.premise, r * 1.15),
            Role::Consequence => (theme.consequence, r * 1.15),
            Role::Path => (theme.accent, r * 1.35),
            Role::SearchMatch => (theme.matched, r * 1.25),
            Role::None => (plain_color, r),
        };
        let ring = hovered == Some(ix) || hl.nodes[ix] == Role::Selected;
        paint_node(window, screen[ix], rr, fill, ring.then_some(theme.text));
    }

    let label_limit = if active {
        LABEL_ALL_LIMIT / 3
    } else {
        LABEL_ALL_LIMIT
    };
    let label_dim = !hide_unrelated && visible <= label_limit;
    let font = window.text_style().font();
    let font_size = px(12.0 * text_scale);
    let line_height = px(16.0 * text_scale);
    let mut order: Vec<usize> = Vec::new();
    if let Some(sel) = hl.selected
        && in_view(screen[sel])
    {
        order.push(sel);
    }
    if let Some(hov) = hovered
        && hovered != hl.selected
        && in_view(screen[hov])
    {
        order.push(hov);
    }
    order.extend((0..graph.nodes.len()).filter(|&ix| {
        in_view(screen[ix])
            && hovered != Some(ix)
            && !matches!(hl.nodes[ix], Role::None | Role::Selected)
    }));
    if label_dim {
        order.extend((0..graph.nodes.len()).filter(|&ix| {
            in_view(screen[ix]) && hovered != Some(ix) && hl.nodes[ix] == Role::None
        }));
    }

    let mut occupied: Vec<[f32; 4]> = Vec::new();
    // Reserve estimated rects for selected/hovered labels so region titles yield to them.
    for ix in hl.selected.into_iter().chain(hovered) {
        if !in_view(screen[ix]) {
            continue;
        }
        let rr = if hl.nodes[ix] == Role::Selected {
            r * 1.6
        } else {
            r
        };
        let x = screen[ix][0] + rr + 5.0;
        let y = screen[ix][1] - f32::from(line_height) / 2.0;
        let w = graph.nodes[ix].name.chars().count().min(LABEL_MAX_CHARS) as f32 * 7.5 * text_scale;
        occupied.push([x - 3.0, y, x + w + 3.0, y + f32::from(line_height)]);
    }
    let pinned_count = occupied.len();
    // Hide region titles once zoomed in enough to label individual nodes.
    if let Some(regions) = regions
        && !label_dim
    {
        paint_region_labels(
            regions,
            graph,
            proj,
            &view,
            active,
            theme,
            text_scale,
            &mut occupied,
            window,
            cx,
        );
    }
    // Drop the estimates; exact rects are inserted as pinned labels are shaped.
    occupied.drain(..pinned_count);

    let mut focus_labels = 0usize;
    let label_plate = with_alpha(theme.label_plate, 0.9);
    let transparent = with_alpha(theme.label_plate, 0.0);
    let label_color_dim = with_alpha(theme.label_dim, 0.8);
    let label_color_plain = with_alpha(theme.label, 0.95);
    for ix in order {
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
        let label = truncate_label(name);
        let color = if emphasized {
            theme.text
        } else if active {
            label_color_dim
        } else {
            label_color_plain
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
        if !pinned && occupied.iter().any(|o| rects_overlap(&rect, o)) {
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
                label_plate,
                px(0.0),
                transparent,
                BorderStyle::Solid,
            ));
        }
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

fn truncate_label(name: &str) -> String {
    if name.len() <= LABEL_MAX_CHARS || name.chars().count() <= LABEL_MAX_CHARS {
        return name.to_string();
    }
    let cut = name
        .char_indices()
        .nth(LABEL_MAX_CHARS - 3)
        .map_or(name.len(), |(i, _)| i);
    let mut s = String::with_capacity(cut + 3);
    s.push_str(&name[..cut]);
    s.push_str("...");
    s
}

fn paint_node(window: &mut Window, center: [f32; 2], r: f32, fill: Hsla, ring: Option<Hsla>) {
    let bounds = Bounds {
        origin: point(px(center[0] - r), px(center[1] - r)),
        size: size(px(r * 2.0), px(r * 2.0)),
    };
    let (border, border_color) = match ring {
        Some(color) => (2.0, color),
        None => (0.0, fill),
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

fn paint_regions(
    regions: &Regions,
    proj: Projection,
    view: &[f32; 4],
    active: bool,
    hide_unrelated: bool,
    theme: &Theme,
    window: &mut Window,
) {
    let fade = if hide_unrelated {
        0.15
    } else if active {
        0.35
    } else {
        1.0
    };
    let (halo_alpha, body_alpha, rim_alpha) = if theme.dark {
        (0.07, 0.16, 0.45)
    } else {
        (0.08, 0.17, 0.5)
    };
    let even_odd = || {
        PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
            fill_rule: FillRule::EvenOdd,
        }))
    };
    let mut pts: Vec<Point<Pixels>> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    for region in &regions.regions {
        let (min, max) = region.bounds;
        let (a, b) = (proj.map(min), proj.map(max));
        if b[0] < view[0] || a[0] > view[2] || b[1] < view[1] || a[1] > view[3] {
            continue;
        }
        let color = theme.region_fill(region.hue);
        let project_loops =
            |loops: &[Vec<[f32; 2]>], pts: &mut Vec<Point<Pixels>>, ends: &mut Vec<usize>| {
                pts.clear();
                ends.clear();
                for l in loops {
                    if l.is_empty() {
                        continue;
                    }
                    let mut last = proj.map(l[0]);
                    pts.push(point(px(last[0]), px(last[1])));
                    // Skip vertices within 1.5 px of the last kept one to bound tessellation work.
                    for &p in &l[1..] {
                        let s = proj.map(p);
                        if (s[0] - last[0]).abs() + (s[1] - last[1]).abs() >= 1.5 {
                            pts.push(point(px(s[0]), px(s[1])));
                            last = s;
                        }
                    }
                    ends.push(pts.len());
                }
            };
        let emit = |builder: &mut PathBuilder, pts: &[Point<Pixels>], ends: &[usize]| {
            let mut start = 0;
            for &end in ends {
                builder.move_to(pts[start]);
                for &p in &pts[start + 1..end] {
                    builder.line_to(p);
                }
                builder.close();
                start = end;
            }
        };

        project_loops(&region.halo, &mut pts, &mut ends);
        let mut halo = even_odd();
        emit(&mut halo, &pts, &ends);
        if let Ok(path) = halo.build() {
            window.paint_path(path, with_alpha(color, halo_alpha * fade));
        }

        project_loops(&region.body, &mut pts, &mut ends);
        let mut body = even_odd();
        emit(&mut body, &pts, &ends);
        if let Ok(path) = body.build() {
            window.paint_path(path, with_alpha(color, body_alpha * fade));
        }
        let mut rim = PathBuilder::stroke(px(1.25));
        emit(&mut rim, &pts, &ends);
        if let Ok(path) = rim.build() {
            window.paint_path(path, with_alpha(color, rim_alpha * fade));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_region_labels(
    regions: &Regions,
    graph: &Graph,
    proj: Projection,
    view: &[f32; 4],
    active: bool,
    theme: &Theme,
    text_scale: f32,
    occupied: &mut Vec<[f32; 4]>,
    window: &mut Window,
    cx: &mut App,
) {
    const MAX_WIDTH: f32 = 220.0;
    const MAX_LINES: usize = 3;
    let max_width = MAX_WIDTH * text_scale;
    let font_size = px(13.0 * text_scale);
    let line_height = 17.0 * text_scale;
    let mut font = window.text_style().font();
    font.weight = gpui::FontWeight::SEMIBOLD;
    let alpha = if active { 0.4 } else { 0.85 };
    for region in &regions.regions {
        if region.extent * proj.zoom < REGION_LABEL_MIN_EXTENT {
            continue;
        }
        let Some(title) = graph.chats[region.chat].title.as_deref() else {
            // Match LearnHarness: leave regions unlabeled when the chat file is missing.
            continue;
        };
        let center = proj.map(region.center);
        let half_w = max_width * 0.5 + 4.0;
        let half_h = line_height * MAX_LINES as f32 * 0.5;
        if center[0] + half_w < view[0]
            || center[0] - half_w > view[2]
            || center[1] + half_h < view[1]
            || center[1] - half_h > view[3]
        {
            continue;
        }
        let color = with_alpha(theme.region_label(region.hue), alpha);
        let shape = |text: &str, window: &mut Window| -> ShapedLine {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window
                .text_system()
                .shape_line(text.to_string().into(), font_size, &[run], None)
        };
        let lines = wrap_label(title, max_width, MAX_LINES, |t| {
            f32::from(shape(t, window).width)
        });
        let shaped: Vec<ShapedLine> = lines.iter().map(|l| shape(l, window)).collect();
        let widest = shaped
            .iter()
            .map(|s| f32::from(s.width))
            .fold(0.0, f32::max);
        let height = line_height * shaped.len() as f32;
        let rect = [
            center[0] - widest / 2.0 - 4.0,
            center[1] - height / 2.0,
            center[0] + widest / 2.0 + 4.0,
            center[1] + height / 2.0,
        ];
        if occupied.iter().any(|o| rects_overlap(&rect, o)) {
            continue;
        }
        occupied.push(rect);
        for (i, line) in shaped.iter().enumerate() {
            let x = center[0] - f32::from(line.width) / 2.0;
            let y = rect[1] + i as f32 * line_height;
            let _ = line.paint(
                point(px(x), px(y)),
                px(line_height),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

/// Wraps `text` word by word into at most `max_lines` lines no wider than
/// `max_width`, as measured by `measure`.
///
/// A single word wider than `max_width` gets a line of its own and is not
/// broken. If the text needs more lines than allowed, the last line is
/// shortened until it fits with a trailing `...`.
fn wrap_label(
    text: &str,
    max_width: f32,
    max_lines: usize,
    mut measure: impl FnMut(&str) -> f32,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut words = text.split_whitespace().peekable();
    while let Some(word) = words.next() {
        let mut line = word.to_string();
        while let Some(next) = words.peek() {
            let candidate = format!("{line} {next}");
            if measure(&candidate) > max_width {
                break;
            }
            line = candidate;
            words.next();
        }
        lines.push(line);
        if lines.len() == max_lines && words.peek().is_some() {
            let last = lines.last_mut().expect("just pushed");
            loop {
                let candidate = format!("{last}...");
                if measure(&candidate) <= max_width || !last.contains(' ') {
                    *last = candidate;
                    break;
                }
                let cut = last.rfind(' ').expect("checked above");
                last.truncate(cut);
            }
            break;
        }
    }
    lines
}

/// Adds a regular octagon approximating a circle of radius `r` to `builder`.
///
/// At the radii nodes are drawn with, an octagon is indistinguishable from a
/// circle and needs far fewer vertices than a tessellated one.
fn octagon(builder: &mut PathBuilder, center: [f32; 2], r: f32) {
    // sin(22.5 deg) and cos(22.5 deg): the vertices sit at odd multiples of
    // 22.5 degrees so the octagon has flat top, bottom and sides.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lone_bump_traces_one_round_outline() {
        let sigma = 10.0;
        let (body, halo) = trace_blob(&[[0.0, 0.0]], sigma);
        assert_eq!((body.len(), halo.len()), (1, 1));
        // A unit Gaussian falls to 0.5 at sigma * sqrt(2 ln 2); closing a
        // disc leaves it a disc. The grid is sigma / 3 fine.
        let expected = sigma * (2.0 * 2.0f32.ln()).sqrt();
        for p in &body[0] {
            assert!(
                (dist_sq(*p, [0.0, 0.0]).sqrt() - expected).abs() < 2.0,
                "{p:?}"
            );
        }
    }

    #[test]
    fn closing_bridges_gaps_but_not_distant_parts() {
        let sigma = 10.0;
        // At 45 apart the bumps' bodies are separate (the field between
        // them is about 0.16), but the 21 unit gap is narrower than the
        // closing's 50.
        let field = Field::sample(&[[0.0, 0.0], [45.0, 0.0]], sigma);
        assert_eq!(field.contours(BODY_LEVEL).len(), 2);
        assert_eq!(trace_blob(&[[0.0, 0.0], [45.0, 0.0]], sigma).0.len(), 1);
        assert_eq!(trace_blob(&[[0.0, 0.0], [100.0, 0.0]], sigma).0.len(), 2);
    }

    #[test]
    fn holes_are_filled() {
        let sigma = 10.0;
        let ring: Vec<[f32; 2]> = (0..12)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 12.0;
                [60.0 * a.cos(), 60.0 * a.sin()]
            })
            .collect();
        // Untreated, the ring traces an outer outline and a hole.
        assert_eq!(Field::sample(&ring, sigma).contours(BODY_LEVEL).len(), 2);
        assert_eq!(trace_blob(&ring, sigma).0.len(), 1);
    }

    #[test]
    fn chaikin_doubles_and_stays_inside() {
        let square = [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let cut = chaikin(&square);
        assert_eq!(cut.len(), 8);
        assert!(
            cut.iter()
                .all(|p| (0.0..=4.0).contains(&p[0]) && (0.0..=4.0).contains(&p[1]))
        );
        assert!(!cut.contains(&[0.0, 0.0]));
    }

    #[test]
    fn point_in_polygon_classifies_inside_and_outside() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert!(point_in_polygon([5.0, 5.0], &square));
        assert!(!point_in_polygon([15.0, 5.0], &square));
        assert!(!point_in_polygon([-1.0, 5.0], &square));
    }
}
