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
    Pixels, Point, TextAlign, TextRun, Window, point, px, quad, size,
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

/// Returns the center of `canvas` in screen coordinates.
fn canvas_center(canvas: &Bounds<Pixels>) -> [f32; 2] {
    [
        f32::from(canvas.origin.x) + f32::from(canvas.size.width) / 2.0,
        f32::from(canvas.origin.y) + f32::from(canvas.size.height) / 2.0,
    ]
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
}

/// The role of every node and chain relative to the current selection.
#[derive(Default)]
pub struct Highlight {
    /// Index of the selected node, if any.
    pub selected: Option<usize>,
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
            nodes,
            chains,
        }
    }

    /// Returns whether a node is selected, meaning unrelated elements are
    /// drawn dimmed.
    fn active(&self) -> bool {
        self.selected.is_some()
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
                let extent = points.iter().map(|p| dist(*p, center)).fold(0.0, f32::max);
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

    /// Returns the region of chat `chat`, if it has one.
    pub fn get(&self, chat: usize) -> Option<&Region> {
        self.regions.iter().find(|r| r.chat == chat)
    }
}

/// Returns the distance between `a` and `b`.
fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Returns the standard deviation, in world units, of the Gaussian bump
/// placed on each of `points`.
///
/// Two bumps merge into one blob when their nodes are less than about 3.4
/// widths apart, so the width is set from the median distance from each
/// point to its nearest neighbor: typical neighbors merge, outliers stay
/// separate. It never drops below 20 world units, LearnHarness's region
/// dilation, so tight clusters still get a visible margin.
fn bump_width(points: &[[f32; 2]]) -> f32 {
    let mut nearest: Vec<f32> = points
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            points
                .iter()
                .enumerate()
                .filter(|&(j, _)| j != i)
                .map(|(_, &q)| dist(p, q))
                .fold(f32::INFINITY, f32::min)
        })
        .filter(|d| d.is_finite())
        .collect();
    if nearest.is_empty() {
        return 30.0;
    }
    let mid = nearest.len() / 2;
    let median = *nearest.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1;
    (median * 0.75).max(20.0)
}

/// Closed outlines in world coordinates, one point list per outline.
pub type Outlines = Vec<Vec<[f32; 2]>>;

/// Traces the body and halo outlines of the blob around `points`, whose
/// bumps have standard deviation `sigma`. Returns `(body, halo)`.
fn trace_blob(points: &[[f32; 2]], sigma: f32) -> (Outlines, Outlines) {
    let field = Field::sample(points, sigma);
    let mut body = field.mask(BODY_LEVEL);
    field.close(&mut body, CLOSE_RADIUS * sigma / field.cell);
    let halo = field.dilate(&body, HALO_MARGIN * sigma / field.cell);
    // One round of corner cutting is enough at this grid resolution; a
    // second doubles the points for no visible gain.
    let smooth = |loops: Outlines| -> Outlines { loops.into_iter().map(|l| chaikin(&l)).collect() };
    (smooth(field.outline(&body)), smooth(field.outline(&halo)))
}

/// A density field sampled on a regular grid.
struct Field {
    /// World position of sample `(0, 0)`.
    origin: [f32; 2],
    /// World distance between neighboring samples.
    cell: f32,
    /// Samples per row.
    cols: usize,
    /// Number of rows.
    rows: usize,
    /// Row-major samples.
    values: Vec<f32>,
}

impl Field {
    /// Samples the sum of Gaussian bumps of standard deviation `sigma`
    /// centered on `points`.
    ///
    /// The grid extends 6 `sigma` beyond the points on every side: room for
    /// the body (1.2), the closing's growth (2.5) and the halo (0.8) with
    /// margin to spare, so every outline closes inside the grid.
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
        // About 100 cells along the longer side, but never coarser than a
        // third of a bump, or small blobs come out as polygons.
        let cell = (longest / 100.0).min(sigma / 3.0);
        let cols = ((max[0] - min[0]) / cell).ceil() as usize + 1;
        let rows = ((max[1] - min[1]) / cell).ceil() as usize + 1;
        let mut values = vec![0.0f32; cols * rows];
        let inv = 1.0 / (2.0 * sigma * sigma);
        // Beyond 3.5 sigma a bump is below 0.25% of its peak.
        let reach = (sigma * 3.5 / cell).ceil() as isize;
        for p in points {
            let cx = ((p[0] - min[0]) / cell).round() as isize;
            let cy = ((p[1] - min[1]) / cell).round() as isize;
            for y in (cy - reach).max(0)..=(cy + reach).min(rows as isize - 1) {
                for x in (cx - reach).max(0)..=(cx + reach).min(cols as isize - 1) {
                    let wx = min[0] + x as f32 * cell - p[0];
                    let wy = min[1] + y as f32 * cell - p[1];
                    values[y as usize * cols + x as usize] += (-(wx * wx + wy * wy) * inv).exp();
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

    fn at(&self, x: usize, y: usize) -> f32 {
        self.values[y * self.cols + x]
    }

    /// Returns which samples are at or above `level`.
    fn mask(&self, level: f32) -> Vec<bool> {
        self.values.iter().map(|&v| v >= level).collect()
    }

    /// Returns, for each sample, the distance in cells to the nearest sample
    /// where `mask` equals `target`.
    ///
    /// This is a two-pass chamfer transform with steps of 1 and sqrt(2),
    /// which overestimates true distances by at most about 8% and runs in
    /// time linear in the number of samples.
    fn distance_to(&self, mask: &[bool], target: bool) -> Vec<f32> {
        const DIAG: f32 = std::f32::consts::SQRT_2;
        let (cols, rows) = (self.cols, self.rows);
        let mut d: Vec<f32> = mask
            .iter()
            .map(|&m| if m == target { 0.0 } else { f32::INFINITY })
            .collect();
        for y in 0..rows {
            for x in 0..cols {
                let i = y * cols + x;
                let mut best = d[i];
                if x > 0 {
                    best = best.min(d[i - 1] + 1.0);
                }
                if y > 0 {
                    best = best.min(d[i - cols] + 1.0);
                    if x > 0 {
                        best = best.min(d[i - cols - 1] + DIAG);
                    }
                    if x + 1 < cols {
                        best = best.min(d[i - cols + 1] + DIAG);
                    }
                }
                d[i] = best;
            }
        }
        for y in (0..rows).rev() {
            for x in (0..cols).rev() {
                let i = y * cols + x;
                let mut best = d[i];
                if x + 1 < cols {
                    best = best.min(d[i + 1] + 1.0);
                }
                if y + 1 < rows {
                    best = best.min(d[i + cols] + 1.0);
                    if x + 1 < cols {
                        best = best.min(d[i + cols + 1] + DIAG);
                    }
                    if x > 0 {
                        best = best.min(d[i + cols - 1] + DIAG);
                    }
                }
                d[i] = best;
            }
        }
        d
    }

    /// Returns `mask` grown outward by `radius` cells.
    fn dilate(&self, mask: &[bool], radius: f32) -> Vec<bool> {
        self.distance_to(mask, true)
            .into_iter()
            .map(|d| d <= radius)
            .collect()
    }

    /// Closes `mask` in place with a disc of `radius` cells, and fills its
    /// holes.
    ///
    /// Closing grows the shape by `radius`, then shrinks it back by the
    /// same amount: the outline returns to where it was except across gaps
    /// and bays narrower than twice `radius`, which stay filled. Holes are
    /// filled while the shape is grown, so even large ones are removed.
    fn close(&self, mask: &mut [bool], radius: f32) {
        let mut grown = self.dilate(mask, radius);
        self.fill_holes(&mut grown);
        let to_outside = self.distance_to(&grown, false);
        for (m, d) in mask.iter_mut().zip(to_outside) {
            // Keeping the original samples guards against the chamfer
            // transform's rounding eroding thin parts away entirely.
            *m = *m || d > radius;
        }
        self.fill_holes(mask);
    }

    /// Sets every sample of `mask` that is unset and cannot reach the grid's
    /// border through unset samples.
    fn fill_holes(&self, mask: &mut [bool]) {
        let (cols, rows) = (self.cols, self.rows);
        let mut outside = vec![false; mask.len()];
        let mut stack: Vec<usize> = (0..cols)
            .flat_map(|x| [x, (rows - 1) * cols + x])
            .chain((0..rows).flat_map(|y| [y * cols, y * cols + cols - 1]))
            .filter(|&i| !mask[i])
            .collect();
        while let Some(i) = stack.pop() {
            if outside[i] || mask[i] {
                continue;
            }
            outside[i] = true;
            let (x, y) = (i % cols, i / cols);
            if x > 0 {
                stack.push(i - 1);
            }
            if x + 1 < cols {
                stack.push(i + 1);
            }
            if y > 0 {
                stack.push(i - cols);
            }
            if y + 1 < rows {
                stack.push(i + cols);
            }
        }
        for (m, o) in mask.iter_mut().zip(outside) {
            *m = !o;
        }
    }

    /// Traces the outlines of `mask`.
    ///
    /// The mask is softened with two passes of a 3x3 box blur and traced at
    /// half height, so the outline runs smoothly between samples instead of
    /// following the grid's staircase.
    fn outline(&self, mask: &[bool]) -> Vec<Vec<[f32; 2]>> {
        let (cols, rows) = (self.cols, self.rows);
        let mut values: Vec<f32> = mask.iter().map(|&m| f32::from(u8::from(m))).collect();
        for _ in 0..2 {
            let mut next = vec![0.0f32; values.len()];
            for y in 0..rows {
                for x in 0..cols {
                    let mut sum = 0.0;
                    let mut n = 0.0;
                    for ny in y.saturating_sub(1)..=(y + 1).min(rows - 1) {
                        for nx in x.saturating_sub(1)..=(x + 1).min(cols - 1) {
                            sum += values[ny * cols + nx];
                            n += 1.0;
                        }
                    }
                    next[y * cols + x] = sum / n;
                }
            }
            values = next;
        }
        Field {
            origin: self.origin,
            cell: self.cell,
            cols,
            rows,
            values,
        }
        .contours(0.5)
    }

    /// Traces the closed outlines where the field crosses `level`, using
    /// marching squares with linear interpolation along cell edges.
    fn contours(&self, level: f32) -> Vec<Vec<[f32; 2]>> {
        use std::collections::HashMap;

        // A crossing is identified by the grid edge it lies on: the sample
        // it starts from and whether the edge runs right or down. Adjacent
        // cells see the same edge, which is what links their segments.
        type Edge = (usize, usize, bool);
        let crossing = |(x, y, horizontal): Edge| -> [f32; 2] {
            let (x2, y2) = if horizontal { (x + 1, y) } else { (x, y + 1) };
            let (a, b) = (self.at(x, y), self.at(x2, y2));
            let t = ((level - a) / (b - a)).clamp(0.0, 1.0);
            [
                self.origin[0] + (x as f32 + (x2 - x) as f32 * t) * self.cell,
                self.origin[1] + (y as f32 + (y2 - y) as f32 * t) * self.cell,
            ]
        };

        let mut links: HashMap<Edge, Vec<Edge>> = HashMap::new();
        let mut link = |a: Edge, b: Edge| {
            links.entry(a).or_default().push(b);
            links.entry(b).or_default().push(a);
        };
        for y in 0..self.rows - 1 {
            for x in 0..self.cols - 1 {
                let tl = self.at(x, y) >= level;
                let tr = self.at(x + 1, y) >= level;
                let br = self.at(x + 1, y + 1) >= level;
                let bl = self.at(x, y + 1) >= level;
                let top = (x, y, true);
                let bottom = (x, y + 1, true);
                let left = (x, y, false);
                let right = (x + 1, y, false);
                let case = (tl as u8) << 3 | (tr as u8) << 2 | (br as u8) << 1 | bl as u8;
                match case {
                    0 | 15 => {}
                    1 | 14 => link(left, bottom),
                    2 | 13 => link(bottom, right),
                    3 | 12 => link(left, right),
                    4 | 11 => link(top, right),
                    6 | 9 => link(top, bottom),
                    7 | 8 => link(left, top),
                    // Saddles: two opposite corners are inside. The cell's
                    // average decides whether the inside corners connect
                    // through the middle.
                    5 | 10 => {
                        let mean = (self.at(x, y)
                            + self.at(x + 1, y)
                            + self.at(x + 1, y + 1)
                            + self.at(x, y + 1))
                            / 4.0;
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
        }

        // INVARIANT: every crossing has exactly two links, since the grid's
        // border is below the level (see `sample`), so walking from any
        // crossing returns to it.
        let mut loops = Vec::new();
        let mut seen: std::collections::HashSet<Edge> = std::collections::HashSet::new();
        let mut starts: Vec<Edge> = links.keys().copied().collect();
        starts.sort_unstable();
        for start in starts {
            if !seen.insert(start) {
                continue;
            }
            let mut outline = vec![crossing(start)];
            let mut prev = start;
            let mut cur = links[&start][0];
            while cur != start && seen.insert(cur) {
                outline.push(crossing(cur));
                let next = links[&cur].iter().copied().find(|&e| e != prev);
                prev = cur;
                match next {
                    Some(e) => cur = e,
                    None => break,
                }
            }
            if outline.len() >= 3 {
                loops.push(outline);
            }
        }
        loops
    }
}

/// Returns one round of Chaikin corner cutting of the closed polygon
/// `points`, which doubles its vertices and rounds its corners.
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
    /// Returns an empty batch whose segments are `width` pixels wide.
    fn new(width: f32) -> Self {
        Self {
            path: union_builder(),
            half_width: width / 2.0,
            empty: true,
        }
    }

    /// Adds a straight segment from `a` to `b`. Segments shorter than half
    /// a pixel are dropped, since they would be invisible.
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

    /// Adds a filled arrowhead `len` pixels long, pointing along the unit
    /// vector `dir` and ending at `tip`.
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

    /// Paints everything added so far in `color`.
    fn paint(self, color: Hsla, window: &mut Window) {
        if !self.empty
            && let Ok(path) = self.path.build()
        {
            window.paint_path(path, color);
        }
    }
}

/// Returns the unit vector from `a` to `b` and the distance between them.
/// Points closer than `1e-3` give a zero vector and zero length.
fn direction(a: [f32; 2], b: [f32; 2]) -> ([f32; 2], f32) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-3 {
        ([0.0, 0.0], 0.0)
    } else {
        ([dx / len, dy / len], len)
    }
}

/// Returns whether the segment from `a` to `b` may intersect `view`, given
/// as `[left, top, right, bottom]`.
///
/// This tests the segment's bounding box, so it can return `true` for a
/// diagonal segment that passes just outside a corner. That only costs an
/// invisible draw.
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
    } = *scene;
    // Nodes just outside the canvas still get their edges and labels drawn,
    // so nothing pops in at the edge while panning.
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
    if let Some(regions) = regions {
        paint_regions(regions, camera, &canvas, &view, active, theme, window);
    }

    let mut dim = EdgeBatch::new(1.0);
    let mut premise = EdgeBatch::new(1.8);
    let mut consequence = EdgeBatch::new(1.8);
    let mut path = EdgeBatch::new(2.6);
    let head = (r * 1.4).clamp(5.0, 10.0);

    // Arrowheads on unhighlighted edges are noise once nodes are small.
    let dim_heads = r >= 4.5;
    for (ci, chain) in graph.chains.iter().enumerate() {
        let role = hl.chains[ci];
        let with_head = dim_heads || role != Role::None;
        let batch = match role {
            Role::Premise => &mut premise,
            Role::Consequence => &mut consequence,
            Role::Path => &mut path,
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
        with_alpha(theme.edge_dim, 0.6)
    } else {
        with_alpha(theme.edge, 0.65)
    };
    dim.paint(dim_color, window);
    premise.paint(with_alpha(theme.premise, 0.9), window);
    consequence.paint(with_alpha(theme.consequence, 0.9), window);
    path.paint(with_alpha(theme.accent, 0.95), window);

    let visible = screen.iter().filter(|&&s| in_view(s)).count();
    // Thousands of quads are slow to submit, so in dense views the plain
    // nodes go into a single path instead.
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
    // Paint the selected and hovered nodes last so they end up on top.
    emphasized.sort_by_key(|&ix| hl.nodes[ix] == Role::Selected || hovered == Some(ix));
    let ring_color = with_alpha(theme.text, 1.0);
    for ix in emphasized {
        let (fill, rr) = match hl.nodes[ix] {
            Role::Selected => (with_alpha(theme.selected, 1.0), r * 1.6),
            Role::Premise => (with_alpha(theme.premise, 1.0), r * 1.15),
            Role::Consequence => (with_alpha(theme.consequence, 1.0), r * 1.15),
            Role::Path => (with_alpha(theme.accent, 1.0), r * 1.35),
            Role::None => (plain_color, r),
        };
        let ring = hovered == Some(ix) || hl.nodes[ix] == Role::Selected;
        paint_node(window, screen[ix], rr, fill, ring.then_some(ring_color));
    }

    let label_limit = if active {
        LABEL_ALL_LIMIT / 3
    } else {
        LABEL_ALL_LIMIT
    };
    let label_dim = visible <= label_limit;
    let font = window.text_style().font();
    let font_size = px(12.0 * text_scale);
    let line_height = px(16.0 * text_scale);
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
    // The selected and hovered labels are drawn after the region labels but
    // must win any overlap, so reserve their space first.
    let pinned_rects: Vec<[f32; 4]> = hl
        .selected
        .into_iter()
        .chain(hovered)
        .filter(|&ix| in_view(screen[ix]))
        .map(|ix| {
            let rr = if hl.nodes[ix] == Role::Selected {
                r * 1.6
            } else {
                r
            };
            let x = screen[ix][0] + rr + 5.0;
            let y = screen[ix][1] - f32::from(line_height) / 2.0;
            let w = (graph.nodes[ix].name.chars().count().min(LABEL_MAX_CHARS)) as f32
                * 7.5
                * text_scale;
            [x - 3.0, y, x + w + 3.0, y + f32::from(line_height)]
        })
        .collect();
    occupied.extend(pinned_rects.iter().copied());
    // Region titles name the clusters when zoomed out. Once every node is
    // labeled, the titles would only add clutter, so they give way, as the
    // region labels in LearnHarness fade as node labels appear.
    if let Some(regions) = regions
        && !label_dim
    {
        paint_region_labels(
            regions,
            graph,
            camera,
            &canvas,
            active,
            theme,
            text_scale,
            &mut occupied,
            window,
            cx,
        );
    }
    // The reservations were estimates; the real rects are added as the
    // pinned labels are drawn.
    occupied.retain(|o| !pinned_rects.contains(o));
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
            with_alpha(theme.text, 1.0)
        } else if active {
            with_alpha(theme.label_dim, 0.8)
        } else {
            with_alpha(theme.label, 0.95)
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
                with_alpha(theme.label_plate, 0.9),
                px(0.0),
                with_alpha(theme.label_plate, 0.0),
                BorderStyle::Solid,
            ));
        }
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

/// Paints one node as a circle of radius `r` centered on `center`, with a
/// 2 pixel outline in `ring` if given.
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

/// Paints each region in `regions` as a blob in its chat's color: a faint
/// halo, a translucent body and a thin rim along the body's edge.
///
/// The body's alpha is near LearnHarness's 0.2 region opacity. While
/// `active` (something is selected), regions fade back so the highlight
/// stands out.
fn paint_regions(
    regions: &Regions,
    camera: Camera,
    canvas: &Bounds<Pixels>,
    view: &[f32; 4],
    active: bool,
    theme: &Theme,
    window: &mut Window,
) {
    let fade = if active { 0.35 } else { 1.0 };
    let (halo_alpha, body_alpha, rim_alpha) = if theme.dark {
        (0.07, 0.16, 0.45)
    } else {
        (0.08, 0.17, 0.5)
    };
    for region in &regions.regions {
        let (min, max) = region.bounds;
        let (a, b) = (camera.to_screen(min, canvas), camera.to_screen(max, canvas));
        if b[0] < view[0] || a[0] > view[2] || b[1] < view[1] || a[1] > view[3] {
            continue;
        }
        let color = theme.region_fill(region.hue);
        let with = |alpha: f32| {
            let mut c = color;
            c.a = alpha * fade;
            c
        };
        // Outlines are traced finely enough for close zoom. Zoomed out,
        // many points land within a pixel of each other, so points closer
        // than 1.5 pixels to the last one kept are skipped; this bounds the
        // tessellation work by the blob's size on screen.
        let outline = |builder: &mut PathBuilder, loops: &[Vec<[f32; 2]>]| {
            for l in loops {
                let mut last = camera.to_screen(l[0], canvas);
                builder.move_to(point(px(last[0]), px(last[1])));
                for &p in &l[1..] {
                    let s = camera.to_screen(p, canvas);
                    if (s[0] - last[0]).abs() + (s[1] - last[1]).abs() >= 1.5 {
                        builder.line_to(point(px(s[0]), px(s[1])));
                        last = s;
                    }
                }
                builder.close();
            }
        };
        let even_odd = || {
            PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
                fill_rule: FillRule::EvenOdd,
            }))
        };
        let mut halo = even_odd();
        outline(&mut halo, &region.halo);
        if let Ok(path) = halo.build() {
            window.paint_path(path, with(halo_alpha));
        }
        let mut body = even_odd();
        outline(&mut body, &region.body);
        if let Ok(path) = body.build() {
            window.paint_path(path, with(body_alpha));
        }
        let mut rim = PathBuilder::stroke(px(1.25));
        outline(&mut rim, &region.body);
        if let Ok(path) = rim.build() {
            window.paint_path(path, with(rim_alpha));
        }
    }
}

/// Paints each region's chat title at its centroid, in the region's label
/// color, skipping titles that would overlap a rect in `occupied` and adding
/// the drawn ones to it.
///
/// Titles are wrapped to at most three lines of 220 pixels (at a scale of
/// 1), the last line
/// ending in an ellipsis if the title does not fit, as LearnHarness does.
#[allow(clippy::too_many_arguments)]
fn paint_region_labels(
    regions: &Regions,
    graph: &Graph,
    camera: Camera,
    canvas: &Bounds<Pixels>,
    active: bool,
    theme: &Theme,
    text_scale: f32,
    occupied: &mut Vec<[f32; 4]>,
    window: &mut Window,
    cx: &mut App,
) {
    const MAX_WIDTH: f32 = 220.0;
    let max_width = MAX_WIDTH * text_scale;
    const MAX_LINES: usize = 3;
    let font_size = px(13.0 * text_scale);
    let line_height = 17.0 * text_scale;
    let mut font = window.text_style().font();
    font.weight = gpui::FontWeight::SEMIBOLD;
    let alpha = if active { 0.4 } else { 0.85 };
    for region in &regions.regions {
        if region.extent * camera.zoom < REGION_LABEL_MIN_EXTENT {
            continue;
        }
        let Some(title) = graph.chats[region.chat].title.as_deref() else {
            // LearnHarness leaves a region unlabeled when its chat is gone,
            // rather than guessing a name.
            continue;
        };
        let center = camera.to_screen(region.center, canvas);
        let mut color = theme.region_label(region.hue);
        color.a = alpha;
        let measure = |text: &str, window: &mut Window| -> f32 {
            let run = TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            f32::from(
                window
                    .text_system()
                    .shape_line(text.to_string().into(), font_size, &[run], None)
                    .width,
            )
        };
        let lines = wrap_label(title, max_width, MAX_LINES, |t| measure(t, window));
        let widest = lines.iter().map(|l| measure(l, window)).fold(0.0, f32::max);
        let height = line_height * lines.len() as f32;
        let rect = [
            center[0] - widest / 2.0 - 4.0,
            center[1] - height / 2.0,
            center[0] + widest / 2.0 + 4.0,
            center[1] + height / 2.0,
        ];
        if occupied
            .iter()
            .any(|o| rect[0] < o[2] && rect[2] > o[0] && rect[1] < o[3] && rect[3] > o[1])
        {
            continue;
        }
        occupied.push(rect);
        for (i, line) in lines.iter().enumerate() {
            let run = TextRun {
                len: line.len(),
                font: font.clone(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped =
                window
                    .text_system()
                    .shape_line(line.clone().into(), font_size, &[run], None);
            let x = center[0] - f32::from(shaped.width) / 2.0;
            let y = rect[1] + i as f32 * line_height;
            let _ = shaped.paint(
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
            assert!((dist(*p, [0.0, 0.0]) - expected).abs() < 2.0, "{p:?}");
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
}
