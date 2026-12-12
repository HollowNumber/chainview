//! Offline, read-only viewer for LearnHarness knowledge graphs.
//!
//! LearnHarness builds a graph of *propositions* (short claims with a name
//! and a statement) connected by *chains* (reasoning steps from one or more
//! premises to a conclusion), extracted from the user's study chats. This
//! crate reads that graph straight from the app's ledger files and shows it
//! with the layout LearnHarness saved, the reasoning around any proposition,
//! and a fuzzy search over all of them. It has no network code and never
//! writes to the ledgers.
//!
//! The crate is split along the path from disk to screen:
//!
//! - [`data`] finds and merges the ledgers into a [`data::Graph`].
//! - [`search`] indexes the graph's text for fuzzy search.
//! - [`export`] renders propositions and derivations as Markdown for the
//!   clipboard.
//! - [`graph_view`] holds the camera, the selection highlight and the canvas
//!   painter.
//! - [`state`] remembers settings and what was open between runs.
//! - [`viewer`] is the window: state, input handling and the panels around
//!   the canvas.
//! - [`theme`], [`ui`] and [`assets`] supply the colors, shared widgets,
//!   icons and fonts the panels are built from.
//!
//! The `chainview` binary wires these together; see its `--help`.

#![warn(missing_docs)]

pub mod assets;
pub mod data;
pub mod export;
pub mod graph_view;
pub mod search;
pub mod state;
pub mod theme;
pub mod ui;
pub mod viewer;
