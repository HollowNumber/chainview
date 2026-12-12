//! Loading of LearnHarness graph ledgers into an index-based, immutable graph.
//!
//! The ledgers live in a `graph` directory:
//!
//! - `nodes.jsonl`: one line per node assertion. The first line for an id
//!   defines its name and statement; later lines add phrasings.
//! - `chains.jsonl`: one line per chain assertion, merged by
//!   (sorted premises, conclusion). The first line's id wins.
//! - `positions.json`: resting layout positions keyed by node id, including
//!   the `arg_` junctions of multi-premise chains.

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

/// A proposition in the graph.
pub struct Node {
    pub id: String,
    /// Short label, as shown on the canvas.
    pub name: String,
    /// The full proposition.
    pub statement: String,
    /// Other phrasings of the same proposition, in ledger order.
    pub aliases: Vec<String>,
    /// World-space position.
    pub pos: [f32; 2],
    /// Indices of chains whose conclusion is this node.
    pub concluded_by: Vec<usize>,
    /// Indices of chains that use this node as a premise.
    pub premise_of: Vec<usize>,
}

/// A reasoning chain: premises that jointly imply a conclusion.
pub struct Chain {
    pub id: String,
    /// Node indices, sorted by node id.
    pub premises: Vec<usize>,
    pub conclusion: usize,
    /// World-space junction where co-premise lines meet. Only drawn for
    /// chains with more than one premise.
    pub junction: [f32; 2],
}

/// A fully merged graph, ready for display.
pub struct Graph {
    pub nodes: Vec<Node>,
    pub chains: Vec<Chain>,
    /// World-space bounding box as (min, max).
    pub bounds: ([f32; 2], [f32; 2]),
    /// The directory the ledgers were read from.
    pub dir: PathBuf,
    /// Modification time of `nodes.jsonl`.
    pub modified: Option<SystemTime>,
    /// Number of nodes whose position was missing from `positions.json`.
    pub unplaced: usize,
}

const NODES_FILE: &str = "nodes.jsonl";
const CHAINS_FILE: &str = "chains.jsonl";
const POSITIONS_FILE: &str = "positions.json";

/// Returns the directories searched for ledgers, in order.
///
/// An explicit `arg` may point at the `graph` directory itself, at a data
/// directory containing `graph`, or at an install root containing
/// `data/graph`. Without `arg`, `LH_DATA_DIR` and the desktop app's
/// per-platform user-data locations are tried.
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
        for name in ["LearnHarness", "learnharness"] {
            out.push(root.join(name).join("data").join("graph"));
        }
    }
    out
}

/// Finds the first candidate directory that contains `nodes.jsonl`.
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

/// Strips quote, colon and period debris from the ends of a model-written
/// label, matching how LearnHarness cleans node names.
fn clean_label(s: &str) -> String {
    let debris = |c: char| c.is_whitespace() || matches!(c, ':' | '.' | '"' | '\'' | '`');
    s.trim_matches(debris).to_string()
}

/// Calls `f` for every line of a JSONL file that parses as `T`.
/// Malformed lines are skipped, as LearnHarness does.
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

/// Deterministic pseudo-random offset in `[-1, 1]^2` derived from a string,
/// used to spread out nodes that are placed by fallback rules.
fn jitter(key: &str) -> [f32; 2] {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    let a = (h & 0xffff) as f32 / 65535.0;
    let b = ((h >> 16) & 0xffff) as f32 / 65535.0;
    [a * 2.0 - 1.0, b * 2.0 - 1.0]
}

impl Graph {
    /// Reads and merges the ledgers in `dir`.
    pub fn load(dir: &Path) -> Result<Self> {
        let mut nodes: Vec<Node> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        read_jsonl::<NodeLine>(&dir.join(NODES_FILE), |line| {
            if let Some(&ix) = index.get(&line.id) {
                let node = &mut nodes[ix];
                for phrasing in std::iter::once(line.statement).chain(line.aliases) {
                    if !phrasing.is_empty() && !node.aliases.contains(&phrasing) {
                        node.aliases.push(phrasing);
                    }
                }
                return;
            }
            index.insert(line.id.clone(), nodes.len());
            nodes.push(Node {
                id: line.id,
                name: clean_label(&line.name),
                statement: line.statement.trim().to_string(),
                aliases: line.aliases,
                pos: [0.0, 0.0],
                concluded_by: Vec::new(),
                premise_of: Vec::new(),
            });
        })?;

        let mut chains: Vec<Chain> = Vec::new();
        let mut seen: HashSet<(Vec<usize>, usize)> = HashSet::new();
        read_jsonl::<ChainLine>(&dir.join(CHAINS_FILE), |line| {
            if line.premises.is_empty() {
                return;
            }
            let Some(&conclusion) = index.get(&line.conclusion) else {
                return;
            };
            let mut premise_ids = line.premises;
            premise_ids.sort();
            premise_ids.dedup();
            let mut premises = Vec::with_capacity(premise_ids.len());
            for id in &premise_ids {
                match index.get(id) {
                    Some(&ix) => premises.push(ix),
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

        let modified = fs::metadata(dir.join(NODES_FILE))
            .and_then(|m| m.modified())
            .ok();

        Ok(Graph {
            nodes,
            chains,
            bounds: (min, max),
            dir: dir.to_path_buf(),
            modified,
            unplaced,
        })
    }

    /// Returns the nodes directly connected to `ix` through any chain.
    pub fn neighbors(&self, ix: usize) -> impl Iterator<Item = usize> + '_ {
        let node = &self.nodes[ix];
        node.concluded_by
            .iter()
            .flat_map(|&c| self.chains[c].premises.iter().copied())
            .chain(node.premise_of.iter().map(|&c| self.chains[c].conclusion))
    }
}

/// Places nodes that have no stored position and returns how many there were.
///
/// Each pass puts an unplaced node at the centroid of its placed neighbors.
/// Nodes with no placed neighbors after the passes are laid out on a grid
/// below the existing bounding box.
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

    #[test]
    fn merges_nodes_and_chains() {
        let dir = std::env::temp_dir().join(format!("chainview-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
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
        fs::remove_dir_all(&dir).unwrap();
    }
}
