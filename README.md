# chainview

Offline, read-only viewer for LearnHarness knowledge graphs. It reads the
graph ledgers directly and shows the saved layout, the reasoning chains and a
fuzzy search over every proposition. It has no network code.

## Build

Arch:

```sh
sudo pacman -S --needed vulkan-icd-loader libxkbcommon wayland fontconfig
cargo build --release
```

A Vulkan driver for the GPU is also required (`vulkan-radeon` for AMD,
`vulkan-intel` for Intel).

## Run

```sh
chainview [PATH]
chainview --check [PATH]
```

`PATH` may be the `graph` directory, the data directory containing it, or a
directory containing `data/graph`. Without `PATH`, `LH_DATA_DIR` and the
desktop app's data directory (`~/.config/LearnHarness/data/graph`,
`%APPDATA%\LearnHarness\data\graph`) are tried.

`--check` loads the graph, prints counts and search timings, and exits.

Only `nodes.jsonl`, `chains.jsonl` and `positions.json` are read. To view a
graph from another machine, copy those three files into a directory and pass
it as `PATH`.

## Keys

| Key                  | Action                                  |
|----------------------|-----------------------------------------|
| type anywhere        | search                                  |
| `ctrl-k` / `ctrl-f`  | focus search, next keystroke replaces   |
| `up` / `down`        | move through results                    |
| `enter`              | open result; in the graph, frame it     |
| `esc`                | clear search, then leave it             |
| `alt-left` / `alt-right` | back / forward                      |
| `backspace`          | back (outside search)                   |
| `ctrl-0`             | fit the whole graph                     |
| `ctrl-=` / `ctrl--`  | zoom in / out                           |
| arrows               | pan (outside search)                    |
| drag, wheel          | pan, zoom                               |
| two-finger scroll    | pan                                     |
| double-click         | select and frame                        |

## Colors

The selected proposition is orange. Its derivation, down to the depth set in
the side panel, is blue. Conclusions it directly supports are green.
