<p align="center">
  <img src="app/channels/coconut/icon/no-padding/512x512.png" width="128" alt="coconut">
</p>

<h1 align="center">Coconut</h1>

<p align="center">A terminal IDE for reading and reviewing agent-written code.</p>

Coconut is a native, GPU-rendered terminal built in Rust. Settings, projects and
state live in `~/.coconut`.

Prerequisites: Rust (via `rustup`; the pinned toolchain installs itself), `protoc`, and
`cargo-bundle` (`cargo install cargo-bundle`).

Build and run:

```sh
./script/run
```

Forked from [Warp](https://github.com/warpdotdev/warp) (AGPL-3.0, see `LICENSE-AGPL`; the `warpui` crates are MIT, see `LICENSE-MIT`).
