//! Settings and per-graph state remembered between runs.
//!
//! [`State`] is a small JSON file in the platform's state directory (see
//! [`State::default_path`]). It holds the interface settings, such as the
//! theme and sidebar width, and for each graph directory a [`GraphState`]
//! with what was open in it. Graph state refers to propositions and chats
//! by their ledger ids, never by index, so it survives the ledgers growing
//! between runs; ids that no longer exist are ignored.
//!
//! The file is advisory: a missing, unreadable or malformed file yields the
//! defaults, and a failed save loses nothing but the remembered state.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::ThemeKind;

/// Which main workspace view is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    /// Spatial graph canvas.
    #[default]
    Canvas,
    /// Structured reasoning-chains explorer.
    Chains,
    /// Side-by-side comparison of pinned propositions.
    Compare,
}

/// Everything remembered between runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The theme last chosen, or `None` to follow the system appearance.
    pub theme: Option<ThemeKind>,
    /// Whether the sidebar is shown.
    pub sidebar_open: bool,
    /// Width of the sidebar, in pixels at a scale of 1.
    pub sidebar_width: f32,
    /// Width of the detail card, in pixels at a scale of 1.
    pub detail_width: f32,
    /// Whether chat regions are drawn on the canvas.
    pub show_regions: bool,
    /// Whether unrelated nodes and edges are hidden while a selection or search is active.
    pub focus_mode: bool,
    /// Whether clipboard copies emit plain text instead of Markdown.
    pub plain_copy: bool,
    /// Active workspace view.
    pub view_mode: ViewMode,
    /// How many chain steps the derivation tree follows.
    pub trace_depth: usize,
    /// Interface scale, 1 for the default size.
    pub ui_scale: f32,
    /// State per graph, keyed by the graph directory's path.
    pub graphs: BTreeMap<String, GraphState>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            theme: None,
            sidebar_open: true,
            sidebar_width: 320.0,
            detail_width: 380.0,
            show_regions: true,
            focus_mode: false,
            plain_copy: false,
            view_mode: ViewMode::Canvas,
            trace_depth: 4,
            ui_scale: 1.0,
            graphs: BTreeMap::new(),
        }
    }
}

/// What was open in one graph.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphState {
    /// Ledger id of the selected proposition.
    pub selected: Option<String>,
    /// Ids of the sidebar groups that were expanded: chat ids, plus
    /// [`GraphState::ORPHANS`] for propositions without a chat. `None` until
    /// the user first expands or collapses a group, so new graphs get the
    /// default layout.
    pub expanded: Option<Vec<String>>,
    /// Ledger ids of the pinned propositions, in the order they were pinned.
    pub pins: Vec<String>,
}

impl GraphState {
    /// The group id that stands for propositions without a chat.
    pub const ORPHANS: &'static str = "";
}

impl State {
    /// Returns where the state file lives on this platform, or `None` if no
    /// home or state directory can be determined.
    ///
    /// This is `$XDG_STATE_HOME/chainview/state.json`, falling back to
    /// `~/.local/state/chainview/state.json`; on Windows,
    /// `%LOCALAPPDATA%\chainview\state.json`.
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state"))
            })?;
        Some(base.join("chainview").join("state.json"))
    }

    /// Reads the state file at `path`.
    ///
    /// Returns the defaults if the file is missing, unreadable or not valid
    /// state. Fields missing from the file take their default values, so
    /// files written by older versions still load.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::state::State;
    ///
    /// let state = State::load(std::path::Path::new("/nonexistent/state.json"));
    /// assert_eq!(state, State::default());
    /// ```
    pub fn load(path: &Path) -> Self {
        fs::read(path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    /// Writes the state to `path`, creating its directory if needed.
    ///
    /// The file is written to a temporary name first and then renamed over
    /// the old one, so a crash mid-write leaves the previous state intact.
    ///
    /// # Errors
    ///
    /// Returns an error if the directory cannot be created or the file
    /// cannot be written or renamed, for example because of permissions.
    ///
    /// # Examples
    ///
    /// ```
    /// use chainview::state::State;
    ///
    /// let dir = std::env::temp_dir().join(format!("chainview-state-doc-{}", std::process::id()));
    /// let path = dir.join("nested").join("state.json");
    ///
    /// let mut state = State::default();
    /// state.sidebar_width = 420.0;
    /// state.graph_mut(std::path::Path::new("/data/graph")).selected = Some("n_1".into());
    /// state.save(&path)?;
    ///
    /// assert_eq!(State::load(&path), state);
    /// # std::fs::remove_dir_all(&dir)?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }

    /// Returns the state of the graph in `dir`, or the defaults if there is
    /// none yet.
    pub fn graph(&self, dir: &Path) -> GraphState {
        self.graphs.get(&key(dir)).cloned().unwrap_or_default()
    }

    /// Returns the state of the graph in `dir` for changing, creating it if
    /// needed.
    pub fn graph_mut(&mut self, dir: &Path) -> &mut GraphState {
        self.graphs.entry(key(dir)).or_default()
    }
}

fn key(dir: &Path) -> String {
    // Canonicalize so relative and absolute paths share the same entry.
    dir.canonicalize()
        .unwrap_or_else(|_| dir.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_take_defaults() {
        let state: State = serde_json::from_str(r#"{"sidebar_width": 500}"#).unwrap();
        assert_eq!(state.sidebar_width, 500.0);
        assert!(state.sidebar_open);
        assert_eq!(state.trace_depth, 4);
    }

    #[test]
    fn theme_round_trips_as_a_name() {
        let state = State {
            theme: Some(ThemeKind::Latte),
            ..State::default()
        };
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains(r#""theme":"latte""#), "{json}");
        assert_eq!(serde_json::from_str::<State>(&json).unwrap(), state);
    }
}
