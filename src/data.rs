//! Loading of LearnHarness graph ledgers into an immutable, index-based graph.
//!
//! LearnHarness stores its knowledge graph as append-only ledgers in a
//! `graph` directory. A proposition (a *node*) or a reasoning step (a
//! *chain*) may be asserted many times as new chats add evidence, so loading
//! is mostly merging:
//!
//! - `nodes.jsonl` has one line per node assertion. The first line for an id
//!   defines its name and statement; later lines for the same id contribute
//!   further phrasings and the chats they came from.
//! - `chains.jsonl` has one line per chain assertion. Lines are merged by
//!   their (sorted premises, conclusion) pair, and the first line's id wins.
//! - `positions.json` holds the layout LearnHarness last settled on, keyed by
//!   node id. Multi-premise chains also have an entry, keyed by chain id, for
//!   the junction where their premise lines meet.
//!
//! Every node line records which chats produced it. The chats themselves live
//! next to the graph, in `../chats/<chat id>.json`; only their titles are read
//! from there. A graph copied without its chats still loads, and its chats are
//! then shown by id.
//!
//! [`Graph::load`] does the merging. Everything in the resulting [`Graph`]
//! refers to other items by index into its vectors, so the viewer can keep
//! plain `usize` handles instead of string ids.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

#[derive(Deserialize)]
struct NodeLine {
    id: String,
    name: String,
    statement: String,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    provenance: Vec<Provenance>,
}

#[derive(Deserialize)]
struct Provenance {
    #[serde(rename = "chatId", default)]
    chat_id: String,
}

#[derive(Deserialize)]
struct ChainLine {
    id: String,
    premises: Vec<String>,
    conclusion: String,
}

#[derive(Deserialize)]
struct PositionsFile {
    #[serde(default)]
    positions: HashMap<String, RawPos>,
}

#[derive(Deserialize, Clone, Copy)]
struct RawPos {
    x: f64,
    y: f64,
}

/// The fields of a chat file that the viewer uses. Serde skips the rest,
/// including the message history that makes up nearly all of the file.
#[derive(Deserialize)]
struct ChatFile {
    title: Option<String>,
    #[serde(rename = "createdAt")]
    created_at: Option<String>,
}

/// A proposition in the graph.
pub struct Node {
    /// The ledger id, such as `n_ae30b96a9e27`.
    pub id: String,
    /// Short label, as shown on the canvas.
    pub name: String,
    /// The full proposition.
    pub statement: String,
    /// Other phrasings of the same proposition, in ledger order.
    pub aliases: Vec<String>,
    /// World-space position.
    pub pos: [f32; 2],
    /// Indices into [`Graph::chats`] of the chats that asserted this node,
    /// in ledger order and without duplicates. Empty if the ledger records no
    /// provenance.
    pub chats: Vec<usize>,
    /// Indices into [`Graph::chains`] of chains whose conclusion is this node.
    pub concluded_by: Vec<usize>,
    /// Indices into [`Graph::chains`] of chains that use this node as a
    /// premise.
    pub premise_of: Vec<usize>,
}

/// A reasoning chain: premises that jointly imply a conclusion.
pub struct Chain {
    /// The ledger id of the first assertion of this chain, such as
    /// `arg_4a34b846f29f`.
    pub id: String,
    /// Indices into [`Graph::nodes`], sorted by node id and never empty.
    pub premises: Vec<usize>,
    /// Index into [`Graph::nodes`] of the conclusion.
    pub conclusion: usize,
    /// World-space junction where the premise lines meet. Only drawn for
    /// chains with more than one premise.
    pub junction: [f32; 2],
}

/// A LearnHarness chat that contributed propositions to the graph.
pub struct Chat {
    /// The chat id, such as `chat_mxd1qtw6_28519010`.
    pub id: String,
    /// The chat's title, or `None` if its file is missing, unreadable or
    /// untitled.
    pub title: Option<String>,
    /// Creation time as an RFC 3339 string, if known. Only used for ordering.
    pub created_at: Option<String>,
    /// Indices into [`Graph::nodes`] of the nodes this chat asserted, sorted
    /// case-insensitively by name.
    pub nodes: Vec<usize>,
}

impl Chat {
    /// Returns the title, or the id if the chat has no title.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::data::Chat;
    ///
    /// let mut chat = Chat {
    ///     id: "chat_1".into(),
    ///     title: None,
    ///     created_at: None,
    ///     nodes: Vec::new(),
    /// };
    /// assert_eq!(chat.display_title(), "chat_1");
    /// chat.title = Some("Operating Systems".into());
    /// assert_eq!(chat.display_title(), "Operating Systems");
    /// ```
    pub fn display_title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.id)
    }
}

/// A fully merged graph, ready for display.
pub struct Graph {
    /// Every proposition, in order of first assertion.
    pub nodes: Vec<Node>,
    /// Every distinct chain, in order of first assertion.
    pub chains: Vec<Chain>,
    /// Every chat that asserted at least one node, oldest first. Chats with
    /// no known creation time come last, in order of first mention.
    pub chats: Vec<Chat>,
    /// Indices into [`Graph::nodes`] of nodes with no recorded chat, sorted
    /// case-insensitively by name.
    pub orphans: Vec<usize>,
    /// World-space bounding box of all nodes and drawn junctions, as
    /// `(min, max)`. Never empty: an empty graph gets a box around the origin.
    pub bounds: ([f32; 2], [f32; 2]),
    /// The directory the ledgers were read from.
    pub dir: PathBuf,
    /// Modification time of `nodes.jsonl`, if the platform reports one.
    pub modified: Option<SystemTime>,
    /// Number of nodes whose position was missing from `positions.json` and
    /// had to be computed.
    pub unplaced: usize,
}

const NODES_FILE: &str = "nodes.jsonl";
const CHAINS_FILE: &str = "chains.jsonl";
const POSITIONS_FILE: &str = "positions.json";

/// Returns the directories that may hold the ledgers, in the order they are
/// tried.
///
/// An explicit `arg` may name the `graph` directory itself, a data directory
/// containing `graph`, or an install root containing `data/graph`, so all
/// three interpretations are returned. Without `arg`, the result is the
/// `graph` directory under `LH_DATA_DIR`, followed by the desktop app's
/// per-platform data locations. None of the returned paths are checked for
/// existence; [`resolve_dir`] does that.
///
/// # Examples
///
/// ```
/// use std::path::{Path, PathBuf};
/// use chainview::data::candidate_dirs;
///
/// let dirs = candidate_dirs(Some(Path::new("/srv/lh")));
/// assert_eq!(
///     dirs,
///     [
///         PathBuf::from("/srv/lh"),
///         PathBuf::from("/srv/lh/graph"),
///         PathBuf::from("/srv/lh/data/graph"),
///     ]
/// );
/// ```
pub fn candidate_dirs(arg: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(arg) = arg {
        out.push(arg.to_path_buf());
        out.push(arg.join("graph"));
        out.push(arg.join("data").join("graph"));
        return out;
    }
    if let Some(dir) = std::env::var_os("LH_DATA_DIR") {
        out.push(PathBuf::from(dir).join("graph"));
    }
    let mut app_roots = Vec::new();
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
        app_roots.push(PathBuf::from(dir));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        app_roots.push(home.join(".config"));
        app_roots.push(home.join("Library").join("Application Support"));
    }
    if let Some(dir) = std::env::var_os("APPDATA") {
        app_roots.push(PathBuf::from(dir));
    }
    for root in app_roots {
        // Electron derives the directory from the product name, whose case
        // has differed between releases.
        for name in ["LearnHarness", "learnharness"] {
            out.push(root.join(name).join("data").join("graph"));
        }
    }
    out
}

/// Returns the first directory from [`candidate_dirs`] that contains
/// `nodes.jsonl`.
///
/// # Errors
///
/// Returns an error listing every directory tried if none of them contains
/// `nodes.jsonl`.
pub fn resolve_dir(arg: Option<&Path>) -> Result<PathBuf> {
    let candidates = candidate_dirs(arg);
    for dir in &candidates {
        if dir.join(NODES_FILE).is_file() {
            return Ok(dir.clone());
        }
    }
    let tried = candidates
        .iter()
        .map(|p| format!("  {}", p.display()))
        .collect::<Vec<_>>()
        .join("\n");
    bail!("no {NODES_FILE} found; tried:\n{tried}")
}

/// Strips whitespace, quotes, colons and periods from both ends of a
/// model-written label, the same cleanup LearnHarness applies to node names.
fn clean_label(s: &str) -> String {
    let debris = |c: char| c.is_whitespace() || matches!(c, ':' | '.' | '"' | '\'' | '`');
    s.trim_matches(debris).to_string()
}

/// Calls `f` with every line of the JSONL file at `path` that parses as `T`.
///
/// Malformed lines are skipped rather than reported, as LearnHarness does: a
/// ledger may end in a half-written line if the app was killed mid-append. A
/// missing file is treated as empty.
fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path, mut f: impl FnMut(T)) -> Result<()> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("opening {}", path.display())),
    };
    for line in BufReader::new(file).lines() {
        let line = line.with_context(|| format!("reading {}", path.display()))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<T>(line) {
            f(value);
        }
    }
    Ok(())
}

/// Returns a deterministic pseudo-random offset in `[-1, 1]^2` derived from
/// `key`, used to spread out nodes placed by the fallback layout so they do
/// not land exactly on top of each other.
fn jitter(key: &str) -> [f32; 2] {
    // 64-bit FNV-1a: stable across runs and platforms, unlike `DefaultHasher`.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let a = (h & 0xffff) as f32 / 65535.0;
    let b = ((h >> 16) & 0xffff) as f32 / 65535.0;
    [a * 2.0 - 1.0, b * 2.0 - 1.0]
}

/// Returns whether `id` is safe to use as a file name in the chats directory.
///
/// Chat ids come from the ledger, so a crafted id such as `../../etc/passwd`
/// must not be able to point the title lookup outside that directory.
fn is_plain_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Returns the directories that may hold chat files for the graph in `dir`.
fn chat_dirs(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(parent) = dir.parent() {
        out.push(parent.join("chats"));
    }
    // A graph copied to another machine may carry its chats inside it.
    out.push(dir.join("chats"));
    out
}

/// Reads the title and creation time of `chat` from the first of `dirs` that
/// has a readable file for it. Leaves both `None` if there is none.
fn read_chat_header(chat: &mut Chat, dirs: &[PathBuf]) {
    if !is_plain_id(&chat.id) {
        return;
    }
    for dir in dirs {
        let Ok(raw) = fs::read(dir.join(format!("{}.json", chat.id))) else {
            continue;
        };
        if let Ok(file) = serde_json::from_slice::<ChatFile>(&raw) {
            chat.title = file
                .title
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            chat.created_at = file.created_at;
        }
        return;
    }
}

impl Graph {
    /// Reads and merges the ledgers in `dir`, and the titles of the chats
    /// they mention.
    ///
    /// Nodes without a stored position are placed near their neighbors (see
    /// [`Graph::unplaced`]). A missing `chains.jsonl`, `positions.json` or
    /// chat file is not an error; the graph is simply missing that
    /// information. Malformed ledger lines are skipped.
    ///
    /// This reads every ledger in full and parses every referenced chat file,
    /// which for a large chat means parsing its whole message history to
    /// reach the title.
    ///
    /// # Errors
    ///
    /// Returns an error if a ledger exists but cannot be opened or read, for
    /// example because of permissions or an I/O failure. A missing
    /// `nodes.jsonl` yields an empty graph rather than an error; use
    /// [`resolve_dir`] first to find a directory that has one.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::fs;
    /// use chainview::data::Graph;
    ///
    /// let dir = std::env::temp_dir().join(format!("chainview-doc-{}", std::process::id()));
    /// fs::create_dir_all(&dir)?;
    /// fs::write(
    ///     dir.join("nodes.jsonl"),
    ///     concat!(
    ///         r#"{"id":"n_a","name":"A","statement":"A holds"}"#, "\n",
    ///         r#"{"id":"n_b","name":"B","statement":"B holds"}"#, "\n",
    ///     ),
    /// )?;
    /// fs::write(
    ///     dir.join("chains.jsonl"),
    ///     r#"{"id":"arg_1","premises":["n_a"],"conclusion":"n_b"}"#,
    /// )?;
    ///
    /// let graph = Graph::load(&dir)?;
    /// assert_eq!(graph.nodes.len(), 2);
    /// assert_eq!(graph.nodes[1].concluded_by, [0]);
    /// // Without positions.json, both nodes were placed by the fallback layout.
    /// assert_eq!(graph.unplaced, 2);
    /// # fs::remove_dir_all(&dir)?;
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn load(dir: &Path) -> Result<Self> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut chats: Vec<Chat> = Vec::new();
        let mut node_index: HashMap<String, usize> = HashMap::new();
        let mut chat_index: HashMap<String, usize> = HashMap::new();
        read_jsonl::<NodeLine>(&dir.join(NODES_FILE), |line| {
            let ix = match node_index.get(&line.id) {
                Some(&ix) => {
                    let node = &mut nodes[ix];
                    for phrasing in std::iter::once(line.statement).chain(line.aliases) {
                        if !phrasing.is_empty() && !node.aliases.contains(&phrasing) {
                            node.aliases.push(phrasing);
                        }
                    }
                    ix
                }
                None => {
                    node_index.insert(line.id.clone(), nodes.len());
                    nodes.push(Node {
                        id: line.id,
                        name: clean_label(&line.name),
                        statement: line.statement.trim().to_string(),
                        aliases: line.aliases,
                        pos: [0.0, 0.0],
                        chats: Vec::new(),
                        concluded_by: Vec::new(),
                        premise_of: Vec::new(),
                    });
                    nodes.len() - 1
                }
            };
            for p in line.provenance {
                if p.chat_id.is_empty() {
                    continue;
                }
                let chat = *chat_index.entry(p.chat_id).or_insert_with_key(|id| {
                    chats.push(Chat {
                        id: id.clone(),
                        title: None,
                        created_at: None,
                        nodes: Vec::new(),
                    });
                    chats.len() - 1
                });
                if !nodes[ix].chats.contains(&chat) {
                    nodes[ix].chats.push(chat);
                }
            }
        })?;

        let mut chains: Vec<Chain> = Vec::new();
        let mut seen: HashSet<(Vec<usize>, usize)> = HashSet::new();
        read_jsonl::<ChainLine>(&dir.join(CHAINS_FILE), |line| {
            if line.premises.is_empty() {
                return;
            }
            let Some(&conclusion) = node_index.get(&line.conclusion) else {
                return;
            };
            let mut premise_ids = line.premises;
            premise_ids.sort();
            premise_ids.dedup();
            let mut premises = Vec::with_capacity(premise_ids.len());
            for id in &premise_ids {
                match node_index.get(id) {
                    Some(&ix) => premises.push(ix),
                    // A chain that cites a node missing from the ledger is
                    // dropped whole: drawing it with fewer premises would
                    // misstate the argument.
                    None => return,
                }
            }
            if !seen.insert((premises.clone(), conclusion)) {
                return;
            }
            chains.push(Chain {
                id: line.id,
                premises,
                conclusion,
                junction: [0.0, 0.0],
            });
        })?;

        for (cx, chain) in chains.iter().enumerate() {
            nodes[chain.conclusion].concluded_by.push(cx);
            for &p in &chain.premises {
                nodes[p].premise_of.push(cx);
            }
        }

        let positions: HashMap<String, RawPos> = match fs::read_to_string(dir.join(POSITIONS_FILE))
        {
            Ok(raw) => serde_json::from_str::<PositionsFile>(&raw)
                .map(|f| f.positions)
                .unwrap_or_default(),
            Err(_) => HashMap::new(),
        };
        let lookup = |id: &str| {
            positions
                .get(id)
                .filter(|p| p.x.is_finite() && p.y.is_finite())
                .map(|p| [p.x as f32, p.y as f32])
        };

        let mut placed = vec![false; nodes.len()];
        for (ix, node) in nodes.iter_mut().enumerate() {
            if let Some(p) = lookup(&node.id) {
                node.pos = p;
                placed[ix] = true;
            }
        }
        let unplaced = place_missing(&mut nodes, &chains, &mut placed);

        for chain in &mut chains {
            chain.junction = lookup(&chain.id).unwrap_or_else(|| {
                // Without a stored junction, put it 60% of the way from the
                // premises' centroid to the conclusion, so the merged line
                // is visibly shared before it reaches the arrowhead.
                let n = chain.premises.len() as f32;
                let mut c = [0.0f32; 2];
                for &p in &chain.premises {
                    c[0] += nodes[p].pos[0] / n;
                    c[1] += nodes[p].pos[1] / n;
                }
                let t = nodes[chain.conclusion].pos;
                [c[0] + (t[0] - c[0]) * 0.6, c[1] + (t[1] - c[1]) * 0.6]
            });
        }

        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        let points = nodes.iter().map(|n| n.pos).chain(
            chains
                .iter()
                .filter(|c| c.premises.len() > 1)
                .map(|c| c.junction),
        );
        for p in points {
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        if !min[0].is_finite() {
            min = [-100.0, -100.0];
            max = [100.0, 100.0];
        }

        let dirs = chat_dirs(dir);
        for chat in &mut chats {
            read_chat_header(chat, &dirs);
        }
        let mut orphans = Vec::new();
        for (ix, node) in nodes.iter().enumerate() {
            if node.chats.is_empty() {
                orphans.push(ix);
            }
            for &c in &node.chats {
                chats[c].nodes.push(ix);
            }
        }
        let by_name = |&ix: &usize| nodes[ix].name.to_lowercase();
        orphans.sort_by_cached_key(by_name);
        for chat in &mut chats {
            chat.nodes.sort_by_cached_key(by_name);
        }
        // Sorting chats invalidates `Node::chats`, so sort a permutation and
        // remap the indices through it.
        let mut order: Vec<usize> = (0..chats.len()).collect();
        order.sort_by(
            |&a, &b| match (&chats[a].created_at, &chats[b].created_at) {
                (Some(x), Some(y)) => x.cmp(y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.cmp(&b),
            },
        );
        let mut new_index = vec![0; chats.len()];
        for (new, &old) in order.iter().enumerate() {
            new_index[old] = new;
        }
        for node in &mut nodes {
            for c in &mut node.chats {
                *c = new_index[*c];
            }
        }
        let mut slots: Vec<Option<Chat>> = chats.into_iter().map(Some).collect();
        let chats: Vec<Chat> = order
            .iter()
            .map(|&old| slots[old].take().expect("`order` is a permutation"))
            .collect();

        let modified = fs::metadata(dir.join(NODES_FILE))
            .and_then(|m| m.modified())
            .ok();

        Ok(Graph {
            nodes,
            chains,
            chats,
            orphans,
            bounds: (min, max),
            dir: dir.to_path_buf(),
            modified,
            unplaced,
        })
    }

    /// Returns the nodes one chain step away from node `ix`: the premises of
    /// every chain concluding it and the conclusion of every chain it is a
    /// premise of.
    ///
    /// A node may be yielded more than once if it is connected through
    /// several chains.
    ///
    /// # Panics
    ///
    /// Panics if `ix` is not a valid index into [`Graph::nodes`].
    pub fn neighbors(&self, ix: usize) -> impl Iterator<Item = usize> + '_ {
        let node = &self.nodes[ix];
        node.concluded_by
            .iter()
            .flat_map(|&c| self.chains[c].premises.iter().copied())
            .chain(node.premise_of.iter().map(|&c| self.chains[c].conclusion))
    }

    /// Returns the shortest chain of reasoning between nodes `from` and
    /// `to`, following chains in either direction, or `None` if they are
    /// not connected.
    ///
    /// The steps lead from `from` (not included) to `to` (the last step).
    /// Each step is one chain: either the previous node is among its
    /// premises and the step's node is its conclusion, or the other way
    /// round. If `from` equals `to`, the path is empty. Among paths of equal
    /// length, which one is returned is unspecified.
    ///
    /// This is a breadth-first search, so it takes `O(nodes + chains *
    /// premises)` time.
    ///
    /// # Panics
    ///
    /// Panics if `from` or `to` is not a valid index into [`Graph::nodes`].
    ///
    /// # Examples
    ///
    /// ```
    /// # use std::fs;
    /// use chainview::data::{Graph, PathStep};
    ///
    /// # let dir = std::env::temp_dir().join(format!("chainview-path-doc-{}", std::process::id()));
    /// # fs::create_dir_all(&dir)?;
    /// # fs::write(dir.join("nodes.jsonl"), concat!(
    /// #     r#"{"id":"n_a","name":"A","statement":"a"}"#, "\n",
    /// #     r#"{"id":"n_b","name":"B","statement":"b"}"#, "\n",
    /// #     r#"{"id":"n_c","name":"C","statement":"c"}"#, "\n",
    /// #     r#"{"id":"n_d","name":"D","statement":"d"}"#, "\n",
    /// # ))?;
    /// # fs::write(dir.join("chains.jsonl"), concat!(
    /// #     r#"{"id":"arg_1","premises":["n_a"],"conclusion":"n_b"}"#, "\n",
    /// #     r#"{"id":"arg_2","premises":["n_c"],"conclusion":"n_b"}"#, "\n",
    /// # ))?;
    /// // A supports B, and C supports B.
    /// let graph = Graph::load(&dir)?;
    /// let (a, b, c, d) = (0, 1, 2, 3);
    ///
    /// let path = graph.shortest_path(a, c).unwrap();
    /// assert_eq!(
    ///     path,
    ///     [
    ///         PathStep { node: b, chain: 0, supports: true },
    ///         PathStep { node: c, chain: 1, supports: false },
    ///     ]
    /// );
    /// assert_eq!(graph.shortest_path(a, d), None);
    /// # fs::remove_dir_all(&dir)?;
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn shortest_path(&self, from: usize, to: usize) -> Option<Vec<PathStep>> {
        let mut came_from: Vec<Option<(usize, PathStep)>> = vec![None; self.nodes.len()];
        let mut visited = vec![false; self.nodes.len()];
        visited[from] = true;
        let mut queue = std::collections::VecDeque::from([from]);
        while let Some(u) = queue.pop_front() {
            if u == to {
                break;
            }
            let node = &self.nodes[u];
            let forward = node.premise_of.iter().map(|&c| PathStep {
                node: self.chains[c].conclusion,
                chain: c,
                supports: true,
            });
            let backward = node.concluded_by.iter().flat_map(|&c| {
                self.chains[c].premises.iter().map(move |&p| PathStep {
                    node: p,
                    chain: c,
                    supports: false,
                })
            });
            for step in forward.chain(backward) {
                if !visited[step.node] {
                    visited[step.node] = true;
                    came_from[step.node] = Some((u, step));
                    queue.push_back(step.node);
                }
            }
        }
        if !visited[to] {
            return None;
        }
        let mut steps = Vec::new();
        let mut at = to;
        while let Some((prev, step)) = came_from[at] {
            steps.push(step);
            at = prev;
        }
        steps.reverse();
        Some(steps)
    }
}

/// One step of a path through the graph, as returned by
/// [`Graph::shortest_path`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathStep {
    /// Index into [`Graph::nodes`] of the node this step arrives at.
    pub node: usize,
    /// Index into [`Graph::chains`] of the chain the step follows.
    pub chain: usize,
    /// Whether the step follows the chain forward: the previous node is
    /// one of its premises and supports `node`, its conclusion. Otherwise
    /// the previous node is the conclusion and `node` one of its premises.
    pub supports: bool,
}

/// Positions the nodes not marked in `placed` and returns how many there
/// were. On return, every entry of `placed` is `true`.
///
/// Placement runs in passes: each pass puts every unplaced node that has a
/// placed neighbor at the centroid of those neighbors, plus a small jitter.
/// Passes repeat until one places nothing, so a chain of unplaced nodes
/// hanging off the layout is filled in from the placed end. Whatever is still
/// unplaced after that has no path to a placed node, and is laid out on a
/// grid below the existing layout.
fn place_missing(nodes: &mut [Node], chains: &[Chain], placed: &mut [bool]) -> usize {
    let missing = placed.iter().filter(|p| !**p).count();
    if missing == 0 {
        return 0;
    }

    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for chain in chains {
        for &p in &chain.premises {
            adjacency[p].push(chain.conclusion);
            adjacency[chain.conclusion].push(p);
        }
    }

    // The typical distance between placed nodes, estimated as the side of
    // the square each one would get if they shared the bounding box evenly.
    // Jitter and grid spacing scale with it so fallback placements look like
    // they belong to the same layout.
    let spacing = {
        let mut min = [f32::INFINITY; 2];
        let mut max = [f32::NEG_INFINITY; 2];
        let mut count = 0usize;
        for (node, &is_placed) in nodes.iter().zip(placed.iter()) {
            if is_placed {
                count += 1;
                for i in 0..2 {
                    min[i] = min[i].min(node.pos[i]);
                    max[i] = max[i].max(node.pos[i]);
                }
            }
        }
        if count >= 2 {
            let area = (max[0] - min[0]).max(1.0) * (max[1] - min[1]).max(1.0);
            (area / count as f32).sqrt().clamp(20.0, 400.0)
        } else {
            80.0
        }
    };

    loop {
        let mut progressed = false;
        for ix in 0..nodes.len() {
            if placed[ix] {
                continue;
            }
            let mut sum = [0.0f32; 2];
            let mut count = 0.0f32;
            for &n in &adjacency[ix] {
                if placed[n] {
                    sum[0] += nodes[n].pos[0];
                    sum[1] += nodes[n].pos[1];
                    count += 1.0;
                }
            }
            if count > 0.0 {
                let j = jitter(&nodes[ix].id);
                nodes[ix].pos = [
                    sum[0] / count + j[0] * spacing * 0.6,
                    sum[1] / count + j[1] * spacing * 0.6,
                ];
                placed[ix] = true;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    let mut min_x = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (node, &is_placed) in nodes.iter().zip(placed.iter()) {
        if is_placed {
            min_x = min_x.min(node.pos[0]);
            max_y = max_y.max(node.pos[1]);
        }
    }
    if !min_x.is_finite() {
        min_x = 0.0;
        max_y = 0.0;
    }
    let rest: Vec<usize> = (0..nodes.len()).filter(|&ix| !placed[ix]).collect();
    let columns = (rest.len() as f32).sqrt().ceil().max(1.0) as usize;
    for (k, ix) in rest.into_iter().enumerate() {
        let col = (k % columns) as f32;
        let row = (k / columns) as f32;
        nodes[ix].pos = [min_x + col * spacing, max_y + spacing * 2.0 + row * spacing];
        placed[ix] = true;
    }

    missing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, body: &str) {
        fs::write(dir.join(name), body).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("chainview-{tag}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn merges_nodes_and_chains() {
        let dir = temp_dir("merge");
        write(
            &dir,
            NODES_FILE,
            concat!(
                r#"{"id":"n_a","name":"A:","statement":"A holds","aliases":[]}"#,
                "\n",
                r#"{"id":"n_b","name":"B","statement":"B holds","aliases":[]}"#,
                "\n",
                r#"{"id":"n_c","name":"C","statement":"C holds","aliases":[]}"#,
                "\n",
                r#"{"id":"n_a","name":"ignored","statement":"A is true","aliases":["A, really"]}"#,
                "\n",
                "not json\n",
            ),
        );
        write(
            &dir,
            CHAINS_FILE,
            concat!(
                r#"{"id":"arg_1","premises":["n_b","n_a"],"conclusion":"n_c"}"#,
                "\n",
                r#"{"id":"arg_2","premises":["n_a","n_b"],"conclusion":"n_c"}"#,
                "\n",
                r#"{"id":"arg_3","premises":["n_a"],"conclusion":"n_b"}"#,
                "\n",
                r#"{"id":"arg_4","premises":["n_x"],"conclusion":"n_b"}"#,
                "\n",
            ),
        );
        write(
            &dir,
            POSITIONS_FILE,
            r#"{"positions":{"n_a":{"x":0,"y":0},"n_b":{"x":100,"y":0},"arg_1":{"x":50,"y":50}}}"#,
        );

        let g = Graph::load(&dir).unwrap();
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.nodes[0].name, "A");
        assert_eq!(g.nodes[0].statement, "A holds");
        assert_eq!(g.nodes[0].aliases, vec!["A is true", "A, really"]);
        assert_eq!(g.chains.len(), 2);
        assert_eq!(g.chains[0].id, "arg_1");
        assert_eq!(g.chains[0].premises, vec![0, 1]);
        assert_eq!(g.chains[0].junction, [50.0, 50.0]);
        assert_eq!(g.nodes[2].concluded_by, vec![0]);
        assert_eq!(g.nodes[0].premise_of, vec![0, 1]);
        assert_eq!(g.unplaced, 1);
        assert!(g.nodes[2].pos[0].is_finite());
        assert!(g.chats.is_empty());
        assert_eq!(g.orphans, vec![0, 1, 2]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn groups_nodes_by_chat_and_reads_titles() {
        let root = temp_dir("chats");
        let graph = root.join("graph");
        let chats = root.join("chats");
        fs::create_dir_all(&graph).unwrap();
        fs::create_dir_all(&chats).unwrap();
        write(
            &graph,
            NODES_FILE,
            concat!(
                r#"{"id":"n_z","name":"Zeta","statement":"z","provenance":[{"chatId":"chat_new"}]}"#,
                "\n",
                r#"{"id":"n_a","name":"alpha","statement":"a","provenance":[{"chatId":"chat_new"}]}"#,
                "\n",
                r#"{"id":"n_o","name":"Orphan","statement":"o"}"#,
                "\n",
                r#"{"id":"n_z","name":"Zeta","statement":"z2","provenance":[{"chatId":"chat_old"}]}"#,
                "\n",
                r#"{"id":"n_b","name":"Beta","statement":"b","provenance":[{"chatId":"../escape"}]}"#,
                "\n",
            ),
        );
        write(
            &chats,
            "chat_new.json",
            r#"{"id":"chat_new","title":" Newer ","createdAt":"2026-02-01T00:00:00Z","messages":[]}"#,
        );
        write(
            &chats,
            "chat_old.json",
            r#"{"id":"chat_old","title":"Older","createdAt":"2026-01-01T00:00:00Z","messages":[]}"#,
        );

        let g = Graph::load(&graph).unwrap();
        let titles: Vec<&str> = g.chats.iter().map(Chat::display_title).collect();
        // Sorted by creation time; the unreadable id falls back to itself
        // and sorts last.
        assert_eq!(titles, ["Older", "Newer", "../escape"]);
        // Node 0 (Zeta) was first asserted by chat_new, now index 1.
        assert_eq!(g.nodes[0].chats, vec![1, 0]);
        // Names sort case-insensitively.
        assert_eq!(g.chats[1].nodes, vec![1, 0]);
        assert_eq!(g.chats[0].nodes, vec![0]);
        assert_eq!(g.orphans, vec![2]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rejects_path_like_chat_ids() {
        assert!(is_plain_id("chat_mxd1qtw6_28519010"));
        assert!(!is_plain_id("../x"));
        assert!(!is_plain_id("a/b"));
        assert!(!is_plain_id(""));
    }
}
