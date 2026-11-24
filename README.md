<p align="center">
  <img src="app/channels/coconut/icon/no-padding/512x512.png" width="128" alt="coconut">
</p>

<h1 align="center">Coconut</h1>

<p align="center">A terminal IDE for reading and reviewing agent-written code.</p>

Coconut is a native, GPU-rendered terminal and editor for macOS, built in Rust. It keeps the
link between code and the agent session that wrote it.

- **Terminal**: blocks, command history, splits, and Claude Code sessions with their state in an
  Agents panel.
- **Editor**: language servers per project, completion, rename, code actions, project search,
  go to symbol, and the project's own formatters and linters on save.
- **Git**: a Changes panel with stage, discard and commit, side-by-side diffs, and blame.
  Uncommitted lines show which Claude Code turn wrote them.
- **Reviews**: open a pull request into its own checkout, read it file by file with read marks,
  and ask a running Claude Code session about any lines.

## Install

Download `Coconut-<version>.dmg` from
[Releases](https://github.com/arpitnath/coconut/releases), open it and drag Coconut to
Applications. Builds are signed and notarized, and need a Mac with Apple Silicon.

There is no auto-update yet. To update, replace the app in Applications with the newer one; your
settings and data stay in `~/.coconut` and `~/Library/Application Support/dev.coconut.Coconut`.

To report a problem, open an issue and attach the zip from the Logs item in the user menu.

## Build from source

You need full Xcode (the renderer compiles Metal shaders), Rust through `rustup` (the pinned
toolchain installs itself), and `brew install protobuf jq`, then `./script/install_cargo_bundle`.
`ONBOARDING.md` has the details.

```sh
./script/run             # debug build
./script/run --release   # optimized build
```

`RELEASING.md` covers building the signed dmg.

## License

Forked from [Warp](https://github.com/warpdotdev/warp). AGPL-3.0, see `LICENSE-AGPL`; the
`warpui` crates are MIT, see `LICENSE-MIT`.
