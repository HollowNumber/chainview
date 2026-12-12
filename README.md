# chainview

Offline, read-only viewer for LearnHarness knowledge graphs. It reads the
graph ledgers directly and shows the saved layout, the reasoning chains and a
fuzzy search over every proposition, grouped by the chat each one came from.
It has no network code.

## Build

Arch:

```sh
sudo pacman -S --needed vulkan-icd-loader libxkbcommon wayland fontconfig
cargo build --release
```

A Vulkan driver for the GPU is also required (`vulkan-radeon` for AMD,
`vulkan-intel` for Intel). The crate builds on nightly Rust, which
`rust-toolchain.toml` selects, because gpui uses unstable library features.

## Run

```sh
chainview [PATH]
chainview --check [PATH]
```

`PATH` may be the `graph` directory, the data directory containing it, or a
directory containing `data/graph`. Without `PATH`, `LH_DATA_DIR` and the
desktop app's data directory (`~/.config/LearnHarness/data/graph`,
`%APPDATA%\LearnHarness\data\graph`) are tried.

`--check` loads the graph, prints counts, the chats and their sizes, region
and search timings, and exits.

Only `nodes.jsonl`, `chains.jsonl` and `positions.json` are read from the
graph directory, plus the titles of the chats they mention, from
`../chats/<chat id>.json`. To view a graph from another machine, copy those
three files into a directory and pass it as `PATH`; copy the chat files into
a `chats` directory next to or inside it to keep the chat titles. Without
them, chats are shown by id.

## Keys

| Key                  | Action                                  |
|----------------------|-----------------------------------------|
| type anywhere        | search                                  |
| `ctrl-k` / `ctrl-f`  | focus search, next keystroke replaces   |
| `up` / `down`        | move through the list                   |
| `left` / `right`     | collapse / expand a chat in the list    |
| `enter`              | open result or toggle chat; in the graph, frame the selection |
| `esc`                | clear search, then leave it; in the graph, deselect |
| `alt-left` / `alt-right` | back / forward                      |
| `backspace`          | back (outside search)                   |
| `ctrl-0`             | fit the whole graph                     |
| `ctrl-=` / `ctrl--`  | zoom in / out                           |
| `ctrl-b`             | show / hide the sidebar                 |
| `ctrl-g`             | show / hide chat regions                |
| `ctrl-t`             | switch between Catppuccin Frappé and Latte |
| `?`                  | show / hide the shortcut card (outside search) |
| arrows               | pan (outside search)                    |
| drag, wheel          | pan, zoom                               |
| two-finger scroll    | pan                                     |
| click                | select; on empty canvas, deselect       |
| double-click         | select and frame                        |
| drag sidebar edge    | resize the sidebar; double-click resets |

## Chats

The sidebar groups propositions under the title of each chat that asserted
them. On the canvas, every chat with at least three propositions is drawn as
a colored blob around the propositions it introduced, labeled with its title
when zoomed out. As in LearnHarness, a proposition belongs to the blob of the
first chat that asserted it, and each chat's color is derived from its id, so
it matches the color LearnHarness gives the same chat.

## Colors

The theme follows the system's light or dark setting at startup: Catppuccin
Latte for light, Frappé for dark. `ctrl-t` or the toolbar switches.

The selected proposition is orange. Its derivation, down to the depth set in
the detail card, is blue. Conclusions it directly supports are green.
Everything else, chat blobs included, fades back while something is
selected; deselect to bring it all back.

## Fonts

Titles use CMU Serif Bold, bundled under the SIL Open Font License (see
`assets/fonts/OFL.txt`). The interface uses JetBrains Mono when installed.
