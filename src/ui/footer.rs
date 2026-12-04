use crate::terminal::{Frame, Line, Modifier, Rect, Span, Style};

use super::text_pool::{pooled_fmt, pooled_str, pooled_string, recycle_spans};
use crate::app::{App, DialogState, FocusRegion};

/// Blank run for empty footer slots (max slot width: label 6 + gap 1 + key 1).
const FOOTER_BLANKS: &str = "                                ";

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let function_keys = get_function_keys_with_num(app);
    let theme = &app.theme;

    // Check if footer is focused for keyboard navigation
    let footer_focused = app.focus_region == FocusRegion::Footer;
    let focused_key_index = app.focus_index;

    // Compute the label width that will fit in this terminal. Labels max out at
    // 6 chars (htop's default) but shrink down to 0 on very narrow widths so at
    // least the key numbers stay visible.
    let label_width = compute_label_width(function_keys, area.width);
    let slot_gap = 1;
    let empty_slot_width = label_width + slot_gap + 1; // 1 char stand-in for missing key + label + gap

    // Track x position for registering function key bounds
    let mut x_pos = area.x;
    let mut key_index = 0usize;

    // htop style: F1Help  F2Setup (key is black on cyan, label is white, no space between)
    let mut spans = Vec::with_capacity(function_keys.len() * 3);
    for (key_num, key_str, label) in function_keys {
        if key_str.is_empty() {
            // Empty key/label pair — fill with blanks sized to match other slots
            x_pos += empty_slot_width;
            spans.push(Span::styled(
                &FOOTER_BLANKS[..empty_slot_width as usize],
                Style::default().bg(theme.background),
            ));
        } else {
            let key_width = unicode_width::UnicodeWidthStr::width(*key_str) as u16;
            let total_width = key_width + label_width + slot_gap;

            // Register function key region clamped to the visible footer bar
            if let Some(num) = key_num
                && x_pos < area.right()
            {
                let clamped = total_width.min(area.right().saturating_sub(x_pos));
                app.ui_bounds.add_function_key(*num, x_pos, area.y, clamped);
            }

            x_pos += total_width;

            // Check if this key is focused
            let is_focused = footer_focused && key_num.is_some() && key_index == focused_key_index;
            key_index += if key_num.is_some() { 1 } else { 0 };

            // Linux htop parity: F-key number is White on Black (FUNCTION_KEY),
            // label is Black on Cyan (FUNCTION_BAR). Focused key inverts.
            let (key_fg, key_bg, label_fg, label_bg) = if is_focused {
                (
                    theme.selection_fg,
                    theme.selection_bg,
                    theme.function_key,
                    theme.background,
                )
            } else {
                (
                    theme.function_key,
                    theme.background,
                    theme.function_bar_fg,
                    theme.function_bar_bg,
                )
            };

            // Truncate label to the dynamic label width (avoids overflow
            // on narrow terminals) and left-pad to fill the cell.
            let mut label_padded = pooled_string();
            label_padded.extend(label.chars().take(label_width as usize));
            let missing = (label_width as usize).saturating_sub(label_padded.chars().count());
            label_padded.extend(std::iter::repeat_n(' ', missing));

            spans.extend([
                Span::styled(*key_str, Style::default().fg(key_fg).bg(key_bg)),
                Span::styled(label_padded, Style::default().fg(label_fg).bg(label_bg)),
                Span::styled(" ", Style::default().bg(theme.background)),
            ]);
        }
    }

    let mut line = Line::from(spans);
    let background = Style::default().bg(theme.background);
    frame.paint_line(area, &line, background);
    recycle_spans(&mut line.spans);

    // Second line: filter/search status
    if area.height > 1 {
        let status_area = Rect::new(area.x, area.y + 1, area.width, 1);
        let mut status_line = Line::from(build_status_line(app));
        frame.paint_line(status_area, &status_line, background);
        recycle_spans(&mut status_line.spans);
    }
}

/// Pick the largest label width (0..=6) that lets the whole footer fit in
/// `available_width`. Returns 6 on roomy terminals (htop default); shrinks on
/// narrow ones so at least the `F1`/`F2`/… key numbers remain visible.
fn compute_label_width(
    function_keys: &[(Option<u8>, &'static str, &'static str)],
    available_width: u16,
) -> u16 {
    // Sum of key display widths (keys with empty strings stand in for a 1-cell blank).
    let key_chars_total: u16 = function_keys
        .iter()
        .map(|(_, k, _)| {
            if k.is_empty() {
                1u16
            } else {
                unicode_width::UnicodeWidthStr::width(*k) as u16
            }
        })
        .sum();
    let slots = function_keys.len() as u16;

    let max_label = function_keys
        .iter()
        .map(|(_, _, l)| unicode_width::UnicodeWidthStr::width(*l) as u16)
        .max()
        .unwrap_or(6)
        .max(6);
    for candidate in (0..=max_label).rev() {
        // Each slot consumes `key_chars + candidate + 1 gap` (or
        // `1 + candidate + 1 gap` for empty slots).
        let needed = key_chars_total + slots * (candidate + 1);
        if needed <= available_width {
            return candidate;
        }
    }
    0
}

/// Returns function keys with: (Option<function_key_number>, key_text, label)
/// The function key number is used for registering click regions (e.g., Some(1) for F1)
fn get_function_keys_with_num(app: &App) -> &'static [(Option<u8>, &'static str, &'static str)] {
    match &app.dialog {
        DialogState::Help { .. } => &[
            (Some(1), "F1", ""),
            (Some(2), "F2", ""),
            (Some(3), "F3", ""),
            (Some(4), "F4", ""),
            (Some(5), "F5", ""),
            (Some(6), "F6", ""),
            (Some(7), "F7", ""),
            (Some(8), "F8", ""),
            (Some(9), "F9", ""),
            (Some(10), "F10", "Quit"),
        ],
        DialogState::Search { .. } => &[
            (None, "Enter", "Done"),
            (None, "Esc", "Cancel"),
            (Some(3), "F3", "Next"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Filter { .. } => &[
            (None, "Enter", "Done"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::SortSelect { .. } => &[
            (None, "Enter", "Select"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Kill { .. } => &[
            (None, "Enter", "Kill"),
            (None, "S", "Suspend"),
            (None, "R", "Resume"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::ConfirmReset => &[
            (None, "Enter", "Reset"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Priority { .. } => &[
            (None, "↑/↓", "Select"),
            (None, "Enter", "Set"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::UserSelect { .. } => &[
            (None, "Enter", "Select"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Environment { .. } => &[
            (None, "Esc", "Close"),
            (None, "↑↓", "Scroll"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::ColorScheme { .. } | DialogState::GpuSelect { .. } => &[
            (None, "Enter", "Select"),
            (None, "Esc", "Back"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::CommandWrap { .. } => &[
            (None, "Esc", "Close"),
            (None, "↑↓", "Scroll"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::ColumnConfig { .. } => &[
            (None, "Space", "Toggle"),
            (None, "Shift+↑↓", "Order"),
            (None, "Esc", "Done"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Affinity { .. } => &[
            (None, "Space", "Toggle"),
            (None, "a", "All"),
            (None, "n", "None"),
            (None, "Enter", "Apply"),
            (None, "Esc", "Cancel"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::ProcessInfo { .. } => &[
            (None, "Esc", "Close"),
            (None, "↑↓", "Scroll"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::Setup { .. } => &[
            (None, "Enter", "Toggle"),
            (None, "←/→", "Adjust"),
            (Some(2), "F2", "Done"),
            (None, "Esc", "Done"),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
            (None, "", ""),
        ],
        DialogState::None => &[
            (Some(1), "F1", "Help"),
            (Some(2), "F2", "Setup"),
            (Some(3), "F3", "Search"),
            (Some(4), "F4", "Filter"),
            (Some(5), "F5", "Tree"),
            (Some(6), "F6", "SortBy"),
            (Some(7), "F7", "Nice -"),
            (Some(8), "F8", "Nice +"),
            (Some(9), "F9", "Kill"),
            (Some(10), "F10", "Quit"),
        ],
    }
}

fn build_status_line(app: &App) -> Vec<Span<'static>> {
    use std::time::Duration;

    let mut spans = Vec::new();
    let theme = &app.theme;

    // Show error message (high priority) - expires after 5 seconds
    if let Some((ref error, time)) = app.last_error
        && time.elapsed() < Duration::from_secs(5)
    {
        spans.push(Span::styled(
            pooled_fmt(format_args!("ERROR: {} ", error)),
            Style::default()
                .fg(theme.failed_read)
                .add_modifier(Modifier::BOLD),
        ));
        return spans; // Error takes precedence
    }

    // Show status message (success/info) - expires after 3 seconds
    if let Some((ref msg, time)) = app.status_message
        && time.elapsed() < Duration::from_secs(3)
    {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", msg)),
            Style::default()
                .fg(theme.meter_value_ok)
                .add_modifier(Modifier::BOLD),
        ));
        return spans; // Status message takes precedence
    }

    // Show persistent update available indicator (if auto_update is enabled)
    if app.config.auto_update
        && let Some((ref version, _)) = app.update_available
    {
        spans.push(Span::styled(
            pooled_fmt(format_args!(
                "[Update v{} ready - restart to apply] ",
                version
            )),
            Style::default()
                .fg(theme.meter_value_warn)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show focus region indicator (Tab to switch)
    let focus_indicator = match app.focus_region {
        FocusRegion::Header => "[Focus:Header] ",
        FocusRegion::ProcessList => "", // Don't show when on default
        FocusRegion::Footer => "[Focus:Footer] ",
    };
    if !focus_indicator.is_empty() {
        spans.push(Span::styled(
            focus_indicator,
            Style::default()
                .fg(theme.label)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show paused indicator (high priority - show first)
    if app.paused {
        spans.push(Span::styled(
            "[PAUSED] ",
            Style::default()
                .fg(theme.paused)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show follow mode indicator
    if let Some(identity) = app.follow_pid {
        spans.push(Span::styled(
            pooled_fmt(format_args!("[Follow:{}] ", identity.pid)),
            Style::default().fg(theme.process_priv),
        ));
    }

    // Show user filter if active
    if let Some(ref user) = app.user_filter {
        spans.push(Span::styled(
            pooled_fmt(format_args!("User: {} ", user)),
            Style::default().fg(theme.process_priv),
        ));
    }

    // Show filter if active
    if !app.filter_string.is_empty() {
        spans.push(Span::styled("Filter: ", Style::default().fg(theme.label)));
        spans.push(Span::styled(
            pooled_str(&app.filter_string),
            Style::default().fg(theme.text),
        ));
        spans.push(Span::raw("  "));
    }

    // Show search if active
    if !app.search_string.is_empty() {
        spans.push(Span::styled("Search: ", Style::default().fg(theme.label)));
        spans.push(Span::styled(
            pooled_str(&app.search_string),
            Style::default().fg(theme.text),
        ));
        spans.push(Span::raw("  "));
    }

    // Show tree mode
    if app.tree_view {
        spans.push(Span::styled(
            "[Tree] ",
            Style::default().fg(theme.process_tree),
        ));
    }

    // Show tagged count
    if !app.tagged_pids.is_empty() {
        spans.push(Span::styled(
            pooled_fmt(format_args!("[{} tagged] ", app.tagged_pids.len())),
            Style::default().fg(theme.process_tag),
        ));
    }

    // Show sort column
    spans.push(Span::styled(
        pooled_fmt(format_args!(
            "Sort: {}{} ",
            app.sort_column.name(),
            if app.sort_ascending { "↑" } else { "↓" }
        )),
        Style::default().fg(theme.text_dim),
    ));

    spans
}
