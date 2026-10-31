# coconut: onboarding

coconut is a hard fork of [Warp](https://github.com/warpdotdev/warp) (like Cursor from VS Code)
being turned into a terminal-first IDE for the agent age. This file is everything a new
contributor, human or agent, needs on day one: what we are building, the rules, how to run it,
how we ship, and where things live.

## What we are building

An IDE whose unit of work is the *conversation that produced the code*, not the file. Most code
is written by agents now; git records what changed, the agent transcript records why. coconut
keeps that link, at the line, and lets a human or their agent ask it.

Five primitives, each a surface on that link:

| Primitive | What it is |
|---|---|
| Provenance | Commits and PRs record the agent session that produced them, captured by the tool |
| Ask | From any line, ask your own agent, the author's agent, or a human; answers land as line threads |
| The wire | A small self-hosted server: threads, pointers, agent relay, presence. Refs only, never code |
| Agent blocks | Claude and Codex sessions as first-class terminal blocks with visible, routable state |
| Editor | Real multi-LSP, formatters and linters from project config, fuzzy and symbol search |

Build order: (1) editor and IDE basics, (2) review model from `doubt` (approve means understood),
(3) provenance and ask-the-author's-agent over the wire, (4) plugin architecture. Everything in
the editor is built as a service behind a registry from day one so (4) adds runtimes rather than
re-plumbing.

Done so far: process monitor (toolbar icon, full-width table) and panel; formatters and linters
from project config (`coconut_tools` registry, Prettier, ESLint); format on Cmd+S; lint on open
and while typing; language-server auto-start per project; completion. In progress: the LSP
rebuild (signature help, code actions, rename, inlay hints, crash detection, UTF-16 positions).

## The rules

1. **Every build is a strictly better Warp than the last.** Never degrade or remove a terminal
   behaviour, even temporarily. Judge each change by: would Arpit use this today.
2. **Hard fork.** No upstream re-sync ever. Strip and change Warp freely.
3. **No AI attribution** in commits or PR descriptions. No `Co-Authored-By`, no "Generated with".
4. **No scope talk.** No MVPs, deadlines or "hold back X". Do the thing properly or not yet.
5. **Nothing half-done.** A PR is complete and runnable, with tests for non-trivial logic.
6. **Review like Arpit** (`/pr-review` lens): first principles and simplicity first, then shape,
   then readability, then correctness. Named for the problem, not the layer; one rule in one
   place; leaves are handed state, they don't reach for it.

## Setup (macOS)

Do **not** run `./script/bootstrap`; it is Warp-employee tooling and blocks on a gcloud prompt.

```sh
# 1. Xcode (full, not just Command Line Tools): the GPU renderer compiles Metal shaders.
#    Install from the App Store, then:
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
sudo xcodebuild -license accept
xcodebuild -runFirstLaunch
xcodebuild -downloadComponent MetalToolchain

# 2. Rust (the repo pins 1.92.0 in rust-toolchain.toml and installs it on first use)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source ~/.cargo/env

# 3. Build tools
brew install protobuf jq git-lfs
git lfs install --local && git lfs pull
./script/install_cargo_bundle
cargo fetch            # optional: downloads all crates up front (~2 GB)
```

## Run

```sh
WARP_SKIP_COMMON_SKILLS_INSTALL=1 ./script/run              # debug: first build 20-40 min
WARP_SKIP_COMMON_SKILLS_INSTALL=1 ./script/run --release    # smooth feel; first build is long
```

This builds and launches `WarpOss.app`. It runs as its own channel with its own data in
`~/.warp-oss`, so it coexists with Warp Stable. Click "Skip for now" on the login screen; the
terminal, editor and LSP work logged out, and we never log in.

Dev loop: there is no hot reload. Save, Ctrl+C in the run terminal (closes the dev window),
rerun `./script/run`; incremental builds take a few minutes. A compile error shows in that
terminal and no window opens. Debug builds feel sluggish in the code editor; judge feel in
release.

Fast feedback while editing (from the `app/` directory):

```sh
cargo check --features gui                                   # ~1 min, type errors only
cargo test -p coconut_tools                                  # registry crate, seconds
cargo test -p warp --features gui --lib -- code::editor      # editor unit tests
cargo clippy -p <crate> --all-targets --tests -- -D warnings
cargo fmt -p warp -p coconut_tools
```

Test repo: `~/Desktop/coconut-playground` has ESLint, Prettier and TypeScript 5 with messy
source files. Opening `src/index.ts` exercises the language server, completion, lint underlines
and format on save.

## How we ship

```
develop  →  feature branch  →  commits  →  PR  →  merge on GitHub  →  develop
main     ←  release merges only
```

`develop` is the default branch. One PR per build, each complete and runnable. Commit messages
say what changed and why. Pushes to the personal repo use the account that owns it.

## Where things live

| Area | Path |
|---|---|
| App crate (1.2M lines, most product code) | `app/` |
| Code editor view and model | `app/src/code/editor/` |
| Editor host (file, LSP, formatting, linting) | `app/src/code/local_code_editor.rs` |
| Format and lint services | `app/src/code/format_service.rs`, `lint_service.rs` |
| Completion logic | `app/src/code/editor/completion.rs` |
| Tool registry (formatters, linters, detection, overrides) | `crates/coconut_tools/` |
| LSP client | `crates/lsp/` |
| Process monitor and panel | `app/src/system/process_*.rs` |
| Themes (YAML) and theme engine | `~/.warp-oss/themes/`, `crates/warp_core/src/ui/theme/` |
| Appearance and fonts | `app/src/appearance.rs`, `app/src/settings/` |
| UI framework (GPU, elements, views) | `crates/warpui/`, `crates/warpui_core/` |
| Settings definitions | `app/src/settings/*.rs` (`define_settings_group!`) |
| Terminal, blocks, PTY | `app/src/terminal/`, `crates/warp_terminal/` |

Architecture notes from the research phase, read these before changing a subsystem:
`~/Desktop/refs/architecture_refs/warp/` (31 docs; start with `00-overview.md` and
`27-non-obvious.md`) and `~/Desktop/refs/architecture_refs/zed/` (Zed as the design reference).
Product shape: `~/Desktop/refs/next-editor/01-what-it-is.md`.

## Things that bite

- Reading a view that is mid-update panics ("circular view reference"). Use `try_as_ref`, or
  read from a tick or event, never during another view's update.
- Any edit in `app/` recompiles the whole crate. `cargo check` first, build last.
- Two cargo or rustup commands at once corrupt each other's work. One at a time.
- Settings for the dev build: `~/.warp-oss/settings.toml`. Formatter and linter overrides go
  under `[code.tools.<language>]`; a repo can carry its own in `.coconut/tools.toml`.
- Tests go in `*_tests.rs` files included with `#[cfg(test)] #[path = "..._tests.rs"] mod tests;`.
- Comments explain *why*, never what. The formatter wraps at 100 columns.

## Good first tasks for UI

- A coconut theme, light and dark, applied consistently to the surfaces we added: process
  monitor, completion menu, lint underlines, toasts.
- Code editor typography: font weight, line height, ligatures; the completion menu and hover
  card using the same type scale.
- Kind icons in the completion menu and a documentation panel beside it.
