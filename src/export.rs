//! Plain-text and Markdown renderings of propositions, for the clipboard.
//!
//! Everything here produces Markdown that also reads well as plain text:
//! a proposition is `**Name**: statement`, and a derivation is a nested
//! bullet list with each proposition's premises indented under it.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::data::{Graph, Node, PathStep};

/// Returns `node` as one Markdown line: its name in bold, then its
/// statement.
///
/// # Examples
///
/// ```
/// use chainview::data::Node;
/// use chainview::export::proposition;
///
/// let node = Node {
///     id: "n_1".into(),
///     name: "Page table".into(),
///     statement: "Maps virtual pages to physical frames.".into(),
///     aliases: Vec::new(),
///     pos: [0.0, 0.0],
///     chats: Vec::new(),
///     concluded_by: Vec::new(),
///     premise_of: Vec::new(),
/// };
/// assert_eq!(proposition(&node), "**Page table**: Maps virtual pages to physical frames.");
/// ```
pub fn proposition(node: &Node) -> String {
    format!("**{}**: {}", node.name, node.statement)
}

/// Returns the derivation of node `root` as a Markdown outline, following
/// premises back for at most `max_depth` chain steps.
///
/// The first line is the root itself. Each proposition's premises are
/// listed one level deeper; when it has several independent arguments,
/// each gets an `Argument i of n` heading with its premises beneath. A
/// proposition reached a second time is listed by name with `(see above)`
/// instead of being expanded again, and one whose premises fall past the
/// depth limit ends in `...`. This matches the derivation tree in the
/// detail card.
///
/// # Panics
///
/// Panics if `root` is not a valid index into [`Graph::nodes`].
///
/// # Examples
///
/// ```
/// # use std::fs;
/// use chainview::data::Graph;
/// use chainview::export::derivation;
///
/// # let dir = std::env::temp_dir().join(format!("chainview-export-doc-{}", std::process::id()));
/// # fs::create_dir_all(&dir)?;
/// # fs::write(dir.join("nodes.jsonl"), concat!(
/// #     r#"{"id":"n_a","name":"Trap","statement":"A trap enters the kernel."}"#, "\n",
/// #     r#"{"id":"n_b","name":"Mode bit","statement":"The CPU tracks the privilege level."}"#, "\n",
/// #     r#"{"id":"n_c","name":"Isolation","statement":"User code cannot touch kernel memory."}"#, "\n",
/// # ))?;
/// # fs::write(dir.join("chains.jsonl"),
/// #     r#"{"id":"arg_1","premises":["n_a","n_b"],"conclusion":"n_c"}"#)?;
/// let graph = Graph::load(&dir)?;
/// let isolation = 2;
/// assert_eq!(
///     derivation(&graph, isolation, 4),
///     "**Isolation**: User code cannot touch kernel memory.\n\
///      - **Trap**: A trap enters the kernel.\n\
///      - **Mode bit**: The CPU tracks the privilege level.\n"
/// );
/// # fs::remove_dir_all(&dir)?;
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn derivation(graph: &Graph, root: usize, max_depth: usize) -> String {
    // `depth` counts chain steps from the root, for the limit; `indent`
    // counts outline levels, which argument headings also add to.
    fn walk(
        graph: &Graph,
        ix: usize,
        depth: usize,
        indent: usize,
        max_depth: usize,
        seen: &mut HashSet<usize>,
        out: &mut String,
    ) {
        let chains = &graph.nodes[ix].concluded_by;
        for (i, &c) in chains.iter().enumerate() {
            let mut level = indent;
            if chains.len() > 1 {
                let _ = writeln!(
                    out,
                    "{}- Argument {} of {}:",
                    "  ".repeat(level),
                    i + 1,
                    chains.len()
                );
                level += 1;
            }
            for &p in &graph.chains[c].premises {
                let node = &graph.nodes[p];
                let indent = "  ".repeat(level);
                if !seen.insert(p) {
                    let _ = writeln!(out, "{indent}- **{}** (see above)", node.name);
                    continue;
                }
                let expand = depth + 1 < max_depth;
                let more = !expand && !node.concluded_by.is_empty();
                let _ = writeln!(
                    out,
                    "{indent}- {}{}",
                    proposition(node),
                    if more { " ..." } else { "" }
                );
                if expand {
                    walk(graph, p, depth + 1, level + 1, max_depth, seen, out);
                }
            }
        }
    }

    let mut out = proposition(&graph.nodes[root]);
    out.push('\n');
    let mut seen = HashSet::from([root]);
    walk(graph, root, 0, 0, max_depth, &mut seen, &mut out);
    out
}

/// Returns the path from node `from` along `steps`, as returned by
/// [`Graph::shortest_path`], as a Markdown list.
///
/// The first line is `from` itself. Each step is a bullet saying how it
/// connects to the line before: `supports` when the previous proposition is
/// a premise of the step's, `follows from` when it is the other way round.
/// Other premises of the same chain are named after `together with`.
///
/// # Panics
///
/// Panics if `from` or any step refers to a node or chain not in `graph`.
///
/// # Examples
///
/// ```
/// # use std::fs;
/// use chainview::data::Graph;
/// use chainview::export::path;
///
/// # let dir = std::env::temp_dir().join(format!("chainview-export-path-{}", std::process::id()));
/// # fs::create_dir_all(&dir)?;
/// # fs::write(dir.join("nodes.jsonl"), concat!(
/// #     r#"{"id":"n_a","name":"Trap","statement":"A trap enters the kernel."}"#, "\n",
/// #     r#"{"id":"n_b","name":"Mode bit","statement":"The CPU tracks the privilege level."}"#, "\n",
/// #     r#"{"id":"n_c","name":"Isolation","statement":"User code cannot touch kernel memory."}"#, "\n",
/// # ))?;
/// # fs::write(dir.join("chains.jsonl"),
/// #     r#"{"id":"arg_1","premises":["n_a","n_b"],"conclusion":"n_c"}"#)?;
/// let graph = Graph::load(&dir)?;
/// let (trap, mode_bit) = (0, 1);
/// let steps = graph.shortest_path(trap, mode_bit).unwrap();
/// assert_eq!(
///     path(&graph, trap, &steps),
///     "**Trap**: A trap enters the kernel.\n\
///      - together with **Mode bit**, supports **Isolation**: User code cannot touch kernel memory.\n\
///      - follows from **Mode bit**, together with **Trap**: The CPU tracks the privilege level.\n"
/// );
/// # fs::remove_dir_all(&dir)?;
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn path(graph: &Graph, from: usize, steps: &[PathStep]) -> String {
    let mut out = proposition(&graph.nodes[from]);
    out.push('\n');
    let mut prev = from;
    for step in steps {
        let chain = &graph.chains[step.chain];
        let node = &graph.nodes[step.node];
        // The premises besides the one the path runs through.
        let through = if step.supports { prev } else { step.node };
        let others: Vec<String> = chain
            .premises
            .iter()
            .filter(|&&p| p != through)
            .map(|&p| format!("**{}**", graph.nodes[p].name))
            .collect();
        let line = match (step.supports, others.is_empty()) {
            (true, true) => format!("supports **{}**", node.name),
            (true, false) => format!(
                "together with {}, supports **{}**",
                others.join(", "),
                node.name
            ),
            (false, true) => format!("follows from **{}**", node.name),
            (false, false) => format!(
                "follows from **{}**, together with {}",
                node.name,
                others.join(", ")
            ),
        };
        let _ = writeln!(out, "- {line}: {}", node.statement);
        prev = step.node;
    }
    out
}

/// Returns the consequence tree of node `root` as a Markdown outline,
/// following the chains it is a premise of for at most `max_depth` steps.
///
/// The mirror of [`derivation`]: the first line is the root, and each
/// proposition's conclusions are listed one level deeper. Other premises a
/// step needs are named after `with`. Repeats and depth cut-offs are marked
/// as in [`derivation`].
///
/// # Panics
///
/// Panics if `root` is not a valid index into [`Graph::nodes`].
///
/// # Examples
///
/// ```
/// # use std::fs;
/// use chainview::data::Graph;
/// use chainview::export::consequences;
///
/// # let dir = std::env::temp_dir().join(format!("chainview-export-cons-{}", std::process::id()));
/// # fs::create_dir_all(&dir)?;
/// # fs::write(dir.join("nodes.jsonl"), concat!(
/// #     r#"{"id":"n_a","name":"Trap","statement":"A trap enters the kernel."}"#, "\n",
/// #     r#"{"id":"n_b","name":"Mode bit","statement":"The CPU tracks the privilege level."}"#, "\n",
/// #     r#"{"id":"n_c","name":"Isolation","statement":"User code cannot touch kernel memory."}"#, "\n",
/// # ))?;
/// # fs::write(dir.join("chains.jsonl"),
/// #     r#"{"id":"arg_1","premises":["n_a","n_b"],"conclusion":"n_c"}"#)?;
/// let graph = Graph::load(&dir)?;
/// let trap = 0;
/// assert_eq!(
///     consequences(&graph, trap, 4),
///     "**Trap**: A trap enters the kernel.\n\
///      - **Isolation** (with **Mode bit**): User code cannot touch kernel memory.\n"
/// );
/// # fs::remove_dir_all(&dir)?;
/// # Ok::<(), anyhow::Error>(())
/// ```
pub fn consequences(graph: &Graph, root: usize, max_depth: usize) -> String {
    fn walk(
        graph: &Graph,
        ix: usize,
        depth: usize,
        max_depth: usize,
        seen: &mut HashSet<usize>,
        out: &mut String,
    ) {
        let indent = "  ".repeat(depth);
        for &c in &graph.nodes[ix].premise_of {
            let chain = &graph.chains[c];
            let next = chain.conclusion;
            let node = &graph.nodes[next];
            let others: Vec<String> = chain
                .premises
                .iter()
                .filter(|&&p| p != ix)
                .map(|&p| format!("**{}**", graph.nodes[p].name))
                .collect();
            let with = if others.is_empty() {
                String::new()
            } else {
                format!(" (with {})", others.join(", "))
            };
            if !seen.insert(next) {
                let _ = writeln!(out, "{indent}- **{}**{with} (see above)", node.name);
                continue;
            }
            let expand = depth + 1 < max_depth;
            let more = !expand && !node.premise_of.is_empty();
            let _ = writeln!(
                out,
                "{indent}- **{}**{with}: {}{}",
                node.name,
                node.statement,
                if more { " ..." } else { "" }
            );
            if expand {
                walk(graph, next, depth + 1, max_depth, seen, out);
            }
        }
    }

    let mut out = proposition(&graph.nodes[root]);
    out.push('\n');
    let mut seen = HashSet::from([root]);
    walk(graph, root, 0, max_depth, &mut seen, &mut out);
    out
}
