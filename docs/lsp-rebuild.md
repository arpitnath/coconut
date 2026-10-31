# LSP rebuild: state, design, and how to continue

For whoever picks up the next LSP task, human or agent. Read this, then the files it names.
Branch: `lsp-rebuild` (PR #7 against `develop`).

## Done

| Item | Where | Notes |
|---|---|---|
| Auto-start per file project | `app/src/code/local_code_editor.rs` `start_lsp_for_path` | Enables an installed server for the file's project root on open; setting `code.editor.auto_start_language_servers` |
| `rootUri`/`rootPath` in initialize | `crates/lsp/src/config.rs` `default_init_params` | Without it typescript-language-server fell back to the global TypeScript |
| Completion | `app/src/code/editor/completion.rs` (+ `_tests`) | Menu state, ranking, insertion text, snippet flattening |
| Signature help | `app/src/code/editor/signature_help.rs` | Active signature/parameter shaping |
| Code actions | `app/src/code/editor/code_actions.rs` | Applicable filter, `WorkspaceEdit` flattening |
| Crash detection | `crates/jsonrpc/src/service.rs` `handle_transport_closed`, `crates/lsp/src/model.rs` `handle_transport_closed` | Pending requests fail; model goes `Failed`; footer offers Start |
| Request timeout | `crates/lsp/src/service.rs` `send_request_internal` | 30 s, cancels via `$/cancelRequest` |
| UTF-16 positions | `crates/lsp/src/encoding.rs`; `CodeEditorView::{offset_to_lsp_position, lsp_location_to_offset}`; `GlobalBufferModel::notify_lsp_of_content_change` | Non-ASCII deletions fall back to full sync |
| `didSave` | `TextDocumentService::did_save`, sent from the `FileSaved` arm in `local_code_editor.rs` | |

## The shape every feature follows

Keystrokes reach the focused `CodeEditorView` first, so anything that needs keys lives there;
anything that needs the language server or draws over the editor lives in its owner,
`LocalCodeEditorView`. The split is the same for completion, signature help and code actions:

```
CodeEditorView (app/src/code/editor/view.rs)
  owns: menu/card state (pure module), key handling, insertion
  emits: <Feature>Requested(request with id + cursor)   -> owner sends to server
         <Feature>Changed                                 -> owner repaints
         CodeActionChosen(action)                         -> owner applies
  receives: show_<feature>(id, answer)                    -> drops stale ids

LocalCodeEditorView (app/src/code/local_code_editor.rs)
  on <Feature>Requested: abort previous handle, lsp_server.<feature>(...), ctx.spawn, hand back
  render(): add_positioned_overlay_child(render_<feature>(app), <feature>_positioning(app))
```

Key bindings for an open menu are gated by a keymap context the view sets in
`keymap_context()` (`CompletionsOpen`, `CodeActionsOpen`, in `view.rs`); the matching bindings
in `view/actions.rs` require it and the normal editing bindings exclude it. New menu keys follow
the same pattern: add a context constant, set it, add gated bindings, exclude it from the keys you
take over.

Pure logic goes in its own module with a `*_tests.rs` file; nothing that needs a buffer or a
server is unit-tested, so keep the testable part thick and the glue thin.

Adding a request to the LSP crate: copy `hover`. `TextDocumentService::<name>` in
`crates/lsp/src/service.rs` builds params, calls `send_request::<request::X>`, logs on error;
`LspServerModel::<name>` in `model.rs` wraps it behind `self.service()?` so it fails fast when
the server is not `Available`. Advertise the client capability in `config.rs`. Positions cross
the boundary as `lsp::types::Location { line, column }` (0-based, UTF-16 column).

## Traps already hit

- Reading another view while it is being updated panics ("circular view reference"). Use
  `try_as_ref` or read from a tick/event, never inside another view's update.
- An item's edit range comes from the moment the request was sent; the prefix typed since is part
  of what it replaces. Always extend the range to the cursor (`accept_completion`).
- Notifications are written from detached tasks (`JsonRpcService::send_notification`), so a
  request can in theory overtake a `didChange`. Compare `last_synced_version` if it matters.
- `Point` rows are 1-based, columns 0-based; LSP lines are 0-based. `offset_to_lsp_position`
  and friends are the only places that should know this.
- Servers may answer `null` right after `Available` while bootstrapping; treat as "no result".
- The app crate recompiles whole on any edit: `cargo check --features gui` first (about a
  minute), full build last. The test profile build takes ten minutes; run only the crate you
  changed where possible (`cargo test -p lsp`, `-p jsonrpc`, `-p coconut_tools`).

## What is left, and how to do each

**Completion round two.**
- Documentation panel: `completionItem/resolve` on the selected item (gate on
  `completion_provider.resolve_provider`), store `documentation` on the item, render it beside
  the menu like the hover card (`language_server_extension.rs` has the markdown renderer).
  Zed resolves the selected item plus a margin of visible ones and never trusts ranges from
  resolve.
- Kind icons: `CompletionItemKind` → `Icon` mapping in `render_completion_menu`.
- Snippet tabstops: advertise `snippet_support: true`, parse `$1`/`${1:x}` into a tabstop list
  (Zed: `crates/snippet`), Tab/Shift-Tab move between them while a snippet is active.
- Dismiss on focus loss: close the menu when the editor loses focus (`Focused` event's inverse).

**Rename.** `textDocument/prepareRename` then `rename` with the new name from a small inline
input; apply the `WorkspaceEdit` with `code_actions::edits_per_file`. Needs the multi-file
apply below.

**Multi-file edits (code actions and rename).** For each file in the edit: if open, apply via
`GlobalBufferModel` (`Buffer::insert_at_char_offset_ranges` as `apply_client_edit` does); if
not, open it through `GlobalBufferModel::open(LocalOrRemotePath::Local(path))`, apply, save.
Convert positions with the target buffer, not the current editor's.

**Command-only code actions.** `workspace/executeCommand` plus answering the server's
`workspace/applyEdit` request. The JSON-RPC layer already routes server→client requests to
`LspServerRequestHandler::handle_request` (`service.rs`); add an `applyEdit` arm that forwards the
edit to the app and replies `{ applied: true }`.

**Inlay hints and semantic highlighting.** `textDocument/inlayHint` for the visible range on
viewport change, rendered as inline decorations; semantic tokens need a decoration type the
render state does not have yet. Both are editor-rendering work more than LSP work.

**Shared language table.** `crates/lsp/src/config.rs` `LanguageId::from_path` and
`crates/coconut_tools/src/tool.rs` `Language::from_path` both map extensions. Make one table
(a small crate or `coconut_tools` exporting it) and have both read it.

**TypeScript for projects without one.** typescript-language-server resolves the project's
`node_modules/typescript`; with none it uses the global one, and a global TypeScript 7 has no
`tsserver`. Ship or download a TypeScript 5 and pass `initializationOptions.tsserver.path`, or
bundle it with the server install under the data dir (`typescript_language_server.rs`).

**Automatic restart.** On `handle_transport_closed` with no manual stop, call `start` once
before marking `Failed`; keep a counter so a crash loop stops after one retry.

**`workspace/configuration`.** Answer with `null` per item instead of rejecting; servers then use
defaults. Same handler as `applyEdit`.

**`didChange` ordering.** Route notifications through one ordered writer task, or await the
write for `didChange` specifically.

**LSP over SSH.** Remote buffers skip LSP today; the remote daemon would need to host servers.
Last on the list.

## Verifying

`~/Desktop/coconut-playground` has ESLint, Prettier and TypeScript 5 with deliberately messy
`src/index.ts`. Completion: `items.` then `map`. Signature help: `greet(`. Code actions: cursor on
`==`, Cmd+. . Crash detection: `pkill -f tsserver` while a file is open; the footer should show
failed with a Start button, and the next request should fail quickly rather than hang.
