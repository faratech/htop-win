use crate::terminal::{Color, Frame, Modifier, Rect, RowSeg, RowSpec, Span, Style};

use crate::app::{App, ColumnBounds, SortColumn, WindowsPriorityClass};
use crate::i18n::Strings;
use crate::system::ProcessArch;
use crate::ui::colors::Theme;
use std::fmt::Write as _;
use unicode_width::UnicodeWidthStr;

use super::text_pool::{
    pooled_fmt, pooled_spans, pooled_string, recycle_span_vec, recycle_spans, recycle_string,
    recycle_vec,
};
use super::{push_cells, push_cells_right};

/// Format into a pooled String (recycled after its row is painted).
macro_rules! pfmt {
    ($($arg:tt)*) => {{ pooled_fmt(format_args!($($arg)*)) }};
}

/// Float cells: exact integer-tenths formatting straight into a pooled
/// string (replaces format!'s float machinery on the hottest cells).
macro_rules! fmt_tenths {
    ($val:expr, $width:expr) => {{
        let mut s = pooled_string();
        crate::numfmt::tenths_into(&mut s, $val, $width);
        s
    }};
}

/// Scaled byte cells with a unit suffix, same pooled-string treatment.
macro_rules! fmt_scaled_bytes {
    ($bytes:expr, $pow:expr, $unit:literal) => {{
        let mut s = pooled_string();
        crate::numfmt::scaled_bytes_into(&mut s, $bytes, $pow);
        s.push_str($unit);
        s
    }};
}

/// Push CPU time spans, multi-colored like htop's Row_printTime (one span
/// when colors are uniform: selected or !highlight_large_numbers).
#[inline]
fn push_time_colored(
    out: &mut Vec<Span<'_>>,
    duration: std::time::Duration,
    theme: &Theme,
    is_selected: bool,
    highlight_large_numbers: bool,
) {
    let total_secs = duration.as_secs();
    let centis = duration.subsec_millis() / 10;

    // Zero time - always show in shadow (use static str, no allocation)
    // Format: " 0:00.00" (8 chars, consistent with other formats)
    if total_secs == 0 && centis == 0 {
        let shadow = if is_selected {
            theme.selection_fg
        } else {
            theme.process_shadow
        };
        out.push(Span::styled(" 0:00.00", Style::default().fg(shadow)));
        return;
    }

    let total_mins = total_secs / 60;
    let total_hours = total_mins / 60;
    let total_days = total_hours / 24;
    let secs = total_secs % 60;
    let mins = total_mins % 60;
    let hours = total_hours % 24;

    // Fast path: uniform color (selected or no highlighting)
    let use_uniform = is_selected || !highlight_large_numbers;
    let base_color = if is_selected {
        theme.selection_fg
    } else {
        theme.process
    };

    // Every scale renders at exactly 8 characters so the column stays aligned
    // no matter which scale a value falls into:
    // Minutes: " M:SS.cc"      -> "{:2}:{:02}.{:02}"
    // Hours:   "HHhMM:SS"      -> "{:2}h{:02}:{:02}"
    // Days:    "DDDd HHh"      -> "{:3}d {:02}h"
    // Years:   "YYYyDDDDd"     -> "{:3}y{:03}d"
    // (Only absurd runtimes - 1000+ years of CPU time - can exceed this.)
    if use_uniform {
        // Single span - no multi-color needed
        let text = if total_mins < 60 {
            pfmt!("{:2}:{:02}.{:02}", total_mins, secs, centis)
        } else if total_hours < 24 {
            pfmt!("{:2}h{:02}:{:02}", total_hours, mins, secs)
        } else if total_days < 365 {
            pfmt!("{:3}d {:02}h", total_days, hours)
        } else {
            let years = total_days / 365;
            let days = total_days % 365;
            pfmt!("{:3}y{:03}d", years, days)
        };
        out.push(Span::styled(text, Style::default().fg(base_color)));
        return;
    }

    // Multi-color path (highlight_large_numbers enabled, not selected)
    let hour_color = theme.process_megabytes;
    let day_color = theme.process_gigabytes;
    let year_color = theme.large_number;

    if total_mins < 60 {
        out.push(Span::styled(
            pfmt!("{:2}:{:02}.{:02}", total_mins, secs, centis),
            Style::default().fg(base_color),
        ));
    } else if total_hours < 24 {
        out.push(Span::styled(
            pfmt!("{:2}h", total_hours),
            Style::default().fg(hour_color),
        ));
        out.push(Span::styled(
            pfmt!("{:02}:{:02}", mins, secs),
            Style::default().fg(base_color),
        ));
    } else if total_days < 365 {
        // "{:3}d " (5) + "{:02}h" (3) = same 8-char width as the other scales
        out.push(Span::styled(
            pfmt!("{:3}d ", total_days),
            Style::default().fg(day_color),
        ));
        out.push(Span::styled(
            pfmt!("{:02}h", hours),
            Style::default().fg(hour_color),
        ));
    } else {
        let years = total_days / 365;
        let days = total_days % 365;
        out.push(Span::styled(
            pfmt!("{:3}y", years),
            Style::default().fg(year_color),
        ));
        out.push(Span::styled(
            pfmt!("{:03}d", days),
            Style::default().fg(day_color),
        ));
    }
}

/// Push byte-count spans, multi-colored like htop's Row_printKBytes (one
/// span when colors are uniform: selected or !highlight_large_numbers).
#[inline]
fn push_bytes_colored(
    out: &mut Vec<Span<'_>>,
    bytes: u64,
    pad_width: usize,
    theme: &Theme,
    is_selected: bool,
    highlight_large_numbers: bool,
) {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    const TB: u64 = GB * 1024;
    const SPACES: &str = "                ";

    let start_len = out.len();
    let base_color = if is_selected {
        theme.selection_fg
    } else {
        theme.process
    };

    // Fast path: uniform color (selected or no highlighting)
    if is_selected || !highlight_large_numbers {
        let (unit, power) = match bytes {
            TB.. => ("T", 40),
            GB.. => ("G", 30),
            MB.. => ("M", 20),
            KB.. => ("K", 10),
            _ => ("B", 0),
        };
        let mut text = pooled_string();
        if power == 0 {
            let _ = write!(text, "{bytes}");
        } else {
            crate::numfmt::scaled_bytes_into(&mut text, bytes, power);
            // From 10 up, a narrow column gets whole units ("1023M" for
            // "1023.0M"), like the multi-color path below.
            if text.len() + 1 > pad_width && bytes >> power >= 10 {
                text.clear();
                let _ = write!(text, "{}", crate::numfmt::scaled_round0(bytes, power));
            }
        }
        text.push_str(unit);
        let len = text.len();
        if len < pad_width {
            out.push(Span::raw(&SPACES[..(pad_width - len).min(SPACES.len())]));
        }
        out.push(Span::styled(text, Style::default().fg(base_color)));
        return;
    }

    // Multi-color path (highlight_large_numbers enabled, not selected)
    let color_mb = theme.process_megabytes;
    let color_gb = theme.process_gigabytes;
    let color_tb = theme.large_number;

    if bytes >= TB {
        out.push(Span::styled(
            fmt_scaled_bytes!(bytes, 40, "T"),
            Style::default().fg(color_tb),
        ));
    } else if bytes >= GB {
        // floor(bytes*10 / 2^30) reproduces the old float truncation exactly
        let tenths_total = (u128::from(bytes) * 10 / (1u128 << 30)) as u64;
        if tenths_total < 100 {
            let (int_part, dec_part) = (tenths_total / 10, tenths_total % 10);
            out.push(Span::styled(
                pfmt!("{}", int_part),
                Style::default().fg(color_gb),
            ));
            out.push(Span::styled(
                pfmt!(".{}G", dec_part),
                Style::default().fg(color_mb),
            ));
        } else {
            out.push(Span::styled(
                pfmt!("{}", crate::numfmt::scaled_round0(bytes, 30)),
                Style::default().fg(color_gb),
            ));
            out.push(Span::styled("G", Style::default().fg(color_mb))); // Use static str
        }
    } else if bytes >= MB {
        let tenths_total = (u128::from(bytes) * 10 / (1u128 << 20)) as u64;
        if tenths_total < 100 {
            let (int_part, dec_part) = (tenths_total / 10, tenths_total % 10);
            out.push(Span::styled(
                pfmt!("{}", int_part),
                Style::default().fg(color_mb),
            ));
            out.push(Span::styled(
                pfmt!(".{}M", dec_part),
                Style::default().fg(base_color),
            ));
        } else {
            out.push(Span::styled(
                pfmt!("{}M", crate::numfmt::scaled_round0(bytes, 20)),
                Style::default().fg(color_mb),
            ));
        }
    } else if bytes >= KB {
        out.push(Span::styled(
            pfmt!("{}K", crate::numfmt::scaled_round0(bytes, 10)),
            Style::default().fg(base_color),
        ));
    } else {
        out.push(Span::styled(
            pfmt!("{}B", bytes),
            Style::default().fg(base_color),
        ));
    }

    // Right-align to `pad_width` so non-zero values align with `{:>N}` zero values.
    let total_len: usize = out[start_len..].iter().map(|s| s.content.len()).sum();
    if total_len < pad_width {
        out.insert(
            start_len,
            Span::raw(&SPACES[..(pad_width - total_len).min(SPACES.len())]),
        );
    }
}

/// Check if path starts with a common Windows system path prefix
/// Returns the length of the prefix if found, or 0 if not a system path
/// Like htop's shadowDistPathPrefix feature for /usr/bin/, /lib/, etc.
/// Optimized: uses case-insensitive byte comparison without allocation
#[inline]
fn get_shadow_prefix_len(path: &str) -> usize {
    // Check common Windows system path prefixes (order: longer prefixes first)
    // Using byte-level case-insensitive comparison to avoid allocation
    const SHADOW_PREFIXES: &[&[u8]] = &[
        b"c:\\windows\\system32\\",
        b"c:\\windows\\syswow64\\",
        b"c:\\windows\\",
        b"c:\\program files (x86)\\",
        b"c:\\program files\\",
        b"c:\\programdata\\",
    ];

    let path_bytes = path.as_bytes();
    let offset = usize::from(path_bytes.first() == Some(&b'"'));
    let slice = &path_bytes[offset..];
    for prefix in SHADOW_PREFIXES {
        if slice.len() >= prefix.len() && slice[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return offset + prefix.len();
        }
    }
    0
}

/// A process state as the S column shows it.
fn status_text(status: u8, tr: &Strings) -> &'static str {
    match status {
        b'R' => tr.cell_running,
        b'S' => tr.cell_sleeping,
        b'D' => tr.cell_disk_wait,
        b'I' => tr.cell_idle,
        b'Z' => tr.cell_zombie,
        b'T' => tr.cell_stopped,
        _ => tr.cell_unknown,
    }
}

/// Cells taken by the widest process state.
fn status_width(tr: &Strings) -> usize {
    widest(b"RSDIZT?".iter().map(|&status| status_text(status, tr)))
}

/// Cells taken by the widest priority class.
fn class_width(tr: &Strings) -> usize {
    widest(
        WindowsPriorityClass::all()
            .iter()
            .map(|class| class.short_name(tr)),
    )
}

fn widest(texts: impl Iterator<Item = &'static str>) -> usize {
    texts.map(UnicodeWidthStr::width).max().unwrap_or(0)
}

/// The width a column's values need.
fn value_width(col: SortColumn, tr: &Strings) -> u16 {
    match col {
        SortColumn::Status => status_width(tr) as u16 + 2, // the efficiency-mode leaf
        _ => col.width(),
    }
}

/// Whether a column's values are numbers or other ASCII text aligned to the
/// right, for [`fit_number`].
fn is_number(col: SortColumn) -> bool {
    !matches!(
        col,
        SortColumn::User
            | SortColumn::PriorityClass
            | SortColumn::Status
            | SortColumn::Elevated
            | SortColumn::Efficiency
            | SortColumn::Command
    )
}

/// The least a column needs to show its usual values whole: their longest text
/// without the blanks that set it off. Names can lose their end, so the user
/// column asks for less than its values take.
fn tight_width(col: SortColumn, tr: &Strings) -> u16 {
    match col {
        SortColumn::Pid | SortColumn::PPid => 6,
        SortColumn::User => 5,
        SortColumn::Priority | SortColumn::Threads | SortColumn::Arch => 3,
        SortColumn::PriorityClass => class_width(tr) as u16,
        SortColumn::Status => value_width(col, tr),
        // "1023M"; "100.0" and "12345" are as long.
        SortColumn::Virt
        | SortColumn::Res
        | SortColumn::Shr
        | SortColumn::IoRate
        | SortColumn::IoReadRate
        | SortColumn::IoWriteRate
        | SortColumn::IoRead
        | SortColumn::IoWrite
        | SortColumn::GpuMem
        | SortColumn::NpuMem
        | SortColumn::Cpu
        | SortColumn::Gpu
        | SortColumn::Npu
        | SortColumn::HandleCount => 5,
        SortColumn::Mem => 4,
        SortColumn::Time => 8,      // "12h34:56"
        SortColumn::StartTime => 6, // "12d23h"
        SortColumn::Elevated | SortColumn::Efficiency => 2,
        SortColumn::Command => 7, // "svchost"
    }
}

/// Fit a number (ASCII `spans`) into a column narrower than
/// the one it was padded for. The blanks in front go first. Digits that still
/// find no room end in "…", so a cut number never passes for a smaller one.
fn fit_number(spans: &mut [Span<'_>], width: usize) {
    use std::borrow::Cow;

    let total: usize = spans.iter().map(|span| span.content.len()).sum();
    let mut surplus = total.saturating_sub(width);
    for span in spans.iter_mut() {
        let blanks = span.content.bytes().take_while(|&b| b == b' ').count();
        let cut = blanks.min(surplus);
        surplus -= cut;
        match &mut span.content {
            Cow::Borrowed(text) => *text = &text[cut..],
            Cow::Owned(text) => drop(text.drain(..cut)),
        }
        if surplus == 0 {
            return;
        }
        if !span.content.is_empty() {
            break;
        }
    }

    // Emptied, not removed: the strings go back to the pool with the row.
    let mut room = width.saturating_sub(1);
    let mut marked = false;
    for span in spans {
        let kept = span.content.len().min(room);
        let cut_here = kept < span.content.len() && !marked;
        match &mut span.content {
            Cow::Borrowed(text) if cut_here && kept == 0 => *text = "…",
            Cow::Borrowed(text) => *text = &text[..kept],
            Cow::Owned(text) => {
                text.truncate(kept);
                if cut_here {
                    text.push('…');
                }
            }
        }
        marked |= cut_here;
        room = if marked { 0 } else { room - kept };
    }
}

/// Place `columns` across `area`, into the reused `bounds`. The table paints at
/// these positions and mouse clicks are resolved against them.
///
/// When the sum of value widths exceeds the available area, the fixed-width
/// (non-Command) columns shrink so every column stays visible instead of getting
/// cut off at the right edge: first by the blanks around their values, then, if
/// that is not enough, in proportion. Room to spare goes to headings that are
/// longer than their column's values, and what is left to the command.
pub(super) fn place_columns(
    bounds: &mut Vec<ColumnBounds>,
    columns: &[SortColumn],
    area: Rect,
    tr: &Strings,
) {
    /// Minimum rendered width for any non-Command column — picked so values like
    /// small PIDs (`123`) and short user names (`root`) stay legible.
    const MIN_COL_WIDTH: u16 = 3;
    /// How much width to leave for the Command column when the rest has to
    /// shrink. Command is the most important field, so keep it readable.
    const COMMAND_RESERVE: u16 = 12;
    /// What long headings leave of it: a program's name.
    const COMMAND_BESIDE_HEADINGS: u16 = 16;

    bounds.clear();
    bounds.extend(columns.iter().map(|&column| ColumnBounds {
        column,
        x: 0,
        width: value_width(column, tr),
    }));

    let spacing_total = COLUMN_SPACING * (columns.len().saturating_sub(1) as u16);
    let available = area.width.saturating_sub(spacing_total);
    let is_fixed = |bound: &&mut ColumnBounds| bound.column != SortColumn::Command;
    let fixed_sum = |bounds: &[ColumnBounds]| -> u16 {
        bounds
            .iter()
            .filter(|bound| bound.column != SortColumn::Command)
            .map(|bound| bound.width)
            .sum()
    };
    let has_command = columns.contains(&SortColumn::Command);
    let command_reserve = if has_command { COMMAND_RESERVE } else { 0 };
    let fixed_natural = fixed_sum(bounds);

    if fixed_natural + command_reserve <= available {
        let command_width = if has_command {
            COMMAND_BESIDE_HEADINGS
        } else {
            0
        };
        let mut spare = available.saturating_sub(fixed_natural + command_width);
        // One cell per column and round, so short headings are whole first.
        let mut widened = true;
        while std::mem::take(&mut widened) {
            for bound in bounds.iter_mut() {
                let heading = bound.column.label(tr).width() as u16 + 1; // the sort arrow
                if spare > 0 && bound.width < heading {
                    bound.width += 1;
                    spare -= 1;
                    widened = true;
                }
            }
        }
    } else {
        let tight_sum: u16 = columns.iter().map(|&column| tight_width(column, tr)).sum();
        let command_tight = if has_command {
            tight_width(SortColumn::Command, tr)
        } else {
            0
        };
        let tight_fixed = tight_sum - command_tight;
        let values_fit = tight_sum <= available;
        let mut budget = available.saturating_sub(command_reserve);
        if values_fit {
            budget = budget.max(tight_fixed); // whole numbers before a longer command
        }
        // Shared out by what each column can give up, or else by what it needs.
        let blanks = u32::from(fixed_natural - tight_fixed).max(1);
        for bound in bounds.iter_mut() {
            if bound.column == SortColumn::Command {
                bound.width = command_reserve.min(available.saturating_sub(budget));
                continue;
            }
            let tight = tight_width(bound.column, tr);
            bound.width = if values_fit {
                let kept =
                    u32::from(bound.width - tight) * u32::from(budget - tight_fixed) / blanks;
                tight + kept as u16
            } else {
                let scaled = u32::from(tight) * u32::from(budget) / u32::from(tight_fixed.max(1));
                // Half a state, or one without its leaf, says too little. Two
                // classes can start alike ("Norm-", "Norm+") and a PID is no use
                // in part, so they stay whole as well unless that leaves hardly
                // anything of the other columns.
                let min = match bound.column {
                    SortColumn::Status => tight,
                    SortColumn::PriorityClass | SortColumn::Pid if budget > fixed_natural / 2 => {
                        tight
                    }
                    _ => MIN_COL_WIDTH,
                };
                (scaled as u16).max(min)
            };
        }
        // Redistribute the integer-division remainder: every column that is
        // still short of its full width gets +1 until it is exhausted, leftmost
        // first.
        let assigned = fixed_sum(bounds);
        for bound in bounds
            .iter_mut()
            .filter(is_fixed)
            .filter(|bound| bound.width < value_width(bound.column, tr))
            .take(usize::from(budget.saturating_sub(assigned)))
        {
            bound.width += 1;
        }
        // On very narrow terminals, MIN_COL_WIDTH * fixed_cols can exceed budget;
        // trim fixed columns down toward 1 so Command / trailing columns never collapse to 0.
        let mut excess = assigned.saturating_sub(budget);
        while excess > 0 {
            let before = excess;
            for bound in bounds.iter_mut().filter(is_fixed).rev() {
                if excess > 0 && bound.width > 1 {
                    bound.width -= 1;
                    excess -= 1;
                }
            }
            if excess == before {
                break;
            }
        }
    }

    // Left to right, nothing past the right edge. Command also takes what the
    // others leave; without it the last column does.
    let mut remaining = available;
    for bound in bounds.iter_mut() {
        bound.width = bound.width.min(remaining);
        remaining -= bound.width;
    }
    let flexible = columns
        .iter()
        .position(|column| *column == SortColumn::Command)
        .or(columns.len().checked_sub(1));
    if let Some(index) = flexible {
        bounds[index].width += remaining;
    }
    let mut x = area.x;
    for bound in bounds {
        bound.x = x;
        x = x.saturating_add(bound.width).saturating_add(COLUMN_SPACING);
    }
}

/// Draw the process table at the column positions [`place_columns`] resolved.
pub fn draw<'a>(frame: &mut Frame, app: &'a App, area: Rect) {
    let theme = &app.theme;

    // Use cached visible columns (updated when config changes)
    let visible_columns = &app.cached_visible_columns;
    if area.is_empty() {
        return;
    }

    // htop header style: black text on green background
    let header_style = Style::default()
        .fg(theme.header_fg)
        .bg(theme.header_bg)
        .add_modifier(Modifier::BOLD);

    thread_local! {
        static ROW_CELL_ENDS: std::cell::RefCell<Vec<usize>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static ROW_SEGS: std::cell::RefCell<Vec<RowSeg<'static>>> =
            const { std::cell::RefCell::new(Vec::new()) };
        static ROW_WIDTHS: std::cell::RefCell<Vec<u16>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    let mut widths = ROW_WIDTHS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    widths.clear();
    widths.extend(app.ui_bounds.columns.iter().map(|b| b.width));

    // Each row's spans go into one buffer (cell boundaries in `cell_ends`)
    // and the row is painted as soon as it is built, so rows need no Row,
    // Cell or Line of their own: the buffers are reused across rows and frames.
    let mut spans: Vec<Span<'a>> = pooled_spans();
    let mut cell_ends = ROW_CELL_ENDS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    cell_ends.clear();
    let mut segs = ROW_SEGS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    segs.clear();

    // Header with sort indicator: highlight active sort column across its full
    // column width (htop PANEL_HEADER_FOCUS).
    let active_header_style = Style::default()
        .fg(theme.header_key_fg)
        .bg(theme.header_key_bg)
        .add_modifier(Modifier::BOLD);
    let mut active_col = None;
    for (col_idx, col) in visible_columns.iter().enumerate() {
        let is_sorted = *col == app.sort_column;
        let indicator = if is_sorted {
            if app.sort_ascending { "▲" } else { "▼" }
        } else {
            ""
        };
        if is_sorted {
            active_col = Some((col_idx, active_header_style));
            spans.push(Span::styled(col.label(app.tr), active_header_style));
            spans.push(Span::styled(indicator, active_header_style));
        } else {
            spans.push(Span::raw(col.label(app.tr)));
            spans.push(Span::raw(indicator));
        }
        cell_ends.push(spans.len());
    }
    paint_table_row(
        frame,
        area,
        area.y,
        header_style,
        active_col,
        &widths,
        &spans,
        &cell_ends,
        &mut segs,
    );
    spans.clear();
    cell_ends.clear();

    // Cache current time for start_time formatting (avoid syscall per process)
    let now_secs = app.now_unix_secs();
    let status_cells = status_width(app.tr);
    let class_cells = class_width(app.tr);

    // Cell strings come from the string pool (`text_pool`) and go back to it
    // once their row is painted.
    macro_rules! fmt {
        ($($arg:tt)*) => {{ pfmt!($($arg)*) }};
    }

    let mut y = area.y.saturating_add(1);
    for (offset, (row, proc)) in app
        .display_rows_from(app.scroll_offset)
        .take(app.visible_height)
        .enumerate()
    {
        if y >= area.bottom() {
            break;
        }
        let is_selected = app.scroll_offset + offset == app.selected_index;
        let is_tagged = app.tagged_pids.contains(&proc.identity());
        let matches_search = row.matches_search;

        // Tree prefix for tree view (zero-allocation: borrows the stored
        // prefix; the collapsed/expanded marker rides as a second static
        // span instead of a format!-allocated "[+]/[-]" suffix).
        let tree_prefix: &str = if app.tree_view { &row.tree_prefix } else { "" };
        // Static collapse marker for collapsed parents in tree view (Linux htop
        // omits any marker on expanded nodes and shows a spaced marker only when
        // collapsed).
        let tree_marker: &str = if app.tree_view && row.has_children && row.is_collapsed {
            "[+] "
        } else {
            ""
        };

        // Choose between full command path or just the program name.
        // Typed as &str so its slices can be borrowed directly into Spans
        // (zero-allocation) instead of cloned — valid because `proc` is
        // borrowed from app.processes for the whole draw.
        let display_command = app.command_text()(proc);

        // Push one column's spans for this process.
        let push_cell = |col: &SortColumn, width: usize, out: &mut Vec<Span<'a>>| {
            // Command column uses multi-span for colored indicators (htop style)
            if *col == SortColumn::Command {
                // Emit tree prefix BEFORE per-row badges (`●`, `🛡️`, `[x86]`) so
                // vertical `│` connectors stay aligned across all rows.
                if !tree_prefix.is_empty() || !tree_marker.is_empty() {
                    let tree_style = Style::default().fg(if is_selected {
                        theme.selection_fg
                    } else {
                        theme.process_tree
                    });
                    if !tree_prefix.is_empty() {
                        out.push(Span::styled(tree_prefix, tree_style));
                    }
                    if !tree_marker.is_empty() {
                        out.push(Span::styled(tree_marker, tree_style));
                    }
                }

                // Tagged indicator - yellow dot prefix for visibility (static str)
                if is_tagged {
                    out.push(Span::styled(
                        "● ",
                        Style::default()
                            .fg(if is_selected {
                                theme.selection_fg
                            } else {
                                theme.process_tag
                            })
                            .add_modifier(Modifier::BOLD),
                    ));
                }

                // Elevated indicator - use theme's privileged process color (static str)
                if proc.is_elevated {
                    out.push(Span::styled(
                        "🛡️ ",
                        Style::default().fg(if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_priv
                        }),
                    ));
                }

                // Architecture indicator - use theme's megabytes color (cyan in default)
                // Static tags: the only non-native arches are x86/x64/ARM,
                // so no format! allocation is needed.
                let arch_tag: &str = match proc.arch {
                    ProcessArch::Native => "",
                    ProcessArch::X86 => "[x86] ",
                    ProcessArch::X64 => "[x64] ",
                    ProcessArch::ARM64 => "[ARM] ",
                };
                if !arch_tag.is_empty() {
                    out.push(Span::styled(
                        arch_tag,
                        Style::default().fg(if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_megabytes
                        }),
                    ));
                }

                // htop style command coloring:
                // 1. Shadow common system path prefixes (grey) - like htop's shadowDistPathPrefix
                // 2. If highlight_basename: path in PROCESS (white), basename in PROCESS_BASENAME (bold cyan)
                // 3. If !highlight_basename: everything in PROCESS (white)
                // 4. Bold red for updated/deleted executables (FAILED_READ) overrides above

                // Compute all byte ranges on the UNSCROLLED `display_command` first,
                // then clip each styled segment against `scroll_byte` (a guaranteed
                // char boundary) so horizontal scrolling never panics mid-UTF-8-char
                // and never shifts shadow/basename/quoted-exe boundaries.
                let shadow_prefix_len = if app.config.show_program_path {
                    get_shadow_prefix_len(display_command)
                } else {
                    0
                };
                let exe_end = split_executable_end(display_command);
                let basename_start = display_command[..exe_end]
                    .rfind(['\\', '/'])
                    .map(|i| i + 1)
                    .unwrap_or(0);
                let scroll_byte = if app.command_scroll > 0 {
                    use unicode_segmentation::UnicodeSegmentation;
                    display_command
                        .grapheme_indices(true)
                        .nth(app.command_scroll)
                        .map(|(byte_idx, _)| byte_idx)
                        .unwrap_or(display_command.len())
                } else {
                    0
                };
                let mut push_clipped = |start: usize, end: usize, style: Style| {
                    let s = start.max(scroll_byte);
                    if s < end {
                        out.push(Span::styled(&display_command[s..end], style));
                    }
                };

                // Determine colors based on state
                let is_deleted_or_updated = proc.exe_updated || proc.exe_deleted;
                let normal_style = Style::default().fg(if is_selected {
                    theme.selection_fg
                } else {
                    theme.process
                });
                let shadow_style = Style::default().fg(if is_selected {
                    theme.selection_fg
                } else {
                    theme.process_shadow
                });
                let (basename_color, basename_bold) = if is_selected {
                    (theme.selection_fg, false)
                } else if is_deleted_or_updated {
                    (theme.failed_read, true) // htop: FAILED_READ = A_BOLD | Red
                } else if app.config.highlight_basename {
                    (theme.process_basename, true) // htop: PROCESS_BASENAME = A_BOLD | Cyan
                } else {
                    (theme.process, false) // htop default: PROCESS = A_NORMAL
                };
                let basename_style = if basename_bold {
                    Style::default()
                        .fg(basename_color)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(basename_color)
                };

                if app.config.show_program_path && basename_start > 0 {
                    let path_end = basename_start;
                    if shadow_prefix_len > 0 && shadow_prefix_len <= path_end {
                        push_clipped(0, shadow_prefix_len, shadow_style);
                        push_clipped(shadow_prefix_len, path_end, normal_style);
                    } else {
                        push_clipped(0, path_end, normal_style);
                    }
                    push_clipped(basename_start, exe_end, basename_style);
                    push_clipped(exe_end, display_command.len(), normal_style);
                } else {
                    push_clipped(0, exe_end, basename_style);
                    push_clipped(exe_end, display_command.len(), normal_style);
                }

                return;
            }

            // One of a byte column's cells stays blank unless the column is narrow.
            let bytes_width = usize::from(col.width().saturating_sub(1)).min(width);
            let (text, color) = match col {
                SortColumn::Pid => (
                    // The marker is dropped where it would cost a digit; the
                    // selected row is highlighted as well.
                    if is_selected && (proc.pid.checked_ilog10().unwrap_or(0) as usize + 1) < width
                    {
                        fmt!("▶{:>1$}", proc.pid, (width - 1).min(5))
                    } else {
                        fmt!("{:>6}", proc.pid)
                    },
                    if is_selected {
                        theme.selection_fg
                    } else {
                        theme.pid_color
                    },
                ),
                SortColumn::PPid => (
                    fmt!("{:>6}", proc.parent_pid),
                    if is_selected {
                        theme.selection_fg
                    } else {
                        theme.text_dim
                    },
                ),
                SortColumn::User => {
                    // htop colors: root/SYSTEM = magenta, normal users = different colors
                    let user_color = if is_selected {
                        theme.selection_fg
                    } else if proc.user.eq_ignore_ascii_case("SYSTEM")
                        || proc.user.eq_ignore_ascii_case("root")
                        || proc.user.eq_ignore_ascii_case("LOCAL SERVICE")
                        || proc.user.eq_ignore_ascii_case("NETWORK SERVICE")
                    {
                        theme.process_priv // Magenta for system/privileged users
                    } else {
                        theme.user_color
                    };
                    let mut padded = pooled_string();
                    let w = push_truncated_graphemes(&mut padded, &proc.user, 10);
                    if w < 10 {
                        padded.extend(std::iter::repeat_n(' ', 10 - w));
                    }
                    (padded, user_color)
                }
                SortColumn::Priority => (
                    fmt!("{:>3}", proc.priority),
                    if is_selected {
                        theme.selection_fg
                    } else {
                        theme.process
                    }, // htop uses default color
                ),
                SortColumn::PriorityClass => {
                    // Display Windows priority class name with color coding
                    let priority_class = WindowsPriorityClass::from_base_priority(proc.priority);
                    let color = if is_selected {
                        theme.selection_fg
                    } else {
                        match priority_class {
                            WindowsPriorityClass::Realtime | WindowsPriorityClass::High => {
                                theme.process_high_priority
                            }
                            WindowsPriorityClass::Idle | WindowsPriorityClass::BelowNormal => {
                                theme.process_low_priority
                            }
                            _ => theme.process_shadow,
                        }
                    };
                    let mut class = pooled_string();
                    push_cells_right(
                        &mut class,
                        priority_class.short_name(app.tr),
                        class_cells.min(width),
                    );
                    (class, color)
                }
                SortColumn::Threads => {
                    // htop: If nlwp == 1, use PROCESS_SHADOW (dimmed)
                    let color = if is_selected {
                        theme.selection_fg
                    } else if proc.thread_count == 1 {
                        theme.process_shadow
                    } else {
                        theme.threads_color
                    };
                    (fmt!("{:>3}", proc.thread_count), color)
                }
                SortColumn::Virt => {
                    // htop: Multi-colored memory values (when highlight_large_numbers enabled)
                    push_bytes_colored(
                        out,
                        proc.virtual_mem,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::Res => {
                    // htop: Multi-colored memory values (when highlight_large_numbers enabled)
                    push_bytes_colored(
                        out,
                        proc.resident_mem,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::Shr => {
                    // htop: Multi-colored memory values (when highlight_large_numbers enabled)
                    push_bytes_colored(
                        out,
                        proc.shared_mem,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::Status => {
                    // Show the state + leaf emoji for efficiency mode,
                    // e.g. "R🌿" for Running+Efficiency.
                    // htop: Running processes are green and bold
                    let mut status_str = pooled_string();
                    push_cells(
                        &mut status_str,
                        status_text(proc.status, app.tr),
                        status_cells,
                    );
                    status_str.push_str(if proc.efficiency_mode { "🌿" } else { "  " });
                    (
                        status_str,
                        if is_selected {
                            theme.selection_fg
                        } else {
                            theme.status_color(proc.status_char())
                        },
                    )
                }
                SortColumn::Cpu => {
                    // htop Row_printPercentage: default color, >= 99.9% is cyan (when highlight_large_numbers)
                    let color = if is_selected {
                        theme.selection_fg
                    } else if app.config.highlight_large_numbers && proc.cpu_percent >= 99.9 {
                        theme.process_megabytes
                    } else {
                        theme.process // htop uses default/white for normal values
                    };
                    (fmt_tenths!(proc.cpu_percent, 5), color)
                }
                SortColumn::Mem => {
                    // htop Row_printPercentage: default color, >= 99.9% is cyan (when highlight_large_numbers)
                    let color = if is_selected {
                        theme.selection_fg
                    } else if app.config.highlight_large_numbers && proc.mem_percent >= 99.9 {
                        theme.process_megabytes
                    } else {
                        theme.process // htop uses default/white for normal values
                    };
                    (fmt_tenths!(proc.mem_percent, 5), color)
                }
                SortColumn::Time => {
                    // htop: Multi-colored time display (when highlight_large_numbers enabled).
                    // Split secs/nanos before multiplying by 100 to avoid u64 overflow at >584 CPU-years.
                    let dur = std::time::Duration::from_secs(proc.cpu_time / 10_000_000)
                        + std::time::Duration::from_nanos((proc.cpu_time % 10_000_000) * 100);
                    push_time_colored(
                        out,
                        dur,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::StartTime => {
                    let time_str = format_start_time(u64::from(proc.start_time), now_secs);
                    let padded = fmt!("{:>7}", time_str);
                    if let std::borrow::Cow::Owned(time_str) = time_str {
                        recycle_string(time_str);
                    }
                    (
                        padded,
                        if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process
                        },
                    )
                }
                SortColumn::Command => unreachable!(), // Handled above
                // Windows-specific columns (use theme colors, static &str to avoid allocation)
                SortColumn::Elevated => {
                    let s: &str = if proc.is_elevated { "🛡️" } else { " " };
                    out.push(Span::styled(
                        s,
                        Style::default().fg(if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_priv
                        }),
                    ));
                    return;
                }
                SortColumn::Arch => (
                    fmt!("{:>4}", proc.arch.as_str()),
                    if is_selected {
                        theme.selection_fg
                    } else {
                        theme.process_megabytes
                    }, // Cyan for info
                ),
                SortColumn::Efficiency => {
                    let s: &str = if proc.efficiency_mode {
                        "🌿"
                    } else if !crate::system::efficiency_read_supported() {
                        "-"
                    } else {
                        " "
                    };
                    out.push(Span::styled(
                        s,
                        Style::default().fg(if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_low_priority
                        }),
                    ));
                    return;
                }
                SortColumn::HandleCount => {
                    let color = if is_selected {
                        theme.selection_fg
                    } else if proc.handle_count == 0 {
                        theme.process_shadow
                    } else {
                        theme.process
                    };
                    (fmt!("{:>5}", proc.handle_count), color)
                }
                SortColumn::IoRate => {
                    let bytes = proc.io_read_rate + proc.io_write_rate;
                    if bytes == 0 {
                        let color = if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_shadow
                        };
                        out.push(Span::styled(fmt!("{:>6}", 0), Style::default().fg(color)));
                        return;
                    }
                    push_bytes_colored(
                        out,
                        bytes,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::IoReadRate | SortColumn::IoWriteRate => {
                    let bytes = if *col == SortColumn::IoReadRate {
                        proc.io_read_rate
                    } else {
                        proc.io_write_rate
                    };
                    if bytes == 0 {
                        let color = if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_shadow
                        };
                        out.push(Span::styled(fmt!("{:>6}", 0), Style::default().fg(color)));
                        return;
                    }
                    push_bytes_colored(
                        out,
                        bytes,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::IoRead | SortColumn::IoWrite => {
                    let bytes = if *col == SortColumn::IoRead {
                        proc.io_read_bytes
                    } else {
                        proc.io_write_bytes
                    };
                    if bytes == 0 {
                        let color = if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_shadow
                        };
                        out.push(Span::styled(fmt!("{:>6}", 0), Style::default().fg(color)));
                        return;
                    }
                    push_bytes_colored(
                        out,
                        bytes,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::Gpu => {
                    // htop Row_printPercentage style; idle (0.0) is dimmed like I/O
                    let color = if is_selected {
                        theme.selection_fg
                    } else if proc.gpu_percent < 0.05 {
                        theme.process_shadow
                    } else if app.config.highlight_large_numbers && proc.gpu_percent >= 99.9 {
                        theme.process_megabytes
                    } else {
                        theme.process
                    };
                    (fmt_tenths!(proc.gpu_percent, 5), color)
                }
                SortColumn::GpuMem => {
                    if proc.gpu_memory == 0 {
                        let color = if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_shadow
                        };
                        out.push(Span::styled(fmt!("{:>7}", 0), Style::default().fg(color)));
                        return;
                    }
                    push_bytes_colored(
                        out,
                        proc.gpu_memory,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
                SortColumn::Npu => {
                    // htop Row_printPercentage style; idle (0.0) is dimmed like I/O
                    let color = if is_selected {
                        theme.selection_fg
                    } else if proc.npu_percent < 0.05 {
                        theme.process_shadow
                    } else if app.config.highlight_large_numbers && proc.npu_percent >= 99.9 {
                        theme.process_megabytes
                    } else {
                        theme.process
                    };
                    (fmt_tenths!(proc.npu_percent, 5), color)
                }
                SortColumn::NpuMem => {
                    if proc.npu_memory == 0 {
                        let color = if is_selected {
                            theme.selection_fg
                        } else {
                            theme.process_shadow
                        };
                        out.push(Span::styled(fmt!("{:>7}", 0), Style::default().fg(color)));
                        return;
                    }
                    push_bytes_colored(
                        out,
                        proc.npu_memory,
                        bytes_width,
                        theme,
                        is_selected,
                        app.config.highlight_large_numbers,
                    );
                    return;
                }
            };
            // Add bold modifier matching htop's A_BOLD usage:
            // - High CPU (>50%) - bold for visibility
            // - Running status ('R') - htop uses PROCESS_RUN_STATE
            // - Disk wait/zombie ('D', 'Z') - htop uses A_BOLD | PROCESS_D_STATE
            // - High priority (base priority > 8) - htop uses PROCESS_HIGH_PRIORITY
            // - Large memory (>1GB) - bold for visibility
            let style = if *col == SortColumn::Cpu && proc.cpu_percent > 50.0 {
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            } else if *col == SortColumn::Status
                && (proc.status == b'R' || proc.status == b'D' || proc.status == b'Z')
            {
                // htop: Running is green, D/Z states are A_BOLD | Red
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            } else if *col == SortColumn::Priority && proc.priority > 8 {
                Style::default().fg(color).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(color)
            };
            out.push(Span::styled(text, style));
        };
        for (col, &width) in visible_columns.iter().zip(&widths) {
            let start = spans.len();
            push_cell(col, usize::from(width), &mut spans);
            if width < col.width() && is_number(*col) {
                fit_number(&mut spans[start..], usize::from(width));
            }
            cell_ends.push(spans.len());
        }

        // Check if process is "new" (started within highlight_duration)
        // htop: PROCESS_NEW = ColorPair(Black, Green) - black text on green background
        let highlight_duration_secs = app.config.highlight_duration_ms / 1000;
        let is_new_process = app.config.highlight_new_processes
            && proc.start_time > 0
            && now_secs.saturating_sub(u64::from(proc.start_time)) < highlight_duration_secs;
        let is_followed = is_selected && app.follow_pid == Some(proc.identity());

        // Row styling - always set background from theme
        // htop uses A_BOLD for selected and tagged processes
        // Priority: followed/selected > search match > tagged > new process > normal
        let row_style = if is_followed {
            for span in &mut spans {
                span.style.fg = Some(theme.selection_follow_fg);
            }
            Style::default()
                .fg(theme.selection_follow_fg)
                .bg(theme.selection_follow_bg)
                .add_modifier(Modifier::BOLD)
        } else if is_selected {
            Style::default()
                .bg(theme.selection_bg)
                .add_modifier(Modifier::BOLD)
        } else if matches_search {
            for span in &mut spans {
                span.style.fg = Some(Color::Black);
            }
            Style::default().fg(Color::Black).bg(theme.search_match)
        } else if is_tagged {
            // htop: PROCESS_TAG = A_BOLD | Yellow across the entire row
            for span in &mut spans {
                span.style.fg = Some(theme.process_tag);
            }
            Style::default()
                .fg(theme.process_tag)
                .bg(theme.background)
                .add_modifier(Modifier::BOLD)
        } else if is_new_process {
            // htop: PROCESS_NEW = ColorPair(Black, Green)
            for span in &mut spans {
                span.style.fg = Some(Color::Black);
            }
            Style::default().fg(Color::Black).bg(theme.new_process)
        } else {
            Style::default().bg(theme.background)
        };

        paint_table_row(
            frame, area, y, row_style, None, &widths, &spans, &cell_ends, &mut segs,
        );
        recycle_spans(&mut spans);
        cell_ends.clear();
        y = y.saturating_add(1);
    }

    recycle_span_vec(spans);
    ROW_WIDTHS.with(|c| *c.borrow_mut() = widths);
    ROW_CELL_ENDS.with(|c| *c.borrow_mut() = cell_ends);
    ROW_SEGS.with(|c| *c.borrow_mut() = segs);
}

/// Gap between table columns.
const COLUMN_SPACING: u16 = 1;

/// Return the byte index where the executable path ends and command-line
/// arguments begin. Handles quoted executables (`"C:\Program Files\app.exe" --arg`)
/// as well as unquoted paths (`C:\Windows\System32\svchost.exe -k netsvcs`).
fn split_executable_end(cmd: &str) -> usize {
    if let Some(rest) = cmd.strip_prefix('"') {
        if let Some(end_quote) = rest.find('"') {
            return end_quote + 2;
        }
        return cmd.len();
    }
    // Check for `.exe ` (case-insensitive) first so paths with spaces like
    // `C:\Program Files\Foo\bar.exe --flag` split cleanly after `.exe`.
    let bytes = cmd.as_bytes();
    for i in 0..bytes.len().saturating_sub(4) {
        if bytes[i..i + 4].eq_ignore_ascii_case(b".exe") && bytes[i + 4].is_ascii_whitespace() {
            return i + 4;
        }
    }
    cmd.find(char::is_whitespace).unwrap_or(cmd.len())
}

/// Paint one table row (a plain, borderless table's header or data row):
/// cell `i` holds `spans[cell_ends[i - 1]..cell_ends[i]]` and sits at its
/// column's offset. `segs` lends its allocation to every row.
#[allow(clippy::too_many_arguments)] // one row's geometry, content and scratch
fn paint_table_row<'a>(
    frame: &mut Frame,
    area: Rect,
    y: u16,
    style: Style,
    active_col: Option<(usize, Style)>,
    widths: &[u16],
    spans: &'a [Span<'a>],
    cell_ends: &[usize],
    segs: &mut Vec<RowSeg<'static>>,
) {
    let mut row_segs: Vec<RowSeg<'a>> = recycle_vec(std::mem::take(segs));
    let mut x = area.x;
    let mut start = 0;
    for (col_idx, (&end, &width)) in cell_ends.iter().zip(widths).enumerate() {
        let seg_style = match active_col {
            Some((idx, s)) if idx == col_idx => s,
            _ => Style::default(),
        };
        row_segs.push(RowSeg {
            x,
            width,
            style: seg_style,
            line_style: Style::default(),
            spans: &spans[start..end],
        });
        start = end;
        x = x.saturating_add(width).saturating_add(COLUMN_SPACING);
    }
    frame.paint_row(
        y,
        &RowSpec {
            x: area.x,
            width: area.width,
            base: Style::default().patch(style),
            segs: &row_segs,
        },
    );
    *segs = recycle_vec(row_segs);
}

/// Write `s` truncated by grapheme clusters to `max_len` display columns
/// directly into `out` (zero extra heap allocation), returning the written width.
#[inline]
fn push_truncated_graphemes(out: &mut String, s: &str, max_len: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    let width = s.width();
    if width <= max_len {
        out.push_str(s);
        return width;
    }
    if max_len == 0 {
        return 0;
    }
    let mut current_width = 0;
    for g in s.graphemes(true) {
        let gw = g.width();
        if current_width + gw >= max_len {
            out.push('…');
            current_width += 1;
            break;
        }
        out.push_str(g);
        current_width += gw;
    }
    current_width
}

/// Format a Unix timestamp as elapsed time or time of day
/// Takes pre-computed `now` to avoid syscall per process
/// Returns Cow to avoid allocation for static "-" case
#[inline]
fn format_start_time(start_time: u64, now: u64) -> std::borrow::Cow<'static, str> {
    use std::borrow::Cow;

    if start_time == 0 || start_time > now {
        return Cow::Borrowed("-");
    }

    let elapsed_secs = now - start_time;

    // If started today, show as HH:MM
    // If started more than a day ago, show as days
    Cow::Owned(if elapsed_secs < 60 {
        pfmt!("{}s", elapsed_secs)
    } else if elapsed_secs < 3600 {
        pfmt!("{}m", elapsed_secs / 60)
    } else if elapsed_secs < 86400 {
        pfmt!("{}h{}m", elapsed_secs / 3600, (elapsed_secs % 3600) / 60)
    } else {
        let days = elapsed_secs / 86400;
        if days > 99 {
            pfmt!("{}d", days)
        } else {
            pfmt!("{}d{}h", days, (elapsed_secs % 86400) / 3600)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Concatenate the text of every span, so multi-color layouts can be
    /// compared against the single-span uniform layout.
    fn format_time_colored<'a>(
        duration: std::time::Duration,
        theme: &Theme,
        is_selected: bool,
        highlight_large_numbers: bool,
    ) -> Vec<Span<'a>> {
        let mut out = Vec::new();
        push_time_colored(
            &mut out,
            duration,
            theme,
            is_selected,
            highlight_large_numbers,
        );
        out
    }

    fn joined_spans<'a>(spans: &[Span<'a>]) -> String {
        spans.iter().map(|s| s.content.to_string()).collect()
    }

    #[test]
    fn time_column_fixed_width_across_all_scales() {
        let theme = Theme::default_theme();
        // Zero, seconds, minutes, hours, day and year scales - including the
        // boundaries between them - must all render at the same display width.
        let samples: &[u64] = &[
            0,
            1,
            59,
            60,            // 1 minute
            3_599,         // 59:59
            3_600,         // 1 hour
            86_399,        // 23h59:59
            86_400,        // 1 day
            432_000,       // 5 days
            8_553_600,     // 99 days
            8_553_601,     // 99d 00h +1s boundary
            17_280_000,    // 200 days
            31_535_999,    // 364d 23h 59m 59s
            31_536_000,    // 365 days -> year scale
            34_560_000,    // 400 days
            7_889_400_000, // ~250 years, multi-digit year
        ];
        for &secs in samples {
            let d = std::time::Duration::from_secs(secs);
            for is_selected in [false, true] {
                for highlight in [false, true] {
                    let uniform = format_time_colored(d, &theme, is_selected, false);
                    let colored = format_time_colored(d, &theme, is_selected, highlight);
                    for spans in [&uniform, &colored] {
                        let text = joined_spans(spans);
                        assert_eq!(
                            text.chars().count(),
                            8,
                            "width mismatch for {secs}s (selected={is_selected}, \
                             highlight={highlight}): {text:?}"
                        );
                    }
                    // Uniform and colored layouts must agree on the text so
                    // toggling highlighting never reshuffles the column.
                    assert_eq!(joined_spans(&uniform), joined_spans(&colored));
                }
            }
        }
    }

    #[test]
    fn time_column_exact_strings_per_scale() {
        let theme = Theme::default_theme();
        let d = |secs: u64| std::time::Duration::from_secs(secs);

        // Seconds/minutes scale (" M:SS.cc")
        assert_eq!(
            joined_spans(&format_time_colored(d(5), &theme, false, false)),
            " 0:05.00"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(65), &theme, false, false)),
            " 1:05.00"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(3_599), &theme, false, false)),
            "59:59.00"
        );

        // Hours scale ("HhMM:SS")
        assert_eq!(
            joined_spans(&format_time_colored(d(11_565), &theme, false, false)),
            " 3h12:45"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(86_399), &theme, false, false)),
            "23h59:59"
        );

        // Days scale ("DDDd HHh") - previously 7 chars wide, misaligning the column
        assert_eq!(
            joined_spans(&format_time_colored(d(86_400), &theme, false, false)),
            "  1d 00h"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(432_000), &theme, false, false)),
            "  5d 00h"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(8_582_400), &theme, false, false)),
            " 99d 08h"
        );
        assert_eq!(
            joined_spans(&format_time_colored(d(31_449_600), &theme, false, false)),
            "364d 00h"
        );

        // Years scale ("YYYyDDDDd")
        assert_eq!(
            joined_spans(&format_time_colored(d(34_560_000), &theme, false, false)),
            "  1y035d"
        );
    }

    #[test]
    fn time_column_multicolor_splits_align_with_uniform() {
        let theme = Theme::default_theme();
        let d = |secs: u64| std::time::Duration::from_secs(secs);

        // Hours scale splits as "{:2}h" + "{:02}:{:02}"
        let spans = format_time_colored(d(11_565), &theme, false, true);
        assert_eq!(spans.len(), 2);
        assert_eq!(joined_spans(&spans), " 3h12:45");

        // Days scale splits as "{:3}d " + "{:02}h" (was "{:2}d ", 7 chars total)
        let spans = format_time_colored(d(432_000), &theme, false, true);
        assert_eq!(spans.len(), 2);
        assert_eq!(joined_spans(&spans), "  5d 00h");

        // Years scale splits as "{:3}y" + "{:03}d"
        let spans = format_time_colored(d(34_560_000), &theme, false, true);
        assert_eq!(spans.len(), 2);
        assert_eq!(joined_spans(&spans), "  1y035d");

        // Selected rows always collapse to one uniformly-colored span
        let spans = format_time_colored(d(432_000), &theme, true, true);
        assert_eq!(spans.len(), 1);
        assert_eq!(joined_spans(&spans), "  5d 00h");
    }

    #[test]
    fn shadow_prefix_handles_quoted_windows_paths() {
        assert_eq!(
            get_shadow_prefix_len(r"C:\Program Files\App\app.exe"),
            r"C:\Program Files\".len()
        );
        assert_eq!(
            get_shadow_prefix_len(r#""C:\Program Files\App\app.exe" --flag"#),
            r#""C:\Program Files\"#.len()
        );
        assert_eq!(
            get_shadow_prefix_len(r#""C:\Program Files (x86)\App\app.exe""#),
            r#""C:\Program Files (x86)\"#.len()
        );
    }

    #[test]
    fn narrow_terminal_column_widths_preserve_command() {
        let cols = [
            SortColumn::Pid,
            SortColumn::User,
            SortColumn::Priority,
            SortColumn::PriorityClass,
            SortColumn::Threads,
            SortColumn::Virt,
            SortColumn::Res,
            SortColumn::Shr,
            SortColumn::Status,
            SortColumn::Cpu,
            SortColumn::Mem,
            SortColumn::Time,
            SortColumn::Command,
        ];
        let mut bounds = Vec::new();
        place_columns(&mut bounds, &cols, Rect::new(0, 0, 50, 1), &crate::i18n::EN);
        let command = bounds.last().unwrap();
        assert!(
            command.width >= 12 && command.x + command.width == 50,
            "Command column must retain readable width on narrow terminals, got {command:?}",
        );
    }
}
