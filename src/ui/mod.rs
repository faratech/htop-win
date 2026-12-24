pub mod colors;
pub mod dialogs;
mod footer;
mod header;
mod process_list;
mod text_lines;
mod text_pool;

// Cross-module use (App computes collector gates from header visibility).
pub(crate) use header::filler_plan;

use crate::terminal::{Frame, Line, Modifier, Rect, Span, Style};
use text_pool::{pooled_fmt, pooled_spans, recycle_span_vec};

use crate::app::{App, DialogState};

/// Draw the entire UI
pub fn draw(frame: &mut Frame, app: &mut App) {
    let size = frame.area();
    let theme = &app.theme;

    // Track terminal width for responsive header layout
    app.terminal_width = size.width;

    // Clear UI regions from previous frame (they'll be repopulated during this render)
    app.ui_bounds.clear_regions();

    // Reset cached dialog geometry; the active dialog's draw fn repopulates it.
    // Preserve `dialog_list_offset` while a dialog remains open so scrolled list
    // dialogs don't jump or mis-target double-clicks.
    app.dialog_area = None;
    app.dialog_inner = None;
    if matches!(app.dialog, crate::app::DialogState::None) {
        app.dialog_list_offset = 0;
    }
    app.dialog_header_rows = 0;
    app.dialog_scroll_rows = 0;

    // Base layer on the theme background: header, tabs, table and footer
    // paint whole rows through `Frame::paint_row`, so a retained frame only
    // repaints rows whose content changed.
    frame.begin(theme.background);

    // Main layout: header, tab bar, process list, footer
    // Header is hidden if app.show_header is false
    let tab_bar_height = if app.screen_tabs.len() > 1 && size.height >= 3 {
        1
    } else {
        0
    };
    // Keep the heading and at least one data row even on short terminals.
    let footer_height = size.height.saturating_sub(tab_bar_height + 2).min(2);
    let header_height = if app.show_header {
        header::calculate_header_height(app).min(
            size.height
                .saturating_sub(tab_bar_height + footer_height + 1 + 3),
        )
    } else {
        0
    };
    let remaining = size.height.saturating_sub(header_height + tab_bar_height);
    let process_height = remaining.saturating_sub(footer_height);

    let mut top = size.y;
    let chunks = [header_height, tab_bar_height, process_height, footer_height].map(|height| {
        let chunk = Rect::new(size.x, top, size.width, height.min(size.bottom() - top));
        top += chunk.height;
        chunk
    });

    // Update UI bounds for mouse/keyboard navigation
    app.ui_bounds.header_y_start = 0;
    app.ui_bounds.header_y_end = if app.show_header {
        chunks[0].y + chunks[0].height
    } else {
        0
    };
    app.ui_bounds.tab_bar_y = chunks[1].y;
    app.ui_bounds.tab_bar_visible = tab_bar_height > 0;
    app.ui_bounds.column_header_y = chunks[2].y;
    app.ui_bounds.process_list_y_start = chunks[2].y + chunks[2].height.min(1);
    app.ui_bounds.process_list_y_end = chunks[2].y + chunks[2].height;
    app.ui_bounds.footer_y_start = chunks[3].y;

    // Click regions of the headings; process_list::draw paints at these widths.
    process_list::place_columns(
        &mut app.ui_bounds.columns,
        &app.cached_visible_columns,
        chunks[2],
        app.tr,
    );

    // Draw header (CPU bars, memory, etc.) if visible
    if app.show_header {
        header::draw(frame, app, chunks[0]);
    }

    // Draw tab bar (if multiple tabs)
    if tab_bar_height > 0 {
        draw_tab_bar(frame, app, chunks[1]);
    }

    // Store visible height for scrolling calculations
    app.set_visible_height(chunks[2].height.saturating_sub(1) as usize);

    // Draw process list
    process_list::draw(frame, app, chunks[2]);

    // Draw footer (function keys)
    footer::draw(frame, app, chunks[3]);

    // Everything below is an overlay drawn over the base layer.
    frame.finish_base();

    // Draw dialog overlays if needed
    match &app.dialog {
        DialogState::Help { .. } => dialogs::draw_help(frame, app),
        DialogState::Search { .. } => dialogs::draw_search(frame, app),
        DialogState::Filter { .. } => dialogs::draw_filter(frame, app),
        DialogState::SortSelect { .. } => dialogs::draw_sort_select(frame, app),
        DialogState::Kill { .. } => dialogs::draw_kill_confirm(frame, app),
        DialogState::Priority { .. } => dialogs::draw_priority(frame, app),
        DialogState::Setup { .. } => dialogs::draw_setup(frame, app),
        DialogState::ProcessInfo { .. } => dialogs::draw_process_info(frame, app),
        DialogState::UserSelect { .. } => dialogs::draw_user_select(frame, app),
        DialogState::Environment { .. } => dialogs::draw_environment(frame, app),
        DialogState::Language { .. } => dialogs::draw_language(frame, app),
        DialogState::ColorScheme { .. } => dialogs::draw_color_scheme(frame, app),
        DialogState::GpuSelect { .. } => dialogs::draw_gpu_select(frame, app),
        DialogState::CommandWrap { .. } => dialogs::draw_command_wrap(frame, app),
        DialogState::ColumnConfig { .. } => dialogs::draw_column_config(frame, app),
        DialogState::Affinity { .. } => dialogs::draw_affinity(frame, app),
        DialogState::ConfirmReset => dialogs::draw_confirm_reset(frame, app),
        DialogState::None => {}
    }

    // Keep errors visible until dismissed so long diagnostics remain readable.
    if app.last_error.is_some() {
        dialogs::draw_error(frame, app);
    }
}

/// Draw the screen tab bar (like htop's [Main] [I/O] tabs)
fn draw_tab_bar(frame: &mut Frame, app: &mut App, area: Rect) {
    use crate::app::{UIElement, UIRegion};
    let theme = &app.theme;
    let mut spans = pooled_spans();
    let mut x_pos = area.x + 1; // Start after leading space

    // Add a leading space
    spans.push(Span::raw(" "));

    for (i, tab) in app.screen_tabs.iter().enumerate() {
        let is_active = i == app.active_tab;
        let label = pooled_fmt(format_args!("[{}]", tab.title(app.tr)));
        // Measure in display cells, not bytes: tab names are user-editable
        // and may contain multi-byte characters, which would otherwise
        // register a click region wider than the drawn label.
        let label_width = unicode_width::UnicodeWidthStr::width(label.as_str()) as u16;

        if is_active {
            // Active tab: same as htop - bold with selection colors
            spans.push(Span::styled(
                label,
                Style::default()
                    .fg(theme.selection_fg)
                    .bg(theme.selection_bg)
                    .add_modifier(Modifier::BOLD),
            ));
        } else {
            // Inactive tab: dim
            spans.push(Span::styled(
                label,
                Style::default().fg(theme.text_dim).bg(theme.background),
            ));
        }

        // Register click region for this tab
        app.ui_bounds.add_region(UIRegion::new(
            UIElement::ScreenTab(i),
            x_pos,
            area.y,
            label_width,
            1,
        ));

        x_pos += label_width + 1; // +1 for space separator
        spans.push(Span::raw(" "));
    }

    let line = Line::from(spans);
    frame.paint_line(area, &line, Style::default().bg(theme.background));
    recycle_span_vec(line.spans);
}

/// Append `text` to `out`, cut or space-padded to exactly `width` cells.
/// Terminal cells, not characters: a Chinese character takes two.
pub(crate) fn push_cells(out: &mut String, text: &str, width: usize) {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    let mut used = 0;
    for cluster in text.graphemes(true) {
        let cells = cluster.width();
        if used + cells > width {
            break;
        }
        out.push_str(cluster);
        used += cells;
    }
    out.extend(std::iter::repeat_n(' ', width - used));
}

/// Append `text` to `out`, right-aligned in `width` cells (the cell-aware
/// `{:>width$}`).
pub(crate) fn push_cells_right(out: &mut String, text: &str, width: usize) {
    let missing = width.saturating_sub(unicode_width::UnicodeWidthStr::width(text));
    out.extend(std::iter::repeat_n(' ', missing));
    out.push_str(text);
}

/// `text` space-padded to at least `width` cells (the cell-aware
/// `{:<width$}`), written without a string of its own.
pub(crate) fn pad_cells(text: &str, width: usize) -> impl std::fmt::Display {
    let missing = width.saturating_sub(unicode_width::UnicodeWidthStr::width(text));
    std::fmt::from_fn(move |f| write!(f, "{text}{:missing$}", ""))
}

/// Center a rectangle within another
/// (`Layout::split` with a `Constraint::Percentage` on each side, without its
/// vectors).
pub fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let part = |total: u16, percent: u16| (u32::from(total) * u32::from(percent) / 100) as u16;
    let height = part(r.height, percent_y);
    if r.width == 0 || height == 0 {
        return Rect::default();
    }
    Rect::new(
        r.x + part(r.width, (100 - percent_x) / 2),
        r.y + part(r.height, (100 - percent_y) / 2),
        part(r.width, percent_x),
        height,
    )
}

/// Center a fixed-size rectangle within another
pub fn centered_rect_fixed(width: u16, height: u16, r: Rect) -> Rect {
    let x = r.x + (r.width.saturating_sub(width)) / 2;
    let y = r.y + (r.height.saturating_sub(height)) / 2;
    Rect::new(x, y, width.min(r.width), height.min(r.height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::{Constraint, Direction, Layout};

    #[test]
    fn centered_rect_matches_layout_split() {
        let middle = |direction, percent: u16, area| {
            let side = Constraint::Percentage((100 - percent) / 2);
            Layout::default()
                .direction(direction)
                .constraints([side, Constraint::Percentage(percent), side])
                .split(area)[1]
        };
        for (x, y) in [(80, 80), (60, 60), (70, 80), (80, 70), (55, 100)] {
            for width in 0..=250 {
                for height in 0..=90 {
                    let area = Rect::new(2, 1, width, height);
                    let expected = middle(
                        Direction::Horizontal,
                        x,
                        middle(Direction::Vertical, y, area),
                    );
                    assert_eq!(centered_rect(x, y, area), expected, "{x}%x{y}% of {area:?}");
                }
            }
        }
    }
}
