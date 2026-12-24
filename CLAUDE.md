# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Build Commands

```bash
cargo build              # Debug build
cargo build --release    # Release build (optimized for size)
cargo run --release      # Build and run
cargo test               # Run all tests
cargo test test_name     # Run specific test
cargo clippy --all-targets -- -D warnings   # Lint exactly as CI does (must be clean)
```

The crate is Windows-only. From WSL/Linux, add `--target x86_64-pc-windows-gnu`
to build, clippy and test; the test executables run through WSL interop.

Windows process fixtures must run unattended. Launch native executables directly
with shell execution disabled; generated fixtures should live in local Windows
TEMP and use the GUI subsystem when they need no console. Shell-associated
`.cmd`/`.ps1` fixtures on WSL shares can trigger interactive security prompts.

### Benchmarking
`htop-win --benchmark=N [-d MS]` runs N refreshes and prints timing: collection,
draw (compose vs diff+output), rows repainted and bytes per frame, snapshot
pickup lag, and publish-to-frame latency (avg, max, p50, p99). Note the `=` in
`--benchmark=N`. For A/B comparisons between builds, add `-s PID`: with the
default CPU sort, tie order decides which processes are visible, so the two
builds would draw different content.

## Architecture

htop-win is a Windows htop clone with a custom TUI library. The codebase follows a clear separation:

### Core Modules

- **`main.rs`** - Entry point, terminal setup, event-driven main loop (see "Event Loop" below)
- **`app.rs`** - Application state (`App` struct), process sorting, tree building, dialogs (`DialogState` enum)
- **`data.rs`** - Background collector thread; publishes `SystemSnapshot`s through a capacity-one slot and takes back the process vec it replaced for reuse
- **`event_wait.rs`** - Waits on console input *or* a published snapshot (`WaitForMultipleObjects` on its own `CONIN$` handle plus an auto-reset event)
- **`input.rs`** - Keyboard and mouse event handling, dispatches to mode-specific handlers
- **`config.rs`** - Configuration struct (refresh rate, default settings)
- **`terminal.rs`** - Custom minimal TUI library replacing ratatui (~4000 lines incl. tests). Provides: Layout, Buffer, the retained `Compositor`, Terminal, Frame, and widgets (Block, Paragraph, Table, List, Scrollbar)
- **`numfmt.rs`** - Integer-math number formatting (byte-identical to `{:.1}`/`{:.0}`, without core::fmt's float machinery)
- **`json.rs`** - Minimal JSON parser for config files and language packs (replaces serde_json)
- **`i18n/`** - UI text: `en.rs` (the built-in English table), `pack.rs` (language registry, detection, download, cache); see "UI Text and Languages"

### System Module (`system/`)

- **`mod.rs`** - `SystemMetrics` struct aggregating all system data, refresh logic, Irix/Solaris CPU% scaling
- **`cpu.rs`** - Per-core CPU usage and user/system/IRQ/DPC breakdown via `NtQuerySystemInformation(SystemProcessorPerformanceInformation)` (with `NtQuerySystemInformationEx` across all processor groups >64 cores)
- **`d3dkmt.rs`** - GPU/NPU monitoring via D3DKMT statistics DDI, with viewport-scoped per-process queries, `D3DKMT_QUERYSTATISTICS_PROCESS` pre-filtering, verified handle caching, and 30s negative PPL caching
- **`memory.rs`** - Memory/swap stats via Windows API, `push_bytes()` formatter
- **`cache.rs`** - Unified process/exe-status/drive-letter caching and fused single-write-lock rate updates
- **`native.rs`** - Process enumeration and inline `SYSTEM_THREAD_INFORMATION` state derivation (`R`/`S`/`T`/`Z`) via `NtQuerySystemInformation`
- **`process.rs`** - Process metadata & control via Windows/NT APIs:
  - User lookup via process tokens (`get_process_owner`)
  - Full command lines via `NtQueryInformationProcess(ProcessCommandLineInformation)`
  - Priority/nice via `SetPriorityClass`, Efficiency Mode via `SetProcessInformation` (with Win10 fallback)
  - Terminate (`TerminateProcess`), Suspend (`NtSuspendProcess`), Resume (`NtResumeProcess`)
  - Architecture detection via `IsWow64Process2`

### UI Module (`ui/`)

- **`mod.rs`** - Main `draw()` function, layout calculation
- **`header.rs`** - CPU bars, memory bars, tasks/uptime display
- **`process_list.rs`** - Process table with sorting, selection, colors; painted row by row (no `Table` widget)
- **`text_pool.rs`** - Pooled strings for owned span text and vector recycling across lifetimes
- **`text_lines.rs`** - `TextLines`: a dialog's styled text in reused buffers, with word wrapping
- **`footer.rs`** - Function key bar, status line
- **`dialogs.rs`** - Modal dialogs (help, search, filter, kill confirm, process info)

## Key Patterns

### Dialog Race Condition Prevention
When opening dialogs (Kill, ProcessInfo), capture the target process immediately to prevent background refresh from changing what's displayed:
```rust
pub fn enter_kill_mode(&mut self) {
    if let Some(proc) = self.selected_process() {
        self.kill_target = Some((proc.pid, proc.name.clone(), proc.command.clone()));
        self.view_mode = ViewMode::Kill;
    }
}
```

### Key Event Filtering
Only handle `KeyEventKind::Press` to prevent "key bounce" issues:
```rust
if key.kind != KeyEventKind::Press {
    return false;
}
```

### Windows API Optimization
Process info collection combines multiple Windows API calls into single `OpenProcess`:
```rust
fn get_win_process_info(pid: u32) -> WinProcessInfo  // Gets priority + CPU time in one call
```

### Custom Terminal Library (terminal.rs)
Rendering is retained and row-granular:
- `Buffer` holds 32-byte cells (inline symbol, fg, bg, modifiers) plus per-row DIRTY/TOUCHED flags.
- The `Compositor` keeps its back buffer across frames. `Frame::paint_row(y, &RowSpec)` hashes exactly
  what paints the row (keyed SipHash). If the key matches the previous frame, the row is not touched at all.
  `Terminal::draw` then diffs only dirty rows against `front` (what the screen shows).
- `Layout.split()` handles `Constraint::Min` as flexible (expands to fill space)
- Widget styles: Apply background first, then render content to preserve span colors
- `Terminal` caches the console size. The main loop calls `refresh_size()` after each frame and on
  resize events, never before a draw: crossterm's `terminal::size()` costs ~80 µs per call on Windows.

### Base Layer vs Overlays (important when adding UI)
`ui::draw` calls `frame.begin(bg)`, paints the base layer (tab bar, header, process table, footer),
then `frame.finish_base()`. Everything drawn after that (dialogs, error banner) is an overlay.
- **Every base-layer write must go through `Frame::paint_row` / `Frame::paint_line`.** A direct
  buffer write or widget render in the base layer bypasses the row keys. It trips a debug assertion
  ("base-layer write outside Frame::paint_row"), and in release builds it forces a full repaint every frame.
- `RowSpec { x, width, base, segs }` must describe everything that paints the row, since it *is* the
  cache key. `RowSeg` takes a span slice, so callers can paint from a shared buffer (see
  `process_list::paint_table_row` and `header::paint_slots`).
- Overlays may write anywhere in the buffer. Rows they touch repaint on the next frame automatically.
  Dialogs put their text into a `TextLines` and draw it with `render_list_dialog`,
  `render_scrollable_dialog` or `draw_box` + `paint_lines`, not with `List`/`Paragraph` (those allocate).
- Keep frames allocation-free: owned span text and span vectors come from `ui::text_pool` (`pooled_fmt`,
  `pooled_spans`, then `recycle_span_vec` after painting). Prefer fixed-size span arrays or reused
  buffers over a `Vec` per line.

### Event Loop (main.rs)
- Input first: drain crossterm with `event::poll(Duration::ZERO)`, then block on
  `EventWait::wait`. That wait returns on console input, on a published snapshot
  (`SnapshotReceiver::notify_on_publish`), or at the housekeeping timeout. Snapshot pickup is ~15-25 µs.
- The collector wakes early (`DataCollector::wake`) when the UI changes refresh rate, pause state or
  the metadata it needs.
- Timed waits that pace work use `event_wait::DeadlineWait` (a high-resolution waitable timer).
  Never use a `Condvar` or millisecond timeout for them: on Windows those round up to the
  ~15.6 ms timer tick, so every collection would start late.
- Startup: the collector's first collection (`SystemMetrics::refresh_initial`) skips initial CPU priming
  and full D3DKMT adapter enumeration so the first frame renders immediately. `prime_cpu()` runs
  right after the first snapshot is published (priming NT CPU counters and enumerating GPU/NPU adapters),
  and the second sample follows 250 ms later. Keep slow one-time setup off the path to the first frame;
  `--benchmark` reports "First frame … after launch".
- Visible-row metadata: `enrich_viewport()` applies cached facts before the draw.
  `run_deferred_enrichment()` runs the Windows queries after the frame is out and requests a redraw.

### Display List (app.rs)
- `App::processes` is the collected list. The displayed rows are `DisplayRow`s that index into it
  (plus tree prefix/depth and the search flag). No per-snapshot clones.
- Invariant: `processes` is only replaced in `apply_snapshot`, which rebuilds the rows. It returns the
  replaced vec for the collector to reuse. A snapshot missing metadata the view needs is handed straight back.
- Read rows through `displayed(row)`, `displayed_len()`, `displayed_processes()` and `display_rows_from(start)`.
- Sorting: `sort_entry()` builds `(key, index)` pairs during the filter pass and `sort_order()` sorts them.
  Ties keep collector order. A new sortable column needs a key in `sort_key()`; the key-sort test covers every column.

### UI Text and Languages (i18n/)
- Every string the TUI shows comes from `App::tr` (`&'static Strings`). Never write an English literal
  in drawing code or in a status/error message: add a field to `src/i18n/en.rs`, the same key to every
  `lang/*.json`, and update the pack's SHA-256 in `LANGUAGES` (`cargo test` fails with the new hash).
- Whole sentences with placeholders only: `fill(tr.suspend_done, &[&name])`. Never join translated fragments.
- Only English is in the exe. F2 -> Language downloads `lang/<tag>.json` **at the tag of the running
  version**, accepts it only if it matches the pinned hash, and caches it in `%APPDATA%\htop-win\lang`.
  A pack change therefore reaches users with the next release. Nothing is downloaded until a language is chosen.
- Display names and identifiers are separate. Draw `SortColumn::label(tr)`, `ScreenTab::title(tr)` and
  `ColorScheme::name(tr)`; config.json and `--sort` keep the English `SortColumn::name()`, `ScreenTab::name`
  and `ColorScheme::as_str()`.
- Not translated: process/user names, key names, units, `--sort` names, installer/benchmark/debug output,
  and low-level error detail. `--help` is translated on a console only; a pipe gets English.
- `col_*`, `class_*` and `cell_*` have a maximum width (`pack::max_cells`); wider ones show in English.
  `process_list::place_columns` gives a heading longer than its values only room that is to spare.
  In a narrow window it takes the blanks around values first (`tight_width`), so every number is whole
  from 80 columns up. A number that still does not fit ends in `…` (`fit_number`): a PID cut to fewer
  digits is a wrong PID. A new column needs a `tight_width`.
- Measure text in terminal cells, not `chars().count()` or `{:<n}`: use `ui::pad_cells`,
  `ui::push_cells`, `dialogs::dialog_width`. A Chinese character takes two cells.
- Borrow translated text (`Span::raw(tr.x)`) on the main screen; `fill` and `pad_cells` write into the
  final string. `tests/draw_allocations.rs` fails if a warm main screen or dialog allocates in any
  language: it draws `common::dialogs`.
- Nothing but reading and parsing the pack (~0.3 ms) may happen before the first frame. Its hash is
  checked afterwards, on the refresh thread.
- Dialogs grow to fit their text: size a list with `dialogs::list_width`, and never assume a text fits
  one line. The function key bar shares its line by need (`footer::LabelWidths`).
- `Language::for_locale` maps Windows locales: `zh-TW`/`HK`/`MO` and `zh-Hant*` to `zh-Hant`, other `zh` to
  `zh-Hans`, every `pt` to `pt-BR`.
- `tests/common/packs.rs` lists the packs; every language test runs over all of them. `tests/i18n_fit.rs`
  draws every dialog and message wide and at 80/120 columns and lists texts that get cut;
  `tests/i18n_render.rs` checks alignment, headings, clicks and leftover English. A new dialog goes into
  `common::dialogs`. Translator guide: `docs/translating.md`.

### Render Verification
- `tests/retained_render.rs` is the differential gate. Retained frames must equal a from-scratch
  render cell for cell over a 2,000-step random walk, plus dirty-row budgets.
- Both sides of that gate use the same widgets and paint code, so it cannot catch a bug they share.
  Before rewriting a renderer, capture digests of full renders from the old code over a seeded random
  walk (in a scratch copy), then compare the new code against them.
- `tests/visual_test.rs` has reusable `App`/`ProcessInfo` fixtures that render with `ui::draw` into a `Buffer`.

## Dependencies

Minimal dependency set for small binary size:
- `crossterm` - Terminal events and manipulation
- `windows` - Direct Windows API bindings (no sysinfo wrapper)
- `bitflags` - Modifier flags for terminal styling
- `unicode-width` - Character width calculation
- `lexopt` - Lightweight argument parsing

## Releases & Auto-Update

### Creating a Release
1. Bump the version: `python3 bump-version.py patch` (updates `Cargo.toml` and `media/htop.rc`)
2. Commit and push changes; wait for CI (clippy with `-D warnings`, tests, release build) to pass
3. Create annotated tag; the tag message becomes the GitHub release notes:
   `git tag -a v0.0.X -F release-notes.md` (first line `htop-win v0.0.X`, then summary and sections)
4. Push tag: `git push origin v0.0.X`
5. GitHub Actions (`.github/workflows/release.yml`) automatically:
   - Builds for x86_64 (amd64) and aarch64 (arm64)
   - Creates release with `htop-win-amd64.exe` and `htop-win-arm64.exe`

### Auto-Update Flow (`installer.rs`)
1. **Background check**: 3 seconds after startup, spawns thread to check GitHub API
2. **Architecture detection**: Selects correct binary (amd64/arm64) based on `cfg!(target_arch)`
3. **Download**: Downloads to `%TEMP%\htop-win-update.exe`
4. **Verify**: `open_verified_update()` (decisions in `update_trust.rs`, tested on any host) holds
   the file open without write/delete sharing and requires, failing closed:
   WinVerifyTrust success; a primary signer chain of exactly CN/O "Fara Technologies LLC" →
   a Microsoft EOC CA → "Microsoft ID Verified Code Signing PCA 2021" → "Microsoft Identity
   Verification Root Certificate Authority 2020", with the Trusted Signing EKU; and VERSIONINFO
   ProductName/InternalName "htop-win", OriginalFilename "htop-win.exe", FileVersion equal to the
   release and newer than the running build. It runs before a download is staged (revocation
   checked online) and again before any install, until the copy completes.
5. **Notification**: Shows "Update vX.Y.Z downloaded. Restart to apply." in status bar
6. **Apply on restart**: Before UI starts, `apply_pending_update()`:
   - Re-verifies the staged file (no network: revocation was checked at staging); deletes it if it fails
   - Copies directly from the verified `File` handle (`install_verified_file`) to a sibling temp file
   - Renames running `htop.exe` → `.htop-win-old-{id}.exe` (unique name so a locked older instance never blocks a second update) and promotes the replacement
   - Sweeps old temp and `.htop-win-old-*.exe` / legacy `.exe.old` backup files
