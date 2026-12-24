use crate::terminal::{Frame, Line, Modifier, Rect, Span, Style};

use super::push_cells;
use super::text_pool::{pooled_fmt, pooled_spans, pooled_string, recycle_span_vec};
use crate::app::{App, DialogState, FocusRegion};
use crate::i18n::fill;

/// Widest label drawn; longer ones (from a language pack) are cut.
const MAX_LABEL_WIDTH: u16 = 12;

/// One function key bar slot: F-key number for click regions, key text, label.
type KeySlot = (Option<u8>, &'static str, &'static str);

pub fn draw(frame: &mut Frame, app: &mut App, area: Rect) {
    let function_keys = get_function_keys_with_num(app);
    let theme = &app.theme;

    // Check if footer is focused for keyboard navigation
    let footer_focused = app.focus_region == FocusRegion::Footer;
    let focused_key_index = app.focus_index;

    // Room for the labels in this terminal. They get 6 cells each (htop's
    // default) or more, but shrink down to 0 on very narrow widths so at least
    // the key numbers stay visible.
    let widths = LabelWidths::fit(&function_keys, area.width);
    let slot_gap = 1;

    // Track x position for registering function key bounds
    let mut x_pos = area.x;
    let mut key_index = 0usize;

    // htop style: F1Help  F2Setup (key is black on cyan, label is white, no space between)
    let mut spans = pooled_spans();
    for (key_num, key_str, label) in &function_keys {
        if key_str.is_empty() {
            continue;
        }
        let key_width = unicode_width::UnicodeWidthStr::width(*key_str) as u16;
        let label_width = widths.of(label);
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
        // on narrow terminals) and pad it to fill the slot.
        let mut label_padded = pooled_string();
        push_cells(&mut label_padded, label, usize::from(label_width));

        spans.extend([
            Span::styled(*key_str, Style::default().fg(key_fg).bg(key_bg)),
            Span::styled(label_padded, Style::default().fg(label_fg).bg(label_bg)),
            Span::styled(" ", Style::default().bg(theme.background)),
        ]);
    }

    let line = Line::from(spans);
    let background = Style::default().bg(theme.background);
    frame.paint_line(area, &line, background);
    recycle_span_vec(line.spans);

    // Second line: filter/search status
    if area.height > 1 {
        let status_area = Rect::new(area.x, area.y + 1, area.width, 1);
        let status_line = Line::from(build_status_line(app));
        frame.paint_line(status_area, &status_line, background);
        recycle_span_vec(status_line.spans);
    }
}

/// How wide the labels are drawn: at least `min` cells, and as wide as their
/// text up to `max`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LabelWidths {
    min: u16,
    max: u16,
}

impl LabelWidths {
    /// The widest labels that let the whole key bar fit in `available` cells.
    /// Where they do not all fit, the longest ones are cut first.
    fn fit(function_keys: &[KeySlot], available: u16) -> Self {
        // Unused slots, at the end, take no room.
        let used = || function_keys.iter().filter(|(_, key, _)| !key.is_empty());
        // The keys, and the gap after each label.
        let keys: u16 = used().map(|(_, key, _)| cells(key) + 1).sum();
        (0..=MAX_LABEL_WIDTH)
            .rev()
            .flat_map(|max| [max.min(6), 0].map(|min| Self { min, max }))
            .find(|widths| {
                let labels: u16 = used().map(|(_, _, label)| widths.of(label)).sum();
                keys + labels <= available
            })
            .unwrap_or(Self { min: 0, max: 0 })
    }

    fn of(self, label: &str) -> u16 {
        cells(label).clamp(self.min, self.max)
    }
}

fn cells(text: &str) -> u16 {
    unicode_width::UnicodeWidthStr::width(text) as u16
}

/// Up to ten slots, the rest blank.
fn key_slots(used: &[KeySlot]) -> [KeySlot; 10] {
    let mut slots = [(None, "", ""); 10];
    slots[..used.len()].copy_from_slice(used);
    slots
}

/// The function key bar for the current dialog, or the main screen.
/// The function key number registers click regions (e.g., Some(1) for F1).
fn get_function_keys_with_num(app: &App) -> [KeySlot; 10] {
    let tr = app.tr;
    match &app.dialog {
        DialogState::Help { .. } => [
            (Some(1), "F1", ""),
            (Some(2), "F2", ""),
            (Some(3), "F3", ""),
            (Some(4), "F4", ""),
            (Some(5), "F5", ""),
            (Some(6), "F6", ""),
            (Some(7), "F7", ""),
            (Some(8), "F8", ""),
            (Some(9), "F9", ""),
            (Some(10), "F10", tr.key_quit),
        ],
        DialogState::Search { .. } => key_slots(&[
            (None, "Enter", tr.key_done),
            (None, "Esc", tr.key_cancel),
            (Some(3), "F3", tr.key_next),
        ]),
        DialogState::Filter { .. } => {
            key_slots(&[(None, "Enter", tr.key_done), (None, "Esc", tr.key_cancel)])
        }
        DialogState::SortSelect { .. } | DialogState::UserSelect { .. } => {
            key_slots(&[(None, "Enter", tr.key_select), (None, "Esc", tr.key_cancel)])
        }
        DialogState::Kill { .. } => key_slots(&[
            (None, "Enter", tr.key_kill),
            (None, "S", tr.key_suspend),
            (None, "R", tr.key_resume),
            (None, "Esc", tr.key_cancel),
        ]),
        DialogState::ConfirmReset => {
            key_slots(&[(None, "Enter", tr.key_reset), (None, "Esc", tr.key_cancel)])
        }
        DialogState::Priority { .. } => key_slots(&[
            (None, "↑/↓", tr.key_select),
            (None, "Enter", tr.key_set),
            (None, "Esc", tr.key_cancel),
        ]),
        DialogState::Environment { .. }
        | DialogState::CommandWrap { .. }
        | DialogState::ProcessInfo { .. } => {
            key_slots(&[(None, "Esc", tr.key_close), (None, "↑↓", tr.key_scroll)])
        }
        DialogState::Language { .. }
        | DialogState::ColorScheme { .. }
        | DialogState::GpuSelect { .. } => {
            key_slots(&[(None, "Enter", tr.key_select), (None, "Esc", tr.key_back)])
        }
        DialogState::ColumnConfig { .. } => key_slots(&[
            (None, "Space", tr.key_toggle),
            (None, "Shift+↑↓", tr.key_order),
            (None, "Esc", tr.key_done),
        ]),
        DialogState::Affinity { .. } => key_slots(&[
            (None, "Space", tr.key_toggle),
            (None, "a", tr.key_all),
            (None, "n", tr.key_none),
            (None, "Enter", tr.key_apply),
            (None, "Esc", tr.key_cancel),
        ]),
        DialogState::Setup { .. } => key_slots(&[
            (None, "Enter", tr.key_toggle),
            (None, "←/→", tr.key_adjust),
            (Some(2), "F2", tr.key_done),
            (None, "Esc", tr.key_done),
        ]),
        DialogState::None => [
            (Some(1), "F1", tr.key_help),
            (Some(2), "F2", tr.key_setup),
            (Some(3), "F3", tr.key_search),
            (Some(4), "F4", tr.key_filter),
            (Some(5), "F5", tr.key_tree),
            (Some(6), "F6", tr.key_sort),
            (Some(7), "F7", tr.key_raise_priority),
            (Some(8), "F8", tr.key_lower_priority),
            (Some(9), "F9", tr.key_kill),
            (Some(10), "F10", tr.key_quit),
        ],
    }
}

fn build_status_line(app: &App) -> Vec<Span<'_>> {
    use std::time::Duration;

    let mut spans = pooled_spans();
    let theme = &app.theme;
    let tr = app.tr;

    // Show error message (high priority) - expires after 5 seconds
    if let Some((ref error, time)) = app.last_error
        && time.elapsed() < Duration::from_secs(5)
    {
        let style = Style::default()
            .fg(theme.failed_read)
            .add_modifier(Modifier::BOLD);
        // Borrowed, not filled in: a message can be long.
        let (before, after) = tr.status_error.split_once("{0}").unwrap_or_default();
        spans.extend([before, error, after, " "].map(|text| Span::styled(text, style)));
        return spans; // Error takes precedence
    }

    // Show status message (success/info) - expires after 3 seconds
    if let Some((ref msg, time)) = app.status_message
        && time.elapsed() < Duration::from_secs(3)
    {
        let style = Style::default()
            .fg(theme.meter_value_ok)
            .add_modifier(Modifier::BOLD);
        spans.extend([msg, " "].map(|text| Span::styled(text, style)));
        return spans; // Status message takes precedence
    }

    // Show persistent update available indicator (if auto_update is enabled)
    if app.config.auto_update
        && let Some((ref version, _)) = app.update_available
    {
        spans.push(Span::styled(
            pooled_fmt(format_args!(
                "{} ",
                fill(tr.status_update_ready, &[version])
            )),
            Style::default()
                .fg(theme.meter_value_warn)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show focus region indicator (Tab to switch)
    let focus_indicator = match app.focus_region {
        FocusRegion::Header => tr.status_focus_header,
        FocusRegion::ProcessList => "", // Don't show when on default
        FocusRegion::Footer => tr.status_focus_footer,
    };
    if !focus_indicator.is_empty() {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{focus_indicator} ")),
            Style::default()
                .fg(theme.label)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show paused indicator (high priority - show first)
    if app.paused {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", tr.status_paused)),
            Style::default()
                .fg(theme.paused)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // Show follow mode indicator
    if let Some(identity) = app.follow_pid {
        spans.push(Span::styled(
            pooled_fmt(format_args!(
                "{} ",
                fill(tr.status_follow, &[&identity.pid])
            )),
            Style::default().fg(theme.process_priv),
        ));
    }

    // Show user filter if active
    if let Some(ref user) = app.user_filter {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", fill(tr.status_user, &[user]))),
            Style::default().fg(theme.process_priv),
        ));
    }

    // Show filter if active
    if !app.filter_string.is_empty() {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", tr.label_filter)),
            Style::default().fg(theme.label),
        ));
        spans.push(Span::styled(
            app.filter_string.as_str(),
            Style::default().fg(theme.text),
        ));
        spans.push(Span::raw("  "));
    }

    // Show search if active
    if !app.search_string.is_empty() {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", tr.label_search)),
            Style::default().fg(theme.label),
        ));
        spans.push(Span::styled(
            app.search_string.as_str(),
            Style::default().fg(theme.text),
        ));
        spans.push(Span::raw("  "));
    }

    // Show tree mode
    if app.tree_view {
        spans.push(Span::styled(
            pooled_fmt(format_args!("{} ", tr.status_tree)),
            Style::default().fg(theme.process_tree),
        ));
    }

    // Show tagged count
    if !app.tagged_pids.is_empty() {
        spans.push(Span::styled(
            pooled_fmt(format_args!(
                "{} ",
                fill(tr.status_tagged, &[&app.tagged_pids.len()])
            )),
            Style::default().fg(theme.process_tag),
        ));
    }

    // Show sort column
    spans.push(Span::styled(
        pooled_fmt(format_args!(
            "{} ",
            fill(
                tr.status_sort,
                &[&format_args!(
                    "{}{}",
                    app.sort_column.label(tr),
                    if app.sort_ascending { "↑" } else { "↓" }
                )]
            )
        )),
        Style::default().fg(theme.text_dim),
    ));

    if let Some(hint) = app.language_hint {
        spans.push(Span::styled(hint, Style::default().fg(theme.label)));
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_get_the_room_they_need() {
        let bar = |labels: [&'static str; 10]| {
            let keys = ["F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10"];
            std::array::from_fn::<KeySlot, 10, _>(|i| (Some(i as u8 + 1), keys[i], labels[i]))
        };
        let english = bar([
            "Help", "Setup", "Search", "Filter", "Tree", "SortBy", "Nice -", "Nice +", "Kill",
            "Quit",
        ]);
        let fit = |keys: &[KeySlot], width| {
            let widths = LabelWidths::fit(keys, width);
            (widths.min, widths.max)
        };
        // 21 cells of keys, 10 gaps, and 6 cells per label.
        assert_eq!(fit(&english, 91), (6, 12));
        assert_eq!(fit(&english, 90), (0, 12), "whole, without padding");
        assert_eq!(fit(&english, 80), (0, 5));
        assert_eq!(fit(&english, 31), (0, 0));
        assert_eq!(fit(&english, 0), (0, 0));

        // One long label does not make the others as wide.
        let long = bar([
            "Hilfe",
            "Setup",
            "Suchen",
            "Filtern",
            "Baum",
            "Sortieren",
            "Prio +",
            "Prio -",
            "Beenden",
            "Ende",
        ]);
        assert_eq!(fit(&long, 120), (6, 12));
        assert_eq!(LabelWidths::fit(&long, 120).of("Sortieren"), 9);
        assert_eq!(fit(&long, 80), (0, 5));
    }
}
