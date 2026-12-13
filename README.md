<p align="center">
  <img src="assets/icon.svg" width="96" height="96" alt="chainview logo">
</p>

# chainview

> [!WARNING]
> **This is AI slop.** Nearly all of the code, documentation and CI here was
> written by an AI coding assistant (Claude), steered and tested by a human.
> Read the code before relying on it.

Offline, read-only viewer for LearnHarness knowledge graphs. It shows the
saved layout, the reasoning chains around each proposition, and a fuzzy
search over every proposition, grouped by the chat it came from.

Built for looking things up fast, for example during an open-book exam:

- Search matches names, statements and alternative phrasings, shows the
  matching part of each statement, and can be narrowed to a chat or an
  exact phrase.
- The number keys walk from a proposition to its premises and conclusions.
- `ctrl-r` finds the chain of reasoning between two propositions.
- `ctrl-d` pins a proposition to the top of the sidebar, kept between runs.
- `ctrl-c` copies a proposition, `ctrl-shift-c` its derivation, as
  Markdown ready to paste into an answer.

## Install

### With Cargo (from git)

`chainview` requires the pinned nightly toolchain in `rust-toolchain.toml` (`gpui` uses unstable `std` items). Install the toolchain once, then install directly from GitHub:

```sh
rustup toolchain install nightly-2026-11-11
cargo +nightly-2026-11-11 install --git https://github.com/HollowNumber/chainview --locked
```

On Linux, register the bundled SVG icon and `.desktop` launcher entry so app launchers and Wayland/X11 docks show the icon:

```sh
chainview --install-desktop
```

### Prebuilt archive

Download the archive for x86_64 Linux from the
[releases page](https://github.com/HollowNumber/chainview/releases), unpack
it and run `chainview`. It needs the Vulkan loader and a Vulkan driver for
the GPU, `libxkbcommon`, `fontconfig`, and Wayland or X11.

## Build

`rust-toolchain.toml` pins the nightly Rust that gpui requires; rustup
installs it on the first build.

Arch:

```sh
sudo pacman -S --needed vulkan-icd-loader libxkbcommon wayland fontconfig
cargo build --release
```

Debian and Ubuntu:

```sh
sudo apt install pkg-config libfontconfig-dev libfreetype-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-xcb-dev libxcb1-dev libvulkan-dev
cargo build --release
```

Also install the Vulkan driver for the GPU: `vulkan-radeon` or
`vulkan-intel` on Arch, `mesa-vulkan-drivers` on Debian and Ubuntu.

## Run

```sh
chainview [PATH]
chainview --check [PATH]
chainview --dump [PATH] > notes.md
```

`PATH` is the `graph` directory, the data directory containing it, or a
directory containing `data/graph`. By default chainview looks in
`$LH_DATA_DIR`, then in the desktop app's data directory
(`~/.config/LearnHarness/data/graph`, `%APPDATA%\LearnHarness\data\graph`).

The theme (once switched), text size, sidebar, region and depth settings, and each
graph's pins, last selection and expanded chats are remembered between runs in
`$XDG_STATE_HOME/chainview/state.json` (by default
`~/.local/state/chainview/state.json`; `%LOCALAPPDATA%\chainview` on
Windows).

`--check` prints what was loaded (propositions, chains, chats) with load,
region and search timings, and exits.

chainview reads `nodes.jsonl`, `chains.jsonl` and `positions.json` from the
graph directory, and chat titles from `../chats/<chat id>.json`. To view a
graph from another machine, copy those three files into a directory and pass
it as `PATH`; add the chat files in a `chats` directory beside or inside it
to get chat titles, which otherwise fall back to chat ids.

## Search

Search is fuzzy: the typed characters must appear in order, not
necessarily together, and case is ignored unless the query has a capital
letter. Words can be combined, and these forms narrow a search:

| Form              | Matches                                          |
|-------------------|--------------------------------------------------|
| `in:sched`        | only propositions from chats whose title contains "sched"; `in:"two words"` for spaces; several `in:` terms widen |
| `in:pinned`       | only pinned propositions                         |
| `"round robin"`   | the exact phrase                                 |
| `'word`           | the exact word                                   |
| `^word` / `word$` | names or statements starting / ending with it   |
| `!word`           | excludes matches containing it                   |

`in:` on its own lists every proposition in the matching chats.

## Keys

| Key                      | Action                                        |
|--------------------------|-----------------------------------------------|
| type anywhere            | search                                        |
| `ctrl-k` / `ctrl-f`      | focus search; the next keystroke replaces it  |
| `ctrl-v`                 | paste into search (works from anywhere)       |
| `ctrl-m` / `ctrl-e`      | toggle Chains view / side-by-side Compare view |
| `up` / `down`            | move through the list or Chains view          |
| `left` / `right`         | collapse / expand chat or chain; move caret while typing |
| `enter`                  | open result or toggle group; on the canvas, frame the selection |
| `shift-enter`            | frame the entire highlighted derivation       |
| `j` / `k`, `[` / `]`     | scroll the detail card / switch detail tabs   |
| `esc`                    | close shortcuts, clear search, hide path, or deselect |
| `alt-left` / `alt-right` | back / forward                                |
| `1`-`9`                  | jump to the numbered premise or conclusion, on the canvas |
| `alt-1`-`alt-9`          | the same, from anywhere                       |
| `ctrl-1`-`ctrl-9`        | jump to a pinned proposition, from anywhere   |
| `ctrl-r`                 | find the path to another proposition (prefers directed) |
| `ctrl-d`                 | pin or unpin the selected proposition         |
| `ctrl-h`                 | focus mode: hide unrelated nodes and edges    |
| `ctrl-c`                 | copy the selected proposition                 |
| `ctrl-shift-c`           | copy its derivation                           |
| `ctrl-shift-m`           | toggle Markdown / plain-text clipboard copy   |
| `f5`                     | reload from LearnHarness (also live-updates automatically) |
| `backspace`              | back, on the canvas                           |
| `ctrl-0`                 | fit the whole graph                           |
| `ctrl-=` / `ctrl--`      | zoom in / out                                 |
| `ctrl-shift-=` / `ctrl-shift--` | larger / smaller interface text; `ctrl-shift-0` resets |
| `ctrl-b`                 | toggle the sidebar                            |
| `ctrl-g`                 | toggle chat regions                           |
| `ctrl-t`                 | switch between Catppuccin Frappé and Latte    |
| `?`                      | toggle the shortcut overlay                   |
| arrows                   | pan, on the canvas                            |
| drag, wheel              | pan, zoom                                     |
| two-finger scroll        | pan                                           |
| hover                    | preview a proposition's statement             |
| click                    | select; on empty canvas, deselect             |
| middle / alt-click node  | pin or unpin; middle-drag pans the canvas     |
| right-click              | context menu (path, pin, copy, chains, filter) |
| double-click             | select and frame node, or frame chat region   |
| drag panel edges         | resize sidebar or detail card; double-click resets |

## Chats

The sidebar groups propositions under the title of each chat that asserted
them. On the canvas, each chat with three or more propositions is a colored
blob around the propositions it introduced, labeled with its title when
zoomed out. As in LearnHarness, a proposition belongs to the blob of the
first chat that asserted it, and each chat's color comes from its id, so
colors match LearnHarness.

## Colors

The theme follows the system's light or dark setting at startup: Catppuccin
Latte for light, Frappé for dark.

The detail card shows the selected proposition's derivation (what it
follows from) and its consequence tree (what it leads to), both to the depth
set with the stepper, and either can be copied as Markdown.

The selected proposition is orange, its derivation blue, and the
conclusions it directly supports green. A path
between two propositions is drawn in the theme's accent color. While a
proposition is selected, everything else is dimmed.

## Fonts

Titles use CMU Serif Bold, bundled under the SIL Open Font License
(`assets/fonts/OFL.txt`). The interface uses JetBrains Mono when installed.

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

CI runs these on every push to `main` and every pull request. The tests
include the documentation examples.

## Releasing

1. Bump `version` in `Cargo.toml` and commit it to `main`.
2. Tag that commit and push the tag:

   ```sh
   git tag v0.2.0
   git push origin v0.2.0
   ```

The release workflow checks that the tag is on `main` and matches the
`Cargo.toml` version, builds the binary, and publishes a GitHub release with
the archive, its SHA-256 checksum and generated release notes.

## License

MIT, see [LICENSE](LICENSE). The bundled CMU Serif font is under the SIL Open
Font License.
