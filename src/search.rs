//! Fuzzy search over node names, statements and phrasings.

use std::ops::Range;

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32String};

use crate::data::Graph;

/// A search result.
pub struct Hit {
    pub node: usize,
    /// Byte ranges of the node name that matched the query.
    pub name_ranges: Vec<Range<usize>>,
}

/// Prepared haystacks for every node in a graph.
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

    /// Returns hits for `query`, best first.
    ///
    /// Name matches are weighted above matches that only occur in the
    /// statement or phrasings. An empty query returns every node in
    /// alphabetical order.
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

/// Converts matched char indices into merged byte ranges of `text`.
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
