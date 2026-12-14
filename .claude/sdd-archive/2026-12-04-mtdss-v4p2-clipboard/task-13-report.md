# Task 13 Report: 历史页(过滤+搜索+分组+展开+删除)

**Status: COMPLETE** — 1 commit on v4p2 (`943dbd6`), all gates green.

## Commits

1. `943dbd6` feat(v4p2): 历史页(过滤/搜索/按天分组/行展开/删除/续载)

## TDD sequence honored

Red first: `npx vitest run src/lib/clipboardui.test.ts` → **FAIL (11 new tests failed, "groupByDay is not a function" / filterEntries absent)** with 28 tests authored → implement → green. Red-green caught one real bug of mine: `groupByDay`'s first draft stored buckets as `{key, entries}` and forgot the `label` field, so the mapped groups returned `label: undefined` — 5 assertions red, fixed in code (bucket carries `label`), not in tests.

## Test / gate summary

- `npx vitest run src/lib/clipboardui.test.ts`: **28/28 PASS** (was 17; +11: filterEntries 5 + groupByDay 6).
- `npm test`: **69 files / 813 tests PASS** (was 69/802; +11 tests, no new file).
- `npm run build`: tsc gate (strict + noUnusedLocals) + vite build + wasm copy green; `dist/clipboard.html` emitted (clipboard chunk 24.89 kB, was 12.51 — HistoryPage joined the page).

## What was done

### clipboardui.ts (+test) — pure, Task 12 file extended
- `filterEntries(entries, filter: ClipFilter, q)`: kind gate (all passes / text keeps `kind==="text"` / files keeps `kind==="files"`), then q arm — case-insensitive lowercase substring on text content **or any file name** (paths excluded, mirroring daemon `api.rs clipboard_filter_entries` verbatim); `q === ""` skips the text arm entirely; q is NOT trimmed (whitespace = literal substring, daemon-identical). Intersection semantics (kind first, q second). Returns a fresh array, input order preserved, input never mutated. Doc comment pins the caller contract: **HistoryPage deliberately calls it with `q=""`** — the function's q arm matches against the list page's 4 KiB text preview, while the daemon matches full text; re-filtering truncated entries client-side would wrongly drop entries whose only match lies beyond the preview cap (tested standalone; the q arm is exercised by unit tests, not by the page).
- `groupByDay(entries, now)`: local-timezone calendar-day buckets. Labels: 今天 / 昨天 / `YYYY-MM-DD` (pad2, same assembly as relTime's last band). **Yesterday = calendar day of `new Date(now - DAY_MS)` — the exact same computation shape as relTime's 昨天 band** (documented in the doc comment; both share the 24h-back calendar-day ruling, non-strict local-midnight subtraction). Groups sorted by calendar-day descending (robust to shuffled input; daemon list is already descending so this is belt-and-braces); empty groups can't exist (buckets only materialize from present entries); in-group order = input order untouched. Doc comment also pins the relTime relationship: relTime's first three bands (刚刚/分钟/小时) are duration-based and may cross calendar days — a 23:30 entry viewed at 09:00 shows 「9 小时前」 but groups under 昨天; each surface keeps its own semantics (test pins this exact case side-by-side).

### HistoryPage.tsx (new) — the page
- **Filter/search split (pinned design, documented in module header + at the `visible` memo):** kind chips = client-side on the loaded slice via `filterEntries(entries, chip, "")` for instant switching (no reload); q = daemon-side — non-empty q is sent to `listClipboard("history", "all", q, 0, LIMIT)` with a full reload from offset 0 (server searches the full 1000-entry history; the client cannot search what isn't loaded). Consequence documented and patched: chips only act on the loaded slice, so a chip can blank the first screen while matches sit deeper — **auto-continue**: when the filtered view is empty AND `loaded < total` AND not exhausted, the page auto-fetches the next page until a match appears or history is exhausted (total ≤ 1000 bounds it); a zero-fresh fetch sets an `exhausted` latch so the loop cannot spin; 「无匹配条目」 only lands after true exhaustion. 「暂无历史条目」 distinguishes a genuinely empty history (total === 0).
- Search input: placeholder 「搜索历史…」, 300ms trailing-edge debounce (minimal `setTimeout` + cleanup per effect — the codebase's other debounce is the ClipChangedCoalescer class, not directly reusable for input; no pre-existing input debounce exists to mirror).
- Day groups: sticky headers (position sticky top 0, chrome bg, hair bottom border) inside the scroll container.
- Rows: kind icon (IcFileTyped — text pins the `txt` tint; files take the first file's `fileTypeTintKey`, EntryCard's cast precedent) + one-line ellipsis snippet (text: raw preview, whitespace-collapsed by `white-space: nowrap`; files: 「N 个文件 · first 3 names…」 mirroring EntryCard's NAME_PREVIEW=3) + right side device dot + name + relTime. Row click (or Enter/Space on the focused row, role=button) toggles expand; one expanded at a time (single `expandedId`); expanded header keeps `--sel` bg, body `--sel-deep`.
- Expanded body: meta line via `entrySubtitle` (zh single source; carries 已收录 X/共 Y for truncated files). Text: **full text fetched via `getEntry` only when `text_truncated`** (non-truncated list text IS the full text), module-level FIFO cache cap 50 (thumbCache discipline: success-cached, immutable per id, expand/collapse round-trips don't refetch), render in a `pre-wrap` block capped at 200px with inner scroll; loading/failure shown as a small hint line under the block (preview text always visible as fallback). Files: lazy thumbnail strip up to `min(thumbs_n, files.length)` + full name list (daemon caps files at 64) each with `humanSize` size, list block capped 200px with inner scroll + truncation note via entrySubtitle.
- Lazy strip: `LazyThumbTile` (HistoryPage-local) renders `TintedTile` (zero IPC) until an IntersectionObserver (rootMargin 120px; degrades to eager when IO is absent) fires, then swaps in the reused `ThumbTile` (module cache dedups). EntryCard change is **export-only**: `ThumbTile` and `TintedTile` gained `export` + two doc lines — zero behavior change (verified by full suite).
- Actions (expanded row, right-aligned): 删除 ghost button + 确 定 accent primary — same semantics as 当前页: confirm → success toast 「已置顶」 + full reload + collapse + scroll-to-top (last_copied_ms refreshed, the entry is now visibly on top); failure → footer inline error line (4s auto-clear). In-flight guard is a single `busyId` slot — one action at a time; expanded is unique so per-row buttons are covered, and the hover ✕ path is guarded by the same slot.
- Delete: hover ✕ (collapsed rows; hidden on the expanded row which already owns 删除) and the expanded 删除 button — one click, no confirm dialog (cross-device tombstone by design) → `deleteEntry` → row spliced out locally, `total − 1` (footer updates), expanded row self-collapses. **No full reload** — avoids scroll jump. Failure → footer error line.
- Hover: JS state (`onMouseEnter/Leave` → `hoverId`), ✕ slot permanently reserved (opacity 0 + pointer-events none when hidden) so rows don't shift on hover — the clipboard window loads only themes.css (App.css :hover classes aren't available; inline-style discipline forbids runtime style injection per the CSP lesson).
- Pagination: `onScroll` near-bottom (≤48px margin) → `loadMore` at `offset = entries.length`, limit 60 (`CLIP_LIST_DEFAULT_LIMIT`). **Dedupe by id on append** (Set of loaded ids; daemon supports only offset semantics, so an insert mid-browse shifts the window and can overlap — dupes dropped, deficit self-heals on later pages/next reload). Appends don't shift content above → scroll position preserved naturally. Stops when `loaded >= total`. Zero-fresh → `exhausted` latch (auto-continue loop-kill; manual scroll retries allowed). Stale-response discard via a monotonic seq ref (a reload in flight supersedes an in-flight loadMore append — never mixes old-q entries into a new-q list). `busyRef` synchronous gate stops scroll-event bursts from double-fetching.
- Scroll policy: full reloads scroll to top only when q actually changed (tracked via `lastQRef`); refreshKey-driven background reloads never yank the scroll; confirm reloads scroll to top explicitly (shows the freshly-pinned entry).
- `refreshKey` prop accepted like CurrentPage (wired into the reload effect; ClipboardWindow doesn't pass it yet — Task 14's live-update wiring point, same as CurrentPage today).
- Devices: `daemonDevices()` snapshot parallel to reload; failure degrades to raw id + neutral dot (CurrentPage's `badgeOf` pattern).
- States: first-pull failure → error face + 重试 (`common.retry`); loading → 加载中…; filtered-empty → see auto-continue above; toast single-slot pill (2s), error footer (4s).
- Styling: React inline styles + themes.css tokens only, zero literal colors.

### ClipboardWindow.tsx
- 历史 tab renders `<HistoryPage />`; placeholder branch + its two style consts removed; `clipboardwin.placeholder` i18n key removed (grep-verified sole consumer); module doc updated to Task 13-lit.

### zh.json
- New `cliphist.*` section: filterAll/filterText/filterFiles (全部/文字/文件), searchPlaceholder (搜索历史…), noMatch (无匹配条目), empty (暂无历史条目), loaded (已加载 {{loaded}}/{{total}} 条), delete/deleteFailed, confirm/confirmed/confirmFailed (确 定/已置顶/确定失败 — self-contained duplicates of clipcur strings by choice), loading/loadFailed, fullLoading/fullLoadFailed (全文加载中…/全文加载失败).

## Self-review checklist

- filterEntries pure & order-preserving (returns new array; pinned by test). ✓
- groupByDay labels/boundaries pinned: three-group day order, cross-midnight (now=00:30: 23:59 → 昨天, 00:10 → 今天), empty-group omission, in-group order, shuffled-input stability, relTime relationship test. ✓
- Expand: single `expandedId`; toggle collapse; `busyId` in-flight guard shared by confirm/delete/✕; delete splices locally + total−1 + footer reflects. ✓
- Load-more: id-dedupe append; scroll preserved (append-only); stops at total; exhausted latch; seq-guard against stale responses; scroll-burst gate. ✓
- getEntry only when `text_truncated`, cache-hit zero-fetch. ✓
- Chips client-side / q server-side split documented (module header, filterEntries doc, visible memo, and the auto-continue rationale). ✓
- npm test (813) + tsc + vite build green. ✓

## Findings / notes for controller

1. **filterEntries' q arm is intentionally unused by the page** (called with `q=""`): daemon matches full text, the client only holds the 4 KiB preview — client-side q re-filtering would silently drop truncated entries whose match lies beyond the cap (daemon returns them; client would hide them). The q arm exists per the task's signature spec and is fully unit-tested. If a future surface needs client-side q (e.g., Task 14 offline merge view), it must accept the preview-cap caveat explicitly.
2. **Auto-continue is my addition beyond the brief** to resolve a dead-end the pinned chips-client-side decision creates: chip=text/files with no matches in the loaded slice yields an empty, unscrollable list — scroll-triggered load-more can never fire. The page auto-fetches until a match shows or history exhausts (bounded by daemon's 1000-entry cap; zero-fresh fetches latch `exhausted` to kill the loop). No-match text only appears after true exhaustion.
3. **Footer X semantics**: X = raw loaded count (pre-chip-filter), Y = daemon q-filtered total — the footer reports loading progress, not visible-row count; with a chip narrowing the view the two can diverge (deliberate, keeps 「已加载 X/Y 条」 honest about the wire).
4. **Hover ✕ is JS-state-driven, not CSS :hover**: the clipboard window imports only themes.css; App.css isn't in this page's chunk, and runtime `<style>` injection is CSP-blocked (ClipboardWindow shell lesson). Slot is layout-reserved to avoid hover jitter.
5. **StrictMode double-mount safe**: reload is an idempotent read (seq guard discards the twin); LazyThumbTile observer disconnects symmetrically; fullTextCache/thumbCache dedup concurrent fetches.
6. **pdf-worker-vendor.mjs noise, not committed**: pre-existing modified state from conversation start (LF→CRLF touch per Task 12 report finding 4); left unstaged — my commit contains exactly the six task files.
7. Manual visual sanity (sticky headers, expand feel, dark theme, 420px fit) deferred to the smoke wave per house practice.

## Files touched

Absolute paths (worktree root `C:\Users\Administrator\Desktop\MTDSS\.claude\worktrees\v4p2-clipboard`):
- ui/src/lib/clipboardui.ts (filterEntries + groupByDay + header doc)
- ui/src/lib/clipboardui.test.ts (+11 tests)
- ui/src/clipboard/HistoryPage.tsx (new)
- ui/src/clipboard/ClipboardWindow.tsx (历史 tab wiring, placeholder removed)
- ui/src/clipboard/EntryCard.tsx (export-only: ThumbTile/TintedTile)
- ui/src/i18n/zh.json (cliphist.* keys, placeholder key retired)

---

## Fix round 1 (review R1-1/2/3/4) — commit `fix(v4p2): 历史页三修——元行去重/预览兜底/位置游标分页`

All three Important findings plus the Minor confirmed real against the code. All four fixed in `ui/src/clipboard/HistoryPage.tsx`; no other file touched, no test-count change (pure component-behavior surface).

### R1-1 — file expanded meta line rendered twice
`FileExpandedBody` rendered `entrySubtitle(entry)` while the expanded-body shell (HistoryRow) renders it too → file entries showed 「N 个文件 · 大小(已收录 X/共 Y)」 twice. **Fix: removed the copy inside FileExpandedBody**; the shell-level meta line (before the kind fork) is now the single render point covering both kinds (zh single-source stays via `entrySubtitle`). Both doc comments updated to state the single-render contract.

### R1-2 — full-text block rendered empty while loading/failed
`shown = entry.text_truncated ? full : (entry.text ?? "")` → `full === null` (fetch pending or failed) rendered an EMPTY block, contradicting the module note 「预览文本始终在场兜底」. **Fix: `shown = full ?? (entry.text ?? "")`** — the list-page preview is always on screen; the full text replaces it in place when (and only when) it arrives. Loading/failed hint lines unchanged.

### R1-3 — deduped count used as daemon offset (deep pagination wedged by browsing)
`loadMore` fetched at `offset = entries.length` — but the daemon offset is POSITIONAL into the current list. Every copy captured during browsing inserts at the list head and shifts everything; after ≥60 cumulative inserts the window [length, length+60) fell entirely inside already-seen ids → fresh=0 → `exhausted` latch → deep pagination permanently dead until a full reload. The old comment's 「欠账由下一轮/整拉自愈」 did not hold. **Fix: positional cursor (`cursorRef`) separated from the display layer:**
- `loadMore` fetches at `offset = cursorRef.current` (with a defensive `offset >= total` early return) and advances the cursor by the **raw page length** (`offset + page.entries.length`) — display-layer id-dedupe is unchanged and no longer feeds back into the cursor; shifted-window ghost ids are re-fetched and swallowed by dedupe while the post-window new entries still land.
- **Cursor reset on all full-reload paths** — refreshKey / q-change / confirm all funnel through the single `reload()`, which now sets `cursorRef.current = page.entries.length` on success.
- **Cursor maintained on delete**: `onDelete` locates the deleted row via a new `entriesRef` mirror (effect-synced, CurrentPage `countRef` pattern — no ref writes during render, so the state updater stays pure under StrictMode double-invoke) and decrements the cursor when the row sat inside the consumed window [0, cursor) — a daemon-side tombstone shifts every later position left by one, so without this the next window would skip one entry per mid-browse delete.
- **`exhausted` latch re-tuned per review**: trips only when a page fetched at the advancing cursor yields zero NEW ids **AND** the updated cursor ≥ the response's total (`page.total`, authoritative at fetch time). A zero-fresh page with cursor still below total only means the window was all shift-ghosts — the next window still has new faces, so the loop must continue; it now does (each iteration advances the cursor by 60, bounded by total ≤ 1000), instead of latching on the first ghost-only window.

### R1-4 (minor) — hover-✕ tab-focusable while invisible
`opacity: 0 + pointerEvents: none` leaves the button in tab order. **Fix: `tabIndex={hovered && !expanded ? 0 : -1}`** plus `aria-hidden` mirrored to the same predicate; module doc wording corrected (it claimed visibility-based slotting; the actual mechanism is opacity + these two attributes).

Module doc pagination summary updated to name the positional cursor (raw-length advance / delete-decrement / reload-reset, dedupe display-only) — comments now state the actual semantics.

### Tests / commands / output

- `npx vitest run src/lib/clipboardui.test.ts`: **1 file / 28 tests PASS** (regression on the pure layer; fix surface is component behavior only).
- `npm test`: **69 files / 813 tests PASS**.
- `npm run build`: green (previewer build + tsc strict gate + vite build + wasm copy; `dist/clipboard.html` emitted).
- No Rust surface touched.
