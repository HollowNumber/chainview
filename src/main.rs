//! The `chainview` command: opens the viewer, or with `--check` prints load
//! and search statistics without opening a window.

use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use gpui::{App, AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

use chainview::assets::{APP_ICON, Assets, TITLE_FONT};
use chainview::data::{self, Graph};
use chainview::graph_view::Regions;
use chainview::search::SearchIndex;
use chainview::ui::Fonts;
use chainview::viewer::Viewer;

const USAGE: &str = "\
usage: chainview [--check | --dump | --install-desktop | --uninstall-desktop] [PATH]

PATH may be the LearnHarness `graph` directory, its parent data directory,
or a directory containing `data/graph`. Without PATH, LH_DATA_DIR and the
desktop app's user-data directory are searched.

  --check              load the graph, print statistics and search timings, then exit
  --dump               write the entire graph as a standalone Markdown reference and exit
  --install-desktop    install the SVG icon and .desktop entry into ~/.local/share
  --uninstall-desktop  remove the installed SVG icon and .desktop entry";

fn main() -> ExitCode {
    let mut check = false;
    let mut dump = false;
    let mut install_desktop = false;
    let mut uninstall_desktop = false;
    let mut path: Option<PathBuf> = None;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            Some("--check") => check = true,
            Some("--dump") => dump = true,
            Some("--install-desktop") => install_desktop = true,
            Some("--uninstall-desktop") => uninstall_desktop = true,
            _ if path.is_none() => path = Some(PathBuf::from(arg)),
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::FAILURE;
            }
        }
    }

    if install_desktop {
        return match run_install_desktop() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("chainview: {e:#}");
                ExitCode::FAILURE
            }
        };
    }
    if uninstall_desktop {
        return match run_uninstall_desktop() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("chainview: {e:#}");
                ExitCode::FAILURE
            }
        };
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

    if dump {
        use std::io::Write as _;
        let _ = std::io::stdout()
            .lock()
            .write_all(chainview::export::dump_markdown(&graph).as_bytes());
        return ExitCode::SUCCESS;
    }
    if check {
        run_check(&graph, load_time);
        return ExitCode::SUCCESS;
    }

    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            // Fall back to the default face if the bundled title font fails to register.
            if let Err(e) = cx.text_system().add_fonts(vec![Cow::Borrowed(TITLE_FONT)]) {
                eprintln!("chainview: could not load the title font: {e:#}");
            }
            let fonts = Fonts::resolve(cx);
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
                cx.new(|cx| Viewer::new(graph, fonts, window, cx))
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

/// Prints what was loaded from `graph` and how fast searching it is.
///
/// The search benchmark replays typing: for about 20 nodes spread through
/// the graph, it queries every prefix (up to 6 characters) of the node's name
/// with whitespace removed, as a user typing that name would.
fn run_check(graph: &Graph, load_time: Duration) {
    let multi = graph.chains.iter().filter(|c| c.premises.len() > 1).count();
    let titled = graph.chats.iter().filter(|c| c.title.is_some()).count();
    println!("graph:      {}", graph.dir.display());
    println!(
        "loaded:     {} propositions, {} chains ({} multi-premise) in {:.1} ms",
        graph.nodes.len(),
        graph.chains.len(),
        multi,
        load_time.as_secs_f64() * 1000.0
    );
    println!(
        "chats:      {} ({} titled), {} propositions without a chat",
        graph.chats.len(),
        titled,
        graph.orphans.len()
    );
    for chat in &graph.chats {
        println!(
            "            {:>4}  {}",
            chat.nodes.len(),
            chat.display_title()
        );
    }
    if graph.unplaced > 0 {
        println!(
            "positions:  {} propositions had no stored position",
            graph.unplaced
        );
    }

    let start = Instant::now();
    let regions = Regions::new(graph);
    let points: usize = regions
        .regions
        .iter()
        .flat_map(|r| r.body.iter().chain(&r.halo))
        .map(Vec::len)
        .sum();
    let parts: usize = regions.regions.iter().map(|r| r.body.len()).sum();
    println!(
        "regions:    {} traced, {} parts ({} outline points) in {:.1} ms",
        regions.regions.len(),
        parts,
        points,
        start.elapsed().as_secs_f64() * 1000.0
    );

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

fn desktop_paths() -> Result<(PathBuf, PathBuf)> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("share")))
        .ok_or_else(|| anyhow!("could not determine XDG_DATA_HOME or HOME"))?;
    let icon = data
        .join("icons")
        .join("hicolor")
        .join("scalable")
        .join("apps")
        .join("chainview.svg");
    let desktop = data.join("applications").join("chainview.desktop");
    Ok((icon, desktop))
}

fn run_install_desktop() -> Result<()> {
    let (icon_path, desktop_path) = desktop_paths()?;
    let exe = std::env::current_exe().context("locating chainview executable")?;
    let exe = exe.to_string_lossy();
    let exec = if exe.contains(char::is_whitespace) {
        format!("\"{exe}\" %f")
    } else {
        format!("{exe} %f")
    };
    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=chainview\n\
         Comment=Offline, read-only viewer for LearnHarness knowledge graphs\n\
         Exec={exec}\n\
         Icon=chainview\n\
         Terminal=false\n\
         Categories=Education;Utility;\n\
         StartupWMClass=chainview\n"
    );
    if let Some(dir) = icon_path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    if let Some(dir) = desktop_path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    fs::write(&icon_path, APP_ICON).with_context(|| format!("writing {}", icon_path.display()))?;
    fs::write(&desktop_path, entry)
        .with_context(|| format!("writing {}", desktop_path.display()))?;
    println!("installed icon:    {}", icon_path.display());
    println!("installed desktop: {}", desktop_path.display());
    Ok(())
}

fn run_uninstall_desktop() -> Result<()> {
    let (icon_path, desktop_path) = desktop_paths()?;
    for path in [&icon_path, &desktop_path] {
        match fs::remove_file(path) {
            Ok(()) => println!("removed {}", path.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
        }
    }
    Ok(())
}
