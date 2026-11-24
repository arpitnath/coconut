# Releasing Coconut

How to cut a signed, notarized Apple Silicon `Coconut.dmg` and hand it to people. Read
`ONBOARDING.md` first for setup, the rules (no AI attribution in commits or PRs, `develop` is the
base) and the dev loop.

## Goal

A notarized, stapled dmg that opens on someone else's Mac without a Gatekeeper warning, starts on
a clean machine with no `~/.coconut`, and sends nothing to Warp's servers.

## The two builds

- `./script/run --release` is the daily build: `target/release/bundle/osx/Coconut.app`, ad-hoc
  signed with `script/Debug-Entitlements.plist` (`get-task-allow`). Not distributable.
- `./script/bundle` (→ `script/macos/bundle`) is the distribution build: profile `release-lto`,
  target `aarch64-apple-darwin`, features `release_bundle,extern_plist,gui`, hardened runtime,
  `script/Entitlements.plist`. Output in `target/release-lto/bundle/osx/`: `Coconut.app`, the dmg
  and `coconut.dSYM`. The script prints the dmg's sha256 at the end.

Both builds enable the same feature flags; `release_bundle` only embeds assets and sets the
profiling output directory.

## One-time setup on the release machine

- `ONBOARDING.md` setup: full Xcode with the Metal toolchain, Rust (pinned), `protobuf`, `jq`,
  `./script/install_cargo_bundle`.
- `brew install create-dmg`.
- `security find-identity -v -p codesigning` lists a "Developer ID Application" identity. An
  "Apple Development" identity cannot be notarized.
- Accept any pending agreement at developer.apple.com, create an app-specific password at
  account.apple.com (Sign-In and Security → App-Specific Passwords), then store it:
  `xcrun notarytool store-credentials coconut-notary --apple-id <apple id> --team-id <team id>`.
  Check with `xcrun notarytool history --keychain-profile coconut-notary`. Changing the Apple ID
  password revokes app-specific passwords; a later 401 means storing a new one.

## Cutting a release

1. `./script/bundle --nosign --release-tag vX.Y.Z-pre` builds the distribution build ad-hoc
   signed. Install it from the dmg and use it before signing anything.
2. `./script/bundle --release-tag vX.Y.Z-pre` builds, signs with the keychain's Developer ID
   identity, verifies the signature, makes the dmg, signs it, notarizes it with the
   `coconut-notary` profile, staples it and checks it with `stapler validate` and `spctl`.
   `CODESIGN_IDENTITY` and `NOTARY_PROFILE` override the identity and profile. If notarization
   is still queued after `NOTARIZATION_TIMEOUT_SECONDS` (default 3600), the script prints the
   `notarytool wait` and `stapler staple` commands to finish by hand.
3. Check the build on a second macOS user account (no `~/.coconut`, nothing from the daily
   build), opened from a browser download so the quarantine flag is set:
   - Gatekeeper opens the dmg and the app without a warning.
   - First launch goes straight to the workspace.
   - Nothing reaches Warp: watch with `nettop -p <pid>` while opening a terminal, a project, the
     editor, settings and a review.
   - Menus, About, the dmg window and permission prompts say Coconut.
   - Terminal, editor, LSP, Changes, blame, Reviews and asks work.
4. Check it as an update, on an account already running the previous release with language
   servers enabled (TypeScript, YAML, JSON): install over it, open a project that had them
   running, and confirm each one starts with no click and no "not installed" in
   `~/Library/Logs/coconut.log`. A fresh install does not cover this path: v0.1.0-alpha.2 passed
   a fresh check and broke every existing install's language servers.
5. Tag the commit `vX.Y.Z-pre`, push the tag, and attach the dmg to a GitHub release.

The tag is compiled into the binary as `GIT_RELEASE_TAG`; the plist gets its numeric part
(`v0.1.0-alpha.1` → `CFBundleShortVersionString` `0.1.0`), since Apple's version keys take
integers only.

## What to tell people who get a build

- Apple Silicon Macs only. No auto-update: a new build replaces the app in Applications, and data
  in `~/.coconut` and `~/Library/Application Support/dev.coconut.Coconut` stays.
- Claude Code is the agent it observes.
- SSH remote mode is not supported yet.
- To report a problem, attach the zip from the Logs item in the user menu.

## Known state

- Used only in the daily build so far: the editor tab right-click menu, the empty Editor state, diff tabs closing when clean, the Appearance cursor
  shape in the code editor, ask-the-agent on `cmd-shift-L`, and Reviews (#38–#40). Click through
  them in each release build.
- Failing unit tests on `develop`: two `workspace::view` tests
  (`test_left_panel_window_scoped_non_following_tab_does_not_reconcile_but_updates_window_state`,
  `test_vertical_tabs_context_menu_does_not_show_hover_only_tab_bar`) and `local_control`'s
  `catalog_has_exactly_84_retained_actions` (80 actions).
- `develop` is not rustfmt-clean, so `./script/format` produces a large unrelated diff.
- The build emits 382 warnings.
