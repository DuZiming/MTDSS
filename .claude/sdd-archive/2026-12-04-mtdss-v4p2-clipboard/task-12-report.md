# Task 12 Report: 当前页(叠卡+滚轮翻面+确定)

**Status: COMPLETE** — 1 commit on v4p2 (`fbbb9aa`), all gates green.

## Commits

1. `fbbb9aa` feat(v4p2): 当前页叠卡(每终端最新/滚轮翻面/确定置顶)

## TDD sequence honored

Red first: `npx vitest run src/lib/clipboardui.test.ts` → FAIL (module missing, 20 tests authored) → implement → green. (One test-fixture bug of my own caught by red-green: pc-a's expected newest id was wrong in the fixture; fixed the test, not the code.) Mid-task design change (deviceDotVar → deviceColorMap, see Finding 1) shrank the test file to 17 tests, all green.

## Test / gate summary

- `npx vitest run src/lib/clipboardui.test.ts`: 17/17 PASS.
- `npm test`: **69 files / 802 tests PASS** (was 68/785; +1 file +17 tests).
- `npm run build`: tsc gate + vite build + wasm copy green; `ui/dist/clipboard.html` emitted (clipboard chunk 12.51 kB).
- `cargo check` in ui/src-tauri: green (capabilities change validated; had to re-copy `target/release/{mtdss,mtdssd}.exe` from the main checkout into the worktree first — Task 11's copies had been cleaned; vendor-dll/*.dll were still present).
- `cargo test` in ui/src-tauri: 9 passed / 1 ignored (unchanged from Task 11).

## What was done

### Carried MUST-FIX (Task 11 review) — done first
- `ui/src-tauri/capabilities/default.json`: `windows` array now `["main","preview-popout","preview-popout-*","clipboard"]` (description updated).
- `ClipboardWindow.tsx`: self-listen `daemon://open-clipboard` (via `clipboardPageRequested`) → `openClipboardWindow()` (focus-if-exists). Main window's listener untouched. Hotkey now works when the main window is closed (tray mode): the single-instance forward reaches the clipboard window itself.

### clipboardui.ts (pure, zh single-source per filetype.ts precedent) + clipboardui.test.ts
- `currentCards(entries)`: per `last_device` keep max `last_copied_ms`; same-device tie → smaller id wins (deterministic, order-independent); overall sort desc with cross-device tie → id asc. Zero-entry devices can't appear (projection only sees present `last_device`). Pure, input untouched. **Client-side re-projection is deliberate**: daemon already projects the current page, but Task 14's `mergeIncoming` merges increments client-side, so CurrentPage keeps raw entries and re-derives cards through the same pipe (idempotent today, required after merge).
- `relTime(ms, now)`: five bands — 刚刚 (<60s, negative diff/clock-skew safe) / N 分钟前 ([60s,60m), floor) / N 小时前 ([60m,24h), floor; cross-midnight stays in hours band — <24h wins over calendar) / 昨天 HH:mm (local calendar yesterday, minute zero-padded) / YYYY-MM-DD (older, zero-padded). Boundaries pinned: 59s/60s/90s/120s/59m/60m/90m/23h/24h/cross-midnight/yesterday-09:30/前天.
- `humanSize(bytes)`: B/KB/MB/GB, 1024-base, 1 decimal from KB up, **GB-capped (no TB)**; 0/1/1023/1024/1536/1MB/5.2MB/1GB/1024GB pinned.
- `entrySubtitle(e)`: text → 「文字 · N 字」; files → 「N 个文件 · 1.5 KB」; truncated_total set → appends 「(已收录 64/共 100)」 using files.length / truncated_total.
- `kindText(kind)`: 文字/文件 (peek line).
- Dropped my initial `deviceDotVar` hash (see Finding 1).

### EntryCard.tsx (card face, text/files variants)
- Header: device dot (8px, `deviceColorMap` color, fallback `var(--muted)`) + device name (devices snapshot, fallback id) + relTime; chip = `entrySubtitle` (ellipsis-safe).
- Text card: `pre-wrap` 6-line clamp preview from `WireEntry.text`; `text_truncated` → trailing 「…」.
- File card: up to 4 tiles 64px (5 tiles total with 「+N」 must fit 420px card body ≈366px: 5×64+4×8=352 — 72px would clip the +N tile); thumbs lazy via `getThumb` with **module-scope cache keyed `${id}:${index}` storing the promise** (concurrent dedup; immutable per key, no invalidation face); `<img src=data:image/jpeg;base64,…>` (CSP `img-src data:` verified present); missing/failed thumb → type-tinted placeholder square (`fileTypeTintKey` → `--icon-tint-*` via `color-mix` 10% over `--rowhair` + `IcFileTyped`; generic/folder → `--icon-file-edge` fallback, mirroring icons.tsx TINT_FILL ruling); 「+N」 tile when `max(0, (truncated_total ?? thumbs_n) - 4) > 0` (truncated entries with ≤4 thumbs still surface the total); file names line (first 3 names、-joined + ellipsis) + 「共 {humanSize(total_size)}」 line.
- Bottom 12px peek strip: `{device} · {relTime} · {kind}` at 10px/12px line-height — the only visible edge when the card sits behind.

### CurrentPage.tsx (stack + wheel + confirm + states)
- Data: `listClipboard("current")` + `daemonDevices()` in parallel (devices failure degrades to id/neutral dot, never blocks cards). `refreshKey?: number` prop re-runs the load (Task 14 wiring point).
- Wheel: **native non-passive** `addEventListener("wheel", {passive:false})` on the stack container (React root wheel is passive — `onWheel` preventDefault would be a no-op), bound in an effect keyed on `cardsPresent` (binding on mount would miss — stackRef is null in the loading branch; caught in self-review). Delta accumulation threshold 24 (trackpad momentum flips one notch, not N events per stream), deltaY-or-deltaX (whichever larger), index clamped [0, n-1], n≤1 inert. Browse-only: zero clipboard side effects; confirm only via the button.
- Stack: cards absolutely positioned, `bottom: 48px` reserve; depth d = j−idx; translateY(min(max(d,0),4)×12px); zIndex top = n+1, others n−j (deck order preserved among behind cards); passed cards (j<idx) sit exactly behind the top at offset 0, pointer-events none; depth>4 faded out. 150ms transform transition.
- 确 定: disabled while in-flight (opacity + disabled); success → toast 「已置顶」 (2s, single-slot pill, toast-bg/fg tokens) + reload + flip→0 (置顶 reorders); failure → inline error line in the bottom bar (`--err`, role=alert, 4s auto-clear), order untouched. Reload failure with old data keeps old cards silently; first-pull failure → error face with 重试 button (`common.retry`).
- Empty state: centered guide 「在任意应用按 Ctrl+C,或点右上「导入系统剪切板」;开启自动捕获请点 ⚙」 (forward-references Task 14's import button, per spec text).
- Bottom bar: left 「N 张卡 · 滚轮翻面」 (i18n {{count}}), right accent 确 定 button (`--accent`/`--on-accent`).
- Styling: React inline styles + themes.css tokens only, zero literal colors (house discipline, ClipboardWindow-shell precedent). i18n keys added under new `clipcur.*` section in zh.json (zh-only i18n house setup; same necessary-file exception as Task 11, see Finding 3).

### ClipboardWindow.tsx
- 当前 tab renders `<CurrentPage />`; 历史 tab keeps the placeholder (Task 13). Content container restructured to flex-column fill (no centering) with the placeholder centered inside its own wrapper. Module doc updated.

## Self-review checklist

- currentCards tie-breaks pinned (same-device + cross-device). ✓
- relTime five bands pinned at 60s/60m/24h/cross-midnight/yesterday-midnight boundaries. ✓
- humanSize pinned at 1024 boundaries + GB cap. ✓
- Wheel never confirms; index clamps at both ends; preventDefault via non-passive native listener (page can't scroll); binding survives the loading→stack branch transition. ✓
- Confirm disabled in-flight; success toast + reload; RPC failure → inline error line. ✓
- Thumbs lazy (mount) + promise-dedup cache; missing → tinted placeholder; +N = max(0, (truncated_total ?? thumbs_n) − 4). ✓
- capabilities "clipboard" added + self-listen wired. ✓
- vitest (802) + tsc + vite build + cargo check + cargo test all green. ✓

## Findings / notes for controller

1. **Device badge uses the product's canonical palette, not an ad-hoc hash.** Brief says "colored dot + name" without pinning the color system. I first built a 7-tint hash (`deviceDotVar`) but replaced it with the existing `deviceColorMap` + 64-color palette (lib/favorites.ts, user-curated in V3-3 spec §13.4, byte-pinned by favorites.test.ts, Swift-mirrored) plus `daemonDevices()` for names — the product's one true device-identity color source, so any future device-dotted surface stays consistent. Consequence: CurrentPage needs the devices snapshot (parallel fetch, degrade-safe). The palette hexes are consumed from the existing module, not re-invented (source-level color discipline intact — no literals in new files).
2. **+N tile semantics**: `truncated_total` wins over `thumbs_n` as the total when present (验收线 2b: >64 files must show 截断); thumbs-only counting would hide truncation when thumbs_n ≤ 4.
3. **zh.json edit was necessary** for the new UI strings (empty guide, confirm button, toast, hint, states) despite not being in the file list — zh-only i18n, no other locale file exists (same precedent as Task 11 report finding 4).
4. **Known noise, not committed**: `ui/previewer/src/pdf-worker-vendor.mjs` shows as modified after `npm run build` — verified zero content diff (numstat empty; LF→CRLF touch), left unstaged (same as Task 11).
5. **Environment**: re-copied `ui/src-tauri/target/release/{mtdss,mtdssd}.exe` from the main checkout (gitignored, Task 11 same fix) for cargo check resource validation.
6. StrictMode double-mount is safe: thumb promise cache dedups the twin fetch; wheel listener bind/unbind symmetric; reload is an idempotent read.
7. Manual visual sanity (flip feel, toast position, dark theme) is deferred to the smoke wave per brief.

## Files touched

Absolute paths (worktree root `C:\Users\Administrator\Desktop\MTDSS\.claude\worktrees\v4p2-clipboard`):
- ui/src-tauri/capabilities/default.json (carried fix)
- ui/src/clipboard/ClipboardWindow.tsx (self-listen + CurrentPage wiring)
- ui/src/clipboard/CurrentPage.tsx (new)
- ui/src/clipboard/EntryCard.tsx (new)
- ui/src/lib/clipboardui.ts (new)
- ui/src/lib/clipboardui.test.ts (new)
- ui/src/i18n/zh.json (clipcur.* keys)

---

## Fix round 1 (review F1/F2/F3 + M②) — commit `fix(v4p2): 当前页三修——缩略图缓存上界/动量单档/滚轮监听复挂`

All four findings confirmed real against the code (including F2: my original report's "trackpad momentum flips one notch" claim was wrong — the accumulate→threshold→reset loop re-armed on every threshold crossing, so one flick's momentum tail = dozens of flips).

### What changed

**F1 — thumb cache unbounded + failure permanently cached** (`EntryCard.tsx`):
- Cache now capped at `THUMB_CACHE_CAP = 400` keys with FIFO trim (Map insertion order = iteration order; loop deletes oldest after each insert, guard against deleting the just-inserted key). ~1-2 MB worst case, window-lifetime-safe.
- Failures are **not** cached: the promise's `.catch` deletes the key from the Map before returning null, so a transient daemon hiccup leaves the slot absent and the next render retries. Successes are immutable per `(id,index)` and stay. Insertion is synchronous (concurrent callers share one Promise — dedup preserved).

**F2 — momentum multi-flip** (`CurrentPage.tsx`):
- Replaced accumulate→threshold→reset with **single-notch-per-gesture semantics**: quiet gap > `QUIET_WHEEL_MS` (160ms, measured via `performance.now()` monotonic) = new gesture → reset accumulator + latch; within a gesture the first threshold crossing flips once and latches; further deltas of the same gesture (trackpad momentum tail, hundreds of px over dozens of events) are swallowed by the latch until a true quiet gap opens the next gesture. Mouse notch (~100px, intervals > 160ms) still flips once per notch. Comments rewritten to match actual behavior (old comment claimed the wrong semantics).

**F3 — wheel listener dead after empty→refill** (`CurrentPage.tsx`):
- Effect key renamed to `stackMounted = cards != null && cards.length > 0` (was `cardsPresent = cards != null`, which stays true for the empty array). Deck draining to 0 unmounts the stack div (unbind on cleanup); entries reappearing flips the dep true → effect re-runs → listener rebinds on the fresh node. Covers loading→stack and empty→refill alike.

**M② — skip rendering passed cards** (`CurrentPage.tsx`):
- `cards.map` returns `null` for `j < idx` — flipped-past (newer) cards no longer enter the DOM at all (they were fully covered, pointer-events-none). Flip-down animation unchanged; flip-up now pops the new top card in while the old top still slides down 12px (keyed by entry id, so re-mounting is stable; thumb state re-hydrates from the module cache instantly).

### Tests / commands / output

- `npx vitest run src/lib/` (pure-fn regression incl. clipboardui/clipboardwire): **34 files / 489 tests PASS**.
- `npm test`: **69 files / 802 tests PASS** (unchanged — fix surface is component behavior, no new pure fns).
- `npm run build`: green (tsc gate + vite build + wasm copy, `dist/clipboard.html` emitted).
- No Rust surface touched this round; `cargo check` result from the base commit still stands (capabilities unchanged since `fbbb9aa`).
