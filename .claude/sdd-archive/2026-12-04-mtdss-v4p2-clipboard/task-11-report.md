# Task 11 Report: UI 窗口壳(多页入口+独立窗+热键路由+侧栏按钮)

**Status: COMPLETE** — 2 commits on v4p2, all gates green.

## Commits

1. `bce1fb4` fix(v4p2): note_copy 远端臂 64 帽前置+注释订正 (carried fix from Task 10 review)
2. `1f12990` feat(v4p2): 超级剪切板窗口壳(vite 多页/独立窗/--clipboard-page 路由/侧栏入口)

## What was done

### Carried fix (commit 1)
- `crates/daemon/src/api.rs` note_copy remote arm: paths capped at `FILES_PER_ENTRY_CAP` (imported via the existing `use crate::clipboard::{...}` at the clipboard section) **before** `remote_thumbs` fetch and meta synthesis — mirroring the local builder's truncate-then-pick-thumbs order; `truncated_total` set post-build exactly like `build_files_entry` (`(total > CAP).then(u32::try_from(...))`, total = pre-cap count).
- `crates/daemon/src/clipboard/render.rs`: two comments said terminal set was `failed/cancelled/interrupted` — fixed to `failed/cancelled` (actual set per `jobs.rs is_terminal_state`, verified at jobs.rs:422; interrupted is only a restart-load marker), with a note why.
- `cargo test -p mtdss-daemon --lib clipboard`: 52 passed.

### UI shell (commit 2)

**TDD sequence honored**: failing test first (`npx vitest run src/lib/clipboardwire.test.ts` → FAIL, module missing) → implement → 19/19 PASS → full suite → build.

- `ui/src/lib/clipboardwire.test.ts` (new, 19 tests): param-default filling (`clipListParams` → filter=all/q=""/offset=0/limit=60, explicit overrides pass through, `CLIP_LIST_DEFAULT_LIMIT=60`), invoke line shapes pinned verbatim for all 11 commands (mirror preview.wire.test.ts discipline), event-name constants pinned, event subscription payload unpacking, `ClipChangedCoalescer` (trailing debounce: in-window union+dedup, window reset on new push, batch arrival after fire, dispose cancels, empty push no-op) via fake timers.
- `ui/src/lib/clipboardwire.ts` (new): **WireEntry pinned here** (exact daemon projection: id/kind/text?/text_truncated?/chars/files[{name,size}]/total_size/origin_device/last_device/last_copied_ms/thumbs_n/truncated_total?), ClipListPage/ClipTab/ClipFilter, `listClipboard/getEntry/getThumb/confirmEntry/deleteEntry/importClipboard/captureGet/captureSet`, `onClipboardChanged` (daemon://clipboard_changed, payload.ids), `clipboardPageRequested` (daemon://open-clipboard), `takeClipboardPageRequest`, `openClipboardWindow/closeClipboardWindow`, `ClipChangedCoalescer` + `CLIP_CHANGED_QUIET_MS=120`.
- `ui/src-tauri/src/ipc_bridge.rs`: 8 daemon-RPC passthrough commands (clipboard.list/get/thumb/confirm/delete/import/capture_get/capture_set, all RPC_TIMEOUT, TS-side default filling, bridge passes through unshaped) + `open_clipboard_window` (label "clipboard", 420×640, visible-on-create WebviewWindowBuilder mirroring popout.rs:147; focus-if-exists = unminimize→show→set_focus, no rebuild/reload) + `close_clipboard_window` (label-targeted destroy, idempotent) + process-nonce entry URL `clipboard.html?v={n}` (popout r16 anti-stale-cache lesson) + `event.clipboard_changed → daemon://clipboard_changed` forwarding in event_action (+ existing test's forwards array extended — 9 Rust tests green).
- `ui/src-tauri/src/lib.rs`: `OPEN_CLIPBOARD_REQUESTED` + `take_clipboard_page_request` (take-once AcqRel swap, exact mirror of OPEN_UPDATE_REQUESTED), cold-start `--clipboard-page` arg → flag, single-instance callback `--clipboard-page` → emit `daemon://open-clipboard` (both alongside existing main-window unminimize/show/focus), all 11 new commands registered in invoke_handler.
- `ui/clipboard.html` + `ui/src/clipboard/main.tsx` + `ui/src/clipboard/ClipboardWindow.tsx` (new): SHELL ONLY — in-page title bar (「超级剪切板」+ disabled ⚙ placeholder + ✕ close), 当前/历史 tabs (visual state only, single placeholder panel), theme bootstrap pre-createRoot (`loadTheme()` mirrors main.tsx) + best-effort live-follow via DOM `storage` event on `mtdss.theme`; styles are React inline styles over themes.css tokens (zero literal colors; import via entry tsx → build-time `<link>`, the proven CSP path; no runtime `<style>` injection per field r14 #2); Esc + ✕ → `close_clipboard_window`.
- `ui/vite.config.ts`: rollupOptions.input + `clipboard` entry — **verified `npm run build` emits `dist/clipboard.html`** (0.93 kB + own chunk `clipboard-*.js` 2.85 kB, themes.css link present).
- `ui/src/components/Sidebar.tsx`: top-area「超级剪切板」row (IcPaste 16px + title tooltip + tree-label), self-contained — invokes `openClipboardWindow` directly (same precedent as Sidebar's existing `daemonList` import); reuses `.tree-node.clickable` full styling (theme vars only, no new colors; ellipsis handles narrow widths); visible logged-out too (window shell is login-independent); keyboard Enter/Space wired.
- `ui/src/App.tsx` (only for the routing flow, mirroring open-update exactly): mount effect consumes `takeClipboardPageRequest()` → `openClipboardWindow()`; `clipboardPageRequested` listener added to the unlisteners array.
- `ui/src/i18n/zh.json`: `sidebar.clipboard` + new `clipboardwin.*` section (zh-only i18n per house setup).

## Test summary

- `npx vitest run src/lib/clipboardwire.test.ts`: 19/19 PASS (after red-first).
- `npm test`: **68 files / 785 tests PASS**.
- `npm run build`: tsc gate + vite build green; `dist/clipboard.html` produced.
- `cargo test -p mtdss-daemon --lib clipboard`: 52 passed.
- `cargo check` + `cargo test` in ui/src-tauri: green (9 unit tests incl. extended event_action pinning).

## Self-review checklist

- Single-instance: second `open_clipboard_window` focuses existing (unminimize→show→set_focus, no reload). ✓
- Esc closes (keydown → custom close command → Rust destroy). ✓
- Theme follows app: boot-time `loadTheme` + storage-event best-effort; window reopen always correct. ✓
- --clipboard-page cold start AND warm forward both open the window; take-once semantics mirror open-update byte-for-byte. ✓
- WireEntry exact vs api.rs projections (full-text vs list-preview forms, optional-key semantics documented). ✓
- Sidebar button: both themes via existing token-based classes; no layout break (nowrap+ellipsis+flex-min-width). ✓

## Findings / notes for controller

1. **capabilities landmine (pre-wired for Task 12, deliberate)**: the `clipboard` window label is NOT in `ui/src-tauri/capabilities/default.json` (file outside this task's "Nothing else" list). Verified against tauri-2.12.4 source (`webview/mod.rs:2076-2109`): custom app commands bypass the ACL entirely (no plugin prefix, app has no ACL manifest via plain `tauri_build::build()`, local origin) — so everything Task 11 ships (open/close/RPC) works without a capability entry. **But `event.listen` (e.g. daemon://clipboard_changed via onClipboardChanged) invoked from inside the clipboard window WILL be ACL-denied** until "clipboard" is added to the `windows` array in capabilities/default.json. Task 12 must add that one line before wiring in-window event subscriptions. The shell deliberately avoids Tauri event APIs (theme via DOM storage event; close via custom command) so nothing in this task is affected.
2. **Environment note**: worktree lacked `target/release/{mtdss,mtdssd}.exe` + `ui/src-tauri/vendor-dll/*.dll` referenced by tauri.conf bundle.resources, so `cargo check` in ui/src-tauri failed at build-script resource validation (pre-existing, unrelated to code). Fixed locally by copying the four files from the main checkout into gitignored paths (`target/` is gitignored; no repo change). Main-checkout tree unaffected.
3. **Leftover working-tree noise (not committed)**: `ui/previewer/src/pdf-worker-vendor.mjs` shows as modified after `npm run build` — verified **zero content diff** (pure LF→CRLF line-ending touch by the previewer build; `git diff --numstat` empty). My `git checkout -- <file>` restore was denied by the permission layer, so it remains unstaged/untouched; it is NOT in either commit. Safe to discard manually.
4. i18n resource file (zh.json) edit was necessary for the button/window labels despite not being in the file list (zh-only i18n, no other locale file exists).
5. Daemon-side `emit_changed` payload `{ids:[…]}` verified (clipboard/cmd.rs:52) matches the wire module's `{ids}` unpack.

## Files touched

Absolute paths (worktree root `C:\Users\Administrator\Desktop\MTDSS\.claude\worktrees\v4p2-clipboard`):
- crates/daemon/src/api.rs, crates/daemon/src/clipboard/render.rs (carried fix)
- ui/clipboard.html, ui/src/clipboard/main.tsx, ui/src/clipboard/ClipboardWindow.tsx
- ui/src/lib/clipboardwire.ts, ui/src/lib/clipboardwire.test.ts
- ui/vite.config.ts, ui/src-tauri/src/ipc_bridge.rs, ui/src-tauri/src/lib.rs
- ui/src/components/Sidebar.tsx, ui/src/App.tsx, ui/src/i18n/zh.json
