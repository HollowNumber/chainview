//! Plain-text and Markdown renderings of propositions, for the clipboard.
//!
//! Everything here produces Markdown that also reads well as plain text:
//! a proposition is `**Name**: statement`, and a derivation is a nested
//! bullet list with each proposition's premises indented under it.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::data::{Graph, Node, PathStep};

/// Output formatting for clipboard exports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Markdown with bold proposition names (`**Name**: statement`).
    Markdown,
    /// Plain text without Markdown markers (`Name: statement`).
    Plain,
}

impl Format {
    fn bold(self) -> &'static str {
        match self {
            Format::Markdown => "**",
            Format::Plain => "",
        }
    }
}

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
    proposition_fmt(node, Format::Markdown)
}

/// Returns `node` formatted in `format`.
pub fn proposition_fmt(node: &Node, format: Format) -> String {
    let b = format.bold();
    format!("{b}{}{b}: {}", node.name, node.statement)
}

/// Returns multiple propositions as a bullet list in `format`.
pub fn propositions(graph: &Graph, nodes: &[usize], format: Format) -> String {
    let b = format.bold();
    let mut out = String::new();
    for &ix in nodes {
        let n = &graph.nodes[ix];
        let _ = writeln!(out, "- {b}{}{b}: {}", n.name, n.statement);
    }
    out
}

/// Returns a single reasoning chain (its premises and conclusion) in `format`.
pub fn chain(graph: &Graph, chain_ix: usize, format: Format) -> String {
    let c = &graph.chains[chain_ix];
    let b = format.bold();
    let concl = &graph.nodes[c.conclusion];
    let mut out = format!("{b}{}{b}: {}\n", concl.name, concl.statement);
    for &p in &c.premises {
        let n = &graph.nodes[p];
        let _ = writeln!(out, "- {b}{}{b}: {}", n.name, n.statement);
    }
    out
}

/// Dumps the entire graph as a standalone Markdown reference grouped by chat,
/// including statements, aliases, and reasoning premises.
pub fn dump_markdown(graph: &Graph) -> String {
    let mut out = String::with_capacity(graph.nodes.len() * 160);
    let _ = writeln!(
        out,
        "# Knowledge Graph ({} propositions, {} chains)\n",
        graph.nodes.len(),
        graph.chains.len()
    );
    let write_group = |out: &mut String, heading: &str, nodes: &[usize]| {
        if nodes.is_empty() {
            return;
        }
        let _ = writeln!(out, "## {heading}\n");
        for &ix in nodes {
            let n = &graph.nodes[ix];
            let _ = writeln!(out, "- **{}**: {}", n.name, n.statement);
            for alias in &n.aliases {
                let _ = writeln!(out, "  - *aka*: {alias}");
            }
            for &c in &n.concluded_by {
                out.push_str("  - *follows from*: ");
                push_name_list(
                    out,
                    graph,
                    &graph.chains[c].premises,
                    usize::MAX,
                    Format::Markdown,
                );
                out.push('\n');
            }
        }
        out.push('\n');
    };
    for chat in &graph.chats {
        write_group(&mut out, chat.display_title(), &chat.nodes);
    }
    write_group(&mut out, "Without a chat", &graph.orphans);
    out
}

fn push_indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn push_name_list(
    out: &mut String,
    graph: &Graph,
    premises: &[usize],
    skip: usize,
    format: Format,
) {
    let b = format.bold();
    let mut any = false;
    for &p in premises {
        if p == skip {
            continue;
        }
        if any {
            out.push_str(", ");
        }
        any = true;
        let _ = write!(out, "{b}{}{b}", graph.nodes[p].name);
    }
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
    derivation_fmt(graph, root, max_depth, Format::Markdown)
}

/// Returns the derivation outline of `root` in `format`.
pub fn derivation_fmt(graph: &Graph, root: usize, max_depth: usize, format: Format) -> String {
    struct Ctx<'a> {
        graph: &'a Graph,
        max_depth: usize,
        format: Format,
        seen: HashSet<usize>,
        out: String,
    }
    // `depth` counts chain steps for the limit; `indent` counts outline levels,
    // which multi-argument headings also increase.
    fn walk(ctx: &mut Ctx<'_>, ix: usize, depth: usize, indent: usize) {
        let b = ctx.format.bold();
        let chains = &ctx.graph.nodes[ix].concluded_by;
        for (i, &c) in chains.iter().enumerate() {
            let mut level = indent;
            if chains.len() > 1 {
                push_indent(&mut ctx.out, level);
                let _ = writeln!(ctx.out, "- Argument {} of {}:", i + 1, chains.len());
                level += 1;
            }
            for &p in &ctx.graph.chains[c].premises {
                let node = &ctx.graph.nodes[p];
                push_indent(&mut ctx.out, level);
                if !ctx.seen.insert(p) {
                    let _ = writeln!(ctx.out, "- {b}{}{b} (see above)", node.name);
                    continue;
                }
                let expand = depth + 1 < ctx.max_depth;
                let more = !expand && !node.concluded_by.is_empty();
                let _ = writeln!(
                    ctx.out,
                    "- {b}{}{b}: {}{}",
                    node.name,
                    node.statement,
                    if more { " ..." } else { "" }
                );
                if expand {
                    walk(ctx, p, depth + 1, level + 1);
                }
            }
        }
    }

    let mut out = proposition_fmt(&graph.nodes[root], format);
    out.push('\n');
    let mut ctx = Ctx {
        graph,
        max_depth,
        format,
        seen: HashSet::from([root]),
        out,
    };
    walk(&mut ctx, root, 0, 0);
    ctx.out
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
    path_fmt(graph, from, steps, Format::Markdown)
}

/// Returns the path from `from` along `steps` in `format`.
pub fn path_fmt(graph: &Graph, from: usize, steps: &[PathStep], format: Format) -> String {
    let b = format.bold();
    let mut out = proposition_fmt(&graph.nodes[from], format);
    out.push('\n');
    let mut prev = from;
    for step in steps {
        let chain = &graph.chains[step.chain];
        let node = &graph.nodes[step.node];
        let through = if step.supports { prev } else { step.node };
        let has_others = chain.premises.iter().any(|&p| p != through);
        out.push_str("- ");
        if step.supports {
            if has_others {
                out.push_str("together with ");
                push_name_list(&mut out, graph, &chain.premises, through, format);
                out.push_str(", ");
            }
            let _ = write!(out, "supports {b}{}{b}", node.name);
        } else {
            let _ = write!(out, "follows from {b}{}{b}", node.name);
            if has_others {
                out.push_str(", together with ");
                push_name_list(&mut out, graph, &chain.premises, through, format);
            }
        }
        let _ = writeln!(out, ": {}", node.statement);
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
    consequences_fmt(graph, root, max_depth, Format::Markdown)
}

/// Returns the consequence tree of `root` in `format`.
pub fn consequences_fmt(graph: &Graph, root: usize, max_depth: usize, format: Format) -> String {
    fn walk(
        graph: &Graph,
        ix: usize,
        depth: usize,
        max_depth: usize,
        format: Format,
        seen: &mut HashSet<usize>,
        out: &mut String,
    ) {
        let b = format.bold();
        for &c in &graph.nodes[ix].premise_of {
            let chain = &graph.chains[c];
            let next = chain.conclusion;
            let node = &graph.nodes[next];
            push_indent(out, depth);
            let _ = write!(out, "- {b}{}{b}", node.name);
            if chain.premises.iter().any(|&p| p != ix) {
                out.push_str(" (with ");
                push_name_list(out, graph, &chain.premises, ix, format);
                out.push(')');
            }
            if !seen.insert(next) {
                out.push_str(" (see above)\n");
                continue;
            }
            let expand = depth + 1 < max_depth;
            let more = !expand && !node.premise_of.is_empty();
            let _ = writeln!(
                out,
                ": {}{}",
                node.statement,
                if more { " ..." } else { "" }
            );
            if expand {
                walk(graph, next, depth + 1, max_depth, format, seen, out);
            }
        }
    }

    let mut out = proposition_fmt(&graph.nodes[root], format);
    out.push('\n');
    let mut seen = HashSet::from([root]);
    walk(graph, root, 0, max_depth, format, &mut seen, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_format_omits_markdown_markers() {
        let node = Node {
            id: "n_1".into(),
            name: "TLB".into(),
            statement: "Caches translations.".into(),
            aliases: Vec::new(),
            pos: [0.0, 0.0],
            chats: Vec::new(),
            concluded_by: Vec::new(),
            premise_of: Vec::new(),
        };
        assert_eq!(
            proposition_fmt(&node, Format::Plain),
            "TLB: Caches translations."
        );
    }
}
