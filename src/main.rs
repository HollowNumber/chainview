//! Offline viewer for LearnHarness knowledge graphs.

mod data;
mod graph_view;
mod search;
mod theme;
mod viewer;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use gpui::{App, AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

use data::Graph;
use search::SearchIndex;
use viewer::Viewer;

const USAGE: &str = "\
usage: chainview [--check] [PATH]

PATH may be the LearnHarness `graph` directory, its parent data directory,
or a directory containing `data/graph`. Without PATH, LH_DATA_DIR and the
desktop app's user-data directory are searched.

  --check   load the graph, print statistics and search timings, then exit";

fn main() -> ExitCode {
    let mut check = false;
    let mut path: Option<PathBuf> = None;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            Some("--check") => check = true,
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            }
        }
    }

    let dir = match data::resolve_dir(path.as_deref()) {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("chainview: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    let start = Instant::now();
    let graph = match Graph::load(&dir) {
        Ok(graph) => graph,
        Err(e) => {
            eprintln!("chainview: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    let load_time = start.elapsed();

    if check {
        run_check(&graph, load_time);
        return ExitCode::SUCCESS;
    }

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1480.0), px(920.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("chainview".into()),
                ..Default::default()
            }),
            app_id: Some("chainview".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| Viewer::new(graph, window, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opened.await {
                eprintln!("chainview: could not open window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

fn run_check(graph: &Graph, load_time: std::time::Duration) {
    let multi = graph.chains.iter().filter(|c| c.premises.len() > 1).count();
    println!("graph:      {}", graph.dir.display());
    println!(
        "loaded:     {} propositions, {} chains ({} multi-premise) in {:.1} ms",
        graph.nodes.len(),
        graph.chains.len(),
        multi,
        load_time.as_secs_f64() * 1000.0
    );
    if graph.unplaced > 0 {
        println!(
            "positions:  {} propositions had no stored position",
            graph.unplaced
        );
    }

    let start = Instant::now();
    let mut index = SearchIndex::new(graph);
    println!(
        "index:      built in {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );

    let mut probes: Vec<String> = Vec::new();
    for node in graph.nodes.iter().step_by((graph.nodes.len() / 20).max(1)) {
        let mut q = String::new();
        for (i, c) in node.name.chars().filter(|c| !c.is_whitespace()).enumerate() {
            if i >= 6 {
                break;
            }
            q.push(c);
            probes.push(q.clone());
        }
    }
    if probes.is_empty() {
        return;
    }
    let mut worst = 0.0f64;
    let mut total = 0.0f64;
    for q in &probes {
        let start = Instant::now();
        let hits = index.query(graph, q);
        std::hint::black_box(hits);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        worst = worst.max(ms);
        total += ms;
    }
    println!(
        "search:     {} keystroke queries, mean {:.2} ms, worst {:.2} ms",
        probes.len(),
        total / probes.len() as f64,
        worst
    );
}
