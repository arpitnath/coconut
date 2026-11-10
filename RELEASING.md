# Releasing Coconut (first pre-release)

Working notes for cutting the first signed macOS build to hand to a few people as a dmg. Nothing
here has been run end to end yet: the facts below were read from the scripts on 2026-11-10, and
the checklist is what has to be confirmed on the machine that holds the Apple Developer ID.

Read `ONBOARDING.md` first for setup, the rules (no AI attribution in commits or PRs, `develop`
is the base, `main` takes release merges only) and the dev loop.

## Goal

A notarized, stapled `Coconut.dmg` that opens on someone else's Mac without a Gatekeeper warning,
starts on a clean machine with no `~/.coconut`, and sends nothing to Warp's servers.

## What exists today

- `./script/run --release` builds `target/release/bundle/osx/Coconut.app`, signed with a local
  "Apple Development" cert or ad hoc, using `script/Debug-Entitlements.plist`. This is the daily
  build. It is not distributable: wrong cert type, `get-task-allow`, no notarization.
- `./script/bundle` (→ `script/macos/bundle`) is Warp's distribution script, renamed but otherwise
  inherited. For the app it builds with `release_bundle,extern_plist,jemalloc_pprof,
  heap_usage_tracking,gui,nld_classifier_v3,nld_heuristic_v2`, bundles, signs, makes a dmg with
  `create-dmg`, notarizes with `notarytool` and staples. Useful flags: `--nouniversal`,
  `--arch aarch64`, `--selfsign`, `--nosign`, `--skip-build`, `--release-tag`,
  `--dmg-name-suffix`, `--read-passwords-from-env`.
- Bundle id `dev.coconut.Coconut`, URL scheme `coconut`, app version `0.1.0` (`app/Cargo.toml`),
  minimum macOS 10.14 (`.cargo/config.toml` and `script/macos/bundle`, keep in sync).
- There is no CI and no `.github/` directory. Releases are built by hand.

## What in `script/macos/bundle` is still Warp's

Each of these must change, or be worked around, before the signed path can run:

1. `APPLE_TEAM_ID="2BBY89MBSN"` is Warp's team, hard-coded; it is also the `codesign -s` identity.
2. Done: the app group is gone from `script/Entitlements.plist` and the code. State lives in
   `~/Library/Application Support/dev.coconut.Coconut`; the first launch copies it out of Warp's
   `~/Library/Group Containers/2BBY89MBSN.dev.warp` container (`migrate_legacy_data_dirs`).
3. Signing only happens with `--read-passwords-from-env`; without it the script prints "Skipping
   code-signing" and still produces an unsigned dmg. It then expects `WARP_DEVELOPER_ID_CERT`
   (base64 p12), `WARP_DEVELOPER_ID_CERT_PASSWORD`, `WARP_CODESIGN_KEYCHAIN_PASSWORD`,
   `WARP_NOTARIZATION_APPLE_ID` and `WARP_NOTARIZATION_PASSWORD` (an app-specific password).
4. It runs `security list-keychains -s warp-codesign-keychain`, which replaces the user's keychain
   search list with a temporary keychain and deletes that keychain on exit. That is fine on a CI
   runner and harmful on a personal Mac. On a personal Mac the Developer ID cert is already in the
   login keychain, so the keychain step should be skipped and `codesign` pointed at the identity.
5. The dmg volume is named `Warp` and uses `app/assets/resources/mac/warp_install_image.png` as
   its background; the cleanup trap detaches `/Volumes/Warp*`.
6. The default is a universal binary, which needs the `x86_64-apple-darwin` target and doubles the
   build. Decide: Apple Silicon only (`--arch aarch64`) for the first build, or universal.
7. `--release-tag` only rewrites the plist version for tags shaped like
   `vN.YYYY.MM.DD.HH.MM.channel_NN`. Decide the version scheme (plain `0.1.0` is enough to start).

## Checklist for the release machine

Setup

- [ ] `ONBOARDING.md` setup done: full Xcode with the Metal toolchain, Rust (pinned 1.92.0),
      `protobuf`, `jq`, `git-lfs`, `./script/install_cargo_bundle`.
- [ ] `brew install create-dmg`.
- [ ] `security find-identity -p codesigning -v` lists a "Developer ID Application" identity. An
      "Apple Development" identity cannot be notarized.
- [ ] Notary credentials stored once: `xcrun notarytool store-credentials` (Apple ID, team id,
      app-specific password), then use `--keychain-profile` instead of passing passwords.

Build

- [ ] `./script/run --release` on `develop` builds and launches. This proves the machine before
      any signing work.
- [ ] `./script/bundle --nosign --arch aarch64` produces `Coconut.app` and `Coconut.dmg`. This is
      the first run of the distribution feature set (`release_bundle`); expect differences from
      the daily build and note them. It also needs the settings schema step and the dock tile
      plugin (`app/DockTilePlugin`, built by `app/build.rs`) to succeed.
- [ ] Sign with the hardened runtime, the release entitlements and a timestamp; verify with
      `codesign --verify --deep --strict -vv Coconut.app`.
- [ ] Notarize the dmg, staple it, then `xcrun stapler validate Coconut.dmg` and
      `spctl -a -t open --context context:primary-signature -vv Coconut.dmg`.

Behaviour of the distributable build (check on a second user account or a clean Mac)

- [ ] First launch with no `~/.coconut`: what the first screen is, and whether a login screen
      still appears. Daily builds show one with "Skip for now"; friends should not see it.
- [ ] No network calls to Warp: run with Little Snitch or `nettop` and open a terminal, a project,
      the editor and settings. Look at telemetry, crash reporting (Sentry), autoupdate
      (`app/src/autoupdate`) and anything behind the default cargo features `agent_mode`,
      `shared_with_me`, `viewing_shared_sessions`, `global_ai_analytics_collection`.
- [ ] Autoupdate does nothing (there is no release server).
- [ ] Menus, About box, dmg window and permission prompts say Coconut, not Warp.
- [ ] Terminal, editor, LSP, Changes and Review work; the app coexists with an installed Warp.
- [ ] Open the downloaded dmg from another Mac's browser download (quarantine flag set) and
      confirm Gatekeeper opens it without a warning.

## Decisions to take before building

- Architecture: Apple Silicon only, or universal.
- Version and tag scheme; whether the build is cut from `develop` or merged to `main` first.
- Whether to keep `jemalloc_pprof,heap_usage_tracking` in a build for other people.
- How friends receive it (GitHub release on the private repo, or a direct link) and how they
  report problems (`~/Library/Logs/coconut.log` is the log to ask for).
- What to tell them up front: macOS only, no autoupdate, data in `~/.coconut`, Claude Code is the
  agent it observes.

## State of `develop` at the time of writing

- Recently merged and not yet used in a release build: the editor tab right-click menu, the empty
  Editor state, diff tabs closing when their file is clean, the Appearance cursor shape in the
  code editor, and ask-the-agent on `cmd-shift-L`. Verify these by hand in the first release
  build.
- Two `workspace::view` unit tests fail on `develop`:
  `test_left_panel_window_scoped_non_following_tab_does_not_reconcile_but_updates_window_state`
  and `test_vertical_tabs_context_menu_does_not_show_hover_only_tab_bar`.
- `develop` is not rustfmt-clean, so `./script/format` produces a large unrelated diff.
- The build emits 382 warnings.
