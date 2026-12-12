//! Fuzzy search over node names, statements and phrasings.
//!
//! A [`SearchIndex`] holds every node's text pre-converted to the UTF-32 form
//! the [`nucleo_matcher`] crate scores against, so each keystroke only pays
//! for matching, not for conversion. Each node has two haystacks: its name
//! alone, and its name, statement and phrasings joined together. A match in
//! the name is weighted above one that only occurs in the longer text, which
//! keeps short, exact labels at the top of the results.

use std::ops::Range;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32String};

use crate::data::Graph;

/// A search result.
pub struct Hit {
    /// Index into [`Graph::nodes`] of the matching node.
    pub node: usize,
    /// Byte ranges of the node's name that matched the query, sorted and
    /// non-overlapping. Empty if only the statement or a phrasing matched.
    pub name_ranges: Vec<Range<usize>>,
}

/// Prepared haystacks for every node in a graph.
///
/// The index stores node indices, not text references, so it must be
/// queried with the same [`Graph`] it was built from.
pub struct SearchIndex {
    names: Vec<Utf32String>,
    full: Vec<Utf32String>,
    alphabetical: Vec<usize>,
    matcher: Matcher,
    indices: Vec<u32>,
}

/// Maximum number of hits returned for a non-empty query.
pub const MAX_HITS: usize = 300;

impl SearchIndex {
    /// Builds the index for every node in `graph`.
    ///
    /// This copies all node text once, converted to UTF-32, and sorts the
    /// nodes by name for the empty query.
    pub fn new(graph: &Graph) -> Self {
        let names = graph
            .nodes
            .iter()
            .map(|n| Utf32String::from(n.name.as_str()))
            .collect();
        let full = graph
            .nodes
            .iter()
            .map(|n| {
                let mut s = String::with_capacity(n.name.len() + n.statement.len() + 64);
                s.push_str(&n.name);
                s.push_str(" | ");
                s.push_str(&n.statement);
                for alias in &n.aliases {
                    s.push_str(" | ");
                    s.push_str(alias);
                }
                Utf32String::from(s.as_str())
            })
            .collect();
        let mut alphabetical: Vec<usize> = (0..graph.nodes.len()).collect();
        alphabetical.sort_by_cached_key(|&ix| graph.nodes[ix].name.to_lowercase());
        Self {
            names,
            full,
            alphabetical,
            matcher: Matcher::new(Config::DEFAULT),
            indices: Vec::new(),
        }
    }

    /// Returns the nodes of `graph` that match `query`, best first.
    ///
    /// Matching is fuzzy and smart-case: the query's characters must appear
    /// in order but not necessarily adjacent, and the match ignores case
    /// unless the query contains an uppercase letter. A match in a node's
    /// name scores 1.5 times a match in its statement or phrasings. Ties are
    /// broken in favor of shorter names. At most [`MAX_HITS`] hits are
    /// returned.
    ///
    /// A blank `query` instead returns every node, sorted case-insensitively
    /// by name, with no limit.
    ///
    /// This scans every node, so it costs `O(n)` matcher calls per query.
    ///
    /// # Examples
    ///
    /// ```
    /// # use std::fs;
    /// use chainview::data::Graph;
    /// use chainview::search::SearchIndex;
    ///
    /// # let dir = std::env::temp_dir().join(format!("chainview-search-doc-{}", std::process::id()));
    /// # fs::create_dir_all(&dir)?;
    /// # fs::write(dir.join("nodes.jsonl"), concat!(
    /// #     r#"{"id":"n_1","name":"Page table","statement":"Maps virtual pages to frames"}"#, "\n",
    /// #     r#"{"id":"n_2","name":"Interrupt","statement":"Hands control to the kernel"}"#, "\n",
    /// # ))?;
    /// let graph = Graph::load(&dir)?;
    /// let mut index = SearchIndex::new(&graph);
    ///
    /// let hits = index.query(&graph, "pgtbl");
    /// assert_eq!(hits.len(), 1);
    /// assert_eq!(graph.nodes[hits[0].node].name, "Page table");
    ///
    /// // A statement-only match is found, but highlights nothing in the name.
    /// let hits = index.query(&graph, "kernel");
    /// assert_eq!(graph.nodes[hits[0].node].name, "Interrupt");
    /// assert!(hits[0].name_ranges.is_empty());
    ///
    /// // A blank query lists everything alphabetically.
    /// let names: Vec<_> = index.query(&graph, " ").iter().map(|h| &graph.nodes[h.node].name).collect();
    /// assert_eq!(names, ["Interrupt", "Page table"]);
    /// # fs::remove_dir_all(&dir)?;
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn query(&mut self, graph: &Graph, query: &str) -> Vec<Hit> {
        if query.trim().is_empty() {
            return self
                .alphabetical
                .iter()
                .map(|&node| Hit {
                    node,
                    name_ranges: Vec::new(),
                })
                .collect();
        }

        let pattern = Pattern::parse(query, CaseMatching::Smart, Normalization::Smart);
        let mut scored: Vec<(u32, usize)> = Vec::new();
        for ix in 0..self.names.len() {
            let name = pattern
                .score(self.names[ix].slice(..), &mut self.matcher)
                .map(|s| s.saturating_mul(3) / 2);
            let full = pattern.score(self.full[ix].slice(..), &mut self.matcher);
            if let Some(score) = name.max(full) {
                scored.push((score, ix));
            }
        }
        scored.sort_unstable_by(|a, b| {
            b.0.cmp(&a.0).then_with(|| {
                graph.nodes[a.1]
                    .name
                    .len()
                    .cmp(&graph.nodes[b.1].name.len())
            })
        });
        scored.truncate(MAX_HITS);

        scored
            .into_iter()
            .map(|(_, node)| {
                self.indices.clear();
                let name_ranges = if pattern
                    .indices(
                        self.names[node].slice(..),
                        &mut self.matcher,
                        &mut self.indices,
                    )
                    .is_some()
                {
                    char_indices_to_ranges(&graph.nodes[node].name, &mut self.indices)
                } else {
                    Vec::new()
                };
                Hit { node, name_ranges }
            })
            .collect()
    }
}

/// Converts the char indices nucleo reports for a match into byte ranges of
/// `text`, merging adjacent characters into one range.
///
/// Sorts `indices` in place. Indices past the end of `text` are ignored.
fn char_indices_to_ranges(text: &str, indices: &mut [u32]) -> Vec<Range<usize>> {
    indices.sort_unstable();
    let offsets: Vec<(usize, usize)> = text
        .char_indices()
        .map(|(start, c)| (start, start + c.len_utf8()))
        .collect();
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for &ci in indices.iter() {
        let Some(&(start, end)) = offsets.get(ci as usize) else {
            continue;
        };
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_merge_and_respect_utf8() {
        let mut idx = vec![2, 0, 1];
        assert_eq!(char_indices_to_ranges("\u{e6}bc", &mut idx), vec![0..4]);
        let mut idx = vec![0, 2];
        assert_eq!(char_indices_to_ranges("abc", &mut idx), vec![0..1, 2..3]);
    }
}
