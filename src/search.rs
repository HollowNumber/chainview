//! Fuzzy search over node names, statements and phrasings.
//!
//! A [`SearchIndex`] holds every node's text pre-converted to the UTF-32 form
//! the [`nucleo_matcher`] crate scores against, so each keystroke only pays
//! for matching, not for conversion. Each node has two haystacks: its name
//! alone, and its name, statement and phrasings joined together. A match in
//! the name is weighted above one that only occurs in the longer text, which
//! keeps short, exact labels at the top of the results.
//!
//! Queries are parsed by [`parse_query`] first, which adds two forms to
//! nucleo's own syntax: `in:<chat>` limits results to matching chats, and
//! `"..."` matches a phrase exactly.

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
    /// Byte ranges of the node's statement that matched the query, like
    /// `name_ranges`. Empty if the query does not match the statement alone.
    pub statement_ranges: Vec<Range<usize>>,
    /// The phrasing that matched, as an index into
    /// [`Node::aliases`](crate::data::Node::aliases) with the matched byte
    /// ranges, when neither the name nor the statement matched by itself.
    pub alias: Option<(usize, Vec<Range<usize>>)>,
}

/// Prepared haystacks for every node in a graph.
///
/// The index stores node indices, not text references, so it must be
/// queried with the same [`Graph`] it was built from.
pub struct SearchIndex {
    names: Vec<Utf32String>,
    statements: Vec<Utf32String>,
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
        let statements = graph
            .nodes
            .iter()
            .map(|n| Utf32String::from(n.statement.as_str()))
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
            statements,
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
    /// returned. Each hit records where the query matched, for highlighting.
    ///
    /// The query is first split by [`parse_query`]: `in:` terms keep only
    /// nodes with a chat whose title contains one of them (ignoring case),
    /// and quoted phrases must match exactly. A query with nothing left to
    /// match returns every allowed node, sorted case-insensitively by name,
    /// with no limit.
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
    /// // A statement-only match is found, and highlighted in the statement.
    /// let hits = index.query(&graph, "kernel");
    /// assert_eq!(graph.nodes[hits[0].node].name, "Interrupt");
    /// assert!(hits[0].name_ranges.is_empty());
    /// assert_eq!(hits[0].statement_ranges, [21..27]);
    ///
    /// // A blank query lists everything alphabetically.
    /// let names: Vec<_> = index.query(&graph, " ").iter().map(|h| &graph.nodes[h.node].name).collect();
    /// assert_eq!(names, ["Interrupt", "Page table"]);
    /// # fs::remove_dir_all(&dir)?;
    /// # Ok::<(), anyhow::Error>(())
    /// ```
    pub fn query(&mut self, graph: &Graph, query: &str) -> Vec<Hit> {
        let parsed = parse_query(query);
        let allowed = |ix: usize| {
            parsed.chats.is_empty()
                || graph.nodes[ix].chats.iter().any(|&c| {
                    let title = graph.chats[c].display_title().to_lowercase();
                    parsed.chats.iter().any(|f| title.contains(f.as_str()))
                })
        };
        if parsed.pattern.trim().is_empty() {
            return self
                .alphabetical
                .iter()
                .copied()
                .filter(|&ix| allowed(ix))
                .map(|node| Hit {
                    node,
                    name_ranges: Vec::new(),
                    statement_ranges: Vec::new(),
                    alias: None,
                })
                .collect();
        }

        let pattern = Pattern::parse(&parsed.pattern, CaseMatching::Smart, Normalization::Smart);
        let mut scored: Vec<(u32, usize)> = Vec::new();
        for ix in 0..self.names.len() {
            if !allowed(ix) {
                continue;
            }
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
                let n = &graph.nodes[node];
                let (m, ix) = (&mut self.matcher, &mut self.indices);
                let name_ranges =
                    match_ranges(&pattern, self.names[node].slice(..), &n.name, m, ix);
                let statement_ranges = match_ranges(
                    &pattern,
                    self.statements[node].slice(..),
                    &n.statement,
                    m,
                    ix,
                );
                // Phrasings are only searched for display when nothing else
                // explains the hit, which keeps this to the rare case where
                // a synonym is what the user typed.
                let alias = if name_ranges.is_empty() && statement_ranges.is_empty() {
                    n.aliases.iter().enumerate().find_map(|(i, a)| {
                        let haystack = Utf32String::from(a.as_str());
                        let r = match_ranges(&pattern, haystack.slice(..), a, m, ix);
                        (!r.is_empty()).then_some((i, r))
                    })
                } else {
                    None
                };
                Hit {
                    node,
                    name_ranges,
                    statement_ranges,
                    alias,
                }
            })
            .collect()
    }
}

/// A search query split into the text to match and its chat filters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    /// The text to match, in nucleo's pattern syntax.
    pub pattern: String,
    /// Chat filters from `in:` terms, lowercased.
    pub chats: Vec<String>,
}

/// Splits a search box query into the text to match and chat filters.
///
/// Terms are separated by whitespace outside double quotes:
///
/// - `in:<text>` or `in:"<text>"` becomes a chat filter.
/// - `"<phrase>"` becomes an exact, case-insensitive substring match for the
///   whole phrase (nucleo's `'` form with escaped spaces); `!"<phrase>"`
///   excludes it.
/// - Everything else is passed to nucleo as written, so its own syntax
///   still works: `'word` exact, `^prefix`, `suffix$`, `!exclude`.
///
/// An unterminated quote runs to the end of the query.
///
/// # Examples
///
/// ```
/// use chainview::search::parse_query;
///
/// let q = parse_query(r#"in:sched "round robin" quantum"#);
/// assert_eq!(q.chats, ["sched"]);
/// assert_eq!(q.pattern, r"'round\ robin quantum");
///
/// let q = parse_query(r#"in:"Page Tables" !"huge page"#);
/// assert_eq!(q.chats, ["page tables"]);
/// assert_eq!(q.pattern, r"!'huge\ page");
/// ```
pub fn parse_query(raw: &str) -> Query {
    let mut query = Query::default();
    let mut parts: Vec<String> = Vec::new();
    let mut chars = raw.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        // Read one term, keeping track of whether any of it was quoted.
        let mut prefix = String::new();
        let mut quoted: Option<String> = None;
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            chars.next();
            if c == '"' {
                let mut phrase = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    phrase.push(c);
                }
                quoted.get_or_insert_default().push_str(&phrase);
            } else if quoted.is_some() {
                // Text right after a closing quote belongs to the phrase.
                quoted.get_or_insert_default().push(c);
            } else {
                prefix.push(c);
            }
        }
        if let Some(chat) = prefix.strip_prefix("in:") {
            let chat = format!("{chat}{}", quoted.unwrap_or_default());
            if !chat.trim().is_empty() {
                query.chats.push(chat.trim().to_lowercase());
            }
            continue;
        }
        match quoted {
            Some(phrase) if !phrase.trim().is_empty() => {
                let escaped = phrase.split_whitespace().collect::<Vec<_>>().join("\\ ");
                let negate = if prefix == "!" { "!" } else { "" };
                parts.push(format!("{negate}'{escaped}"));
            }
            Some(_) => {}
            None => parts.push(prefix),
        }
    }
    query.pattern = parts.join(" ");
    query
}

/// Returns the byte ranges of `text` where `pattern` matches its prepared
/// form `haystack`, or an empty vector if it does not match. `indices` is
/// scratch space, cleared first.
fn match_ranges(
    pattern: &Pattern,
    haystack: nucleo_matcher::Utf32Str<'_>,
    text: &str,
    matcher: &mut Matcher,
    indices: &mut Vec<u32>,
) -> Vec<Range<usize>> {
    indices.clear();
    if pattern.indices(haystack, matcher, indices).is_some() {
        char_indices_to_ranges(text, indices)
    } else {
        Vec::new()
    }
}

/// Returns `text` trimmed so the first of `ranges` stays visible in a
/// one-line preview, with `ranges` shifted to match.
///
/// If the first match starts more than `lead` characters in, the text is
/// cut at a word boundary shortly before it and prefixed with an ellipsis
/// (`\u{2026}`). Otherwise `text` is returned whole. The end is left for the
/// caller to truncate.
///
/// # Examples
///
/// ```
/// use chainview::search::snippet;
///
/// let text = "A trap hands control to the kernel at a fixed entry point";
/// let start = text.find("kernel").unwrap();
/// let (s, r) = snippet(text, &[start..start + 6], 12);
/// assert_eq!(s, "\u{2026}to the kernel at a fixed entry point");
/// assert_eq!(&s[r[0].clone()], "kernel");
///
/// // A match near the start needs no trimming.
/// let (s, r) = snippet(text, &[2..6], 12);
/// assert_eq!((s.as_str(), r), (text, vec![2..6]));
/// ```
pub fn snippet(text: &str, ranges: &[Range<usize>], lead: usize) -> (String, Vec<Range<usize>>) {
    let Some(first) = ranges.first() else {
        return (text.to_string(), Vec::new());
    };
    let chars_before = text[..first.start].chars().count();
    if chars_before <= lead {
        return (text.to_string(), ranges.to_vec());
    }
    // Back up `lead` characters from the match, then forward to the next
    // word start, so the preview does not open mid-word.
    let back = text[..first.start]
        .char_indices()
        .nth(chars_before - lead)
        .map_or(0, |(i, _)| i);
    let cut = text[back..first.start]
        .find(char::is_whitespace)
        .map_or(back, |i| back + i + 1);
    let ellipsis = "\u{2026}";
    let shift = |r: &Range<usize>| r.start - cut + ellipsis.len()..r.end - cut + ellipsis.len();
    let out = format!("{ellipsis}{}", &text[cut..]);
    (
        out,
        ranges
            .iter()
            .filter(|r| r.start >= cut)
            .map(shift)
            .collect(),
    )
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
    fn quoted_phrase_matches_only_adjacent_words() {
        let pattern = Pattern::parse(
            &parse_query("\"page table\"").pattern,
            CaseMatching::Smart,
            Normalization::Smart,
        );
        let mut matcher = Matcher::new(Config::DEFAULT);
        let mut score = |text: &str| {
            let haystack = Utf32String::from(text);
            pattern.score(haystack.slice(..), &mut matcher)
        };
        assert!(score("a two-level page table").is_some());
        assert!(score("page frames and a table").is_none());
    }

    #[test]
    fn empty_filters_and_phrases_are_dropped() {
        assert_eq!(parse_query("in: \"\" kernel").pattern, "kernel");
        assert!(parse_query("in: \"\" kernel").chats.is_empty());
    }

    #[test]
    fn ranges_merge_and_respect_utf8() {
        let mut idx = vec![2, 0, 1];
        assert_eq!(char_indices_to_ranges("\u{e6}bc", &mut idx), vec![0..4]);
        let mut idx = vec![0, 2];
        assert_eq!(char_indices_to_ranges("abc", &mut idx), vec![0..1, 2..3]);
    }
}
