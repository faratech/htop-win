use crate::terminal::{
    Block, Borders, Clear, Frame, Modifier, Rect, Scrollbar, ScrollbarOrientation, ScrollbarState,
    Span, Style,
};

use crate::app::{App, DialogState, SetupEntry, SetupItem, SortColumn};
use crate::i18n::{LANGUAGES, Strings, fill};
use crate::ui::colors::{ColorScheme, Theme};
use crate::ui::text_lines::{TextLines, wrap_text};
use crate::ui::text_pool::{pooled_display, pooled_fmt, recycle_string};
use crate::ui::{centered_rect, centered_rect_fixed, pad_cells};

/// Style for selected item in lists (uses theme colors)
fn selected_style(theme: &Theme) -> Style {
    Style::default()
        .fg(theme.selection_fg)
        .bg(theme.selection_bg)
        .add_modifier(Modifier::BOLD)
}

/// Style for unselected item in lists (uses theme colors)
fn normal_style(theme: &Theme) -> Style {
    Style::default().fg(theme.text)
}

/// Get style based on selection state
fn item_style(is_selected: bool, theme: &Theme) -> Style {
    if is_selected {
        selected_style(theme)
    } else {
        normal_style(theme)
    }
}

/// Unstyled text: it keeps the colors of the dialog.
const PLAIN: Style = Style {
    fg: None,
    bg: None,
    add_modifier: Modifier::empty(),
    sub_modifier: Modifier::empty(),
};

/// A dialog's own colors.
fn dialog_style(theme: &Theme) -> Style {
    Style::default().fg(theme.text).bg(theme.background)
}

/// Clear `area` and draw a frame there. Returns the area inside it.
fn draw_box(frame: &mut Frame, area: Rect, title: &str, border: Style, style: Style) -> Rect {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border)
        .style(style);
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    if area.width > 2 {
        frame.buffer_mut().set_spans(
            area.x + 1,
            area.y,
            &[Span::raw(" "), Span::raw(title), Span::raw(" ")],
            PLAIN,
            area.width - 2,
        );
    }
    inner
}

/// Paint `lines` into `area`, starting with line `first`.
fn paint_lines(frame: &mut Frame, area: Rect, style: Style, lines: &TextLines, first: usize) {
    let buf = frame.buffer_mut();
    buf.set_style(area, style);
    for (y, line) in (area.y..area.bottom()).zip(first..lines.len()) {
        lines.paint(buf, line, area.x, y, area.width);
    }
}

/// Render a scrollable line-based dialog. Clamps `*scroll` so content can't
/// be scrolled past its end — total/visible line counts are only known here
/// at render time, and a draw runs between every two input events, so input
/// handlers leave offsets unbounded (e.g. End sets usize::MAX).
fn render_scrollable_dialog(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    theme: &Theme,
    lines: TextLines,
    scroll: &mut usize,
) {
    let total_lines = lines.len();
    let visible_lines = area.height.saturating_sub(2) as usize; // Account for border
    *scroll = (*scroll).min(total_lines.saturating_sub(visible_lines));
    render_scrolled_lines(
        frame,
        area,
        title,
        theme,
        lines,
        *scroll,
        total_lines,
        *scroll,
    );
}

/// Render a text dialog of `total_lines` lines scrolled to line `scroll`,
/// which is line `first` of `lines`.
#[allow(clippy::too_many_arguments)]
fn render_scrolled_lines(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    theme: &Theme,
    lines: TextLines,
    first: usize,
    total_lines: usize,
    scroll: usize,
) {
    let visible_lines = area.height.saturating_sub(2) as usize; // Account for border
    let border = Style::default().fg(theme.border);
    let background = Style::default().bg(theme.background);
    let inner = draw_box(frame, area, title, border, background);
    paint_lines(frame, inner, dialog_style(theme), &lines, first);
    lines.recycle();

    // A zero-width dialog (tiny terminal) has no column for a scrollbar.
    if total_lines > visible_lines && area.width > 0 {
        let scrollbar_area = Rect::new(
            area.x + area.width - 1,
            area.y + 1,
            1,
            area.height.saturating_sub(2),
        );
        let mut scrollbar_state = ScrollbarState::new(total_lines)
            .viewport_content_length(visible_lines)
            .position(scroll);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .style(Style::default().fg(theme.text));
        frame.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
    }
}

/// Cache a dialog's geometry on `app` for the mouse handler. Text/content
/// dialogs have no selectable rows, so the list offset/header rows are zeroed.
fn cache_dialog_geometry(app: &mut App, area: Rect) {
    app.dialog_area = Some(area);
    app.dialog_inner = Some(area.inner(1));
    app.dialog_list_offset = 0;
    app.dialog_header_rows = 0;
    app.dialog_scroll_rows = 0;
}

/// Render a selectable list dialog with a unified scroll model:
/// `header_rows` leading lines pinned to the top, a scrollable middle region
/// that auto-scrolls to keep `selected` visible, and `footer_rows` trailing
/// lines pinned to the bottom. A scrollbar is drawn beside the middle region
/// only when it overflows. `selected` is an index into `items` within the
/// scrollable range (`header_rows ..= items.len()-footer_rows-1`). The drawn
/// geometry (area, inner rect, scroll offset, header rows) is cached on `app`
/// so the mouse handler can map a click back to the item under it.
#[allow(clippy::too_many_arguments)]
fn render_list_dialog(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    title: &str,
    items: TextLines,
    selected: usize,
    header_rows: usize,
    footer_rows: usize,
) {
    let inner = area.inner(1);
    let inner_height = inner.height as usize;
    let total = items.len();
    let pinned = header_rows + footer_rows;

    // Rows available to the scrollable middle region, and how many items it holds.
    let scroll_height = inner_height.saturating_sub(pinned);
    let scrollable_len = total.saturating_sub(pinned);

    // Keep the existing scroll offset stable while `selected` stays inside the
    // visible viewport, clamping minimally only when `selected` moves out of
    // range (prevents double-click mis-targeting and upward scroll jumps).
    let sel_in_scroll = selected
        .saturating_sub(header_rows)
        .min(scrollable_len.saturating_sub(1));
    let max_offset = scrollable_len.saturating_sub(scroll_height);
    let offset = if scroll_height == 0 || scrollable_len <= scroll_height {
        0
    } else {
        let mut off = app.dialog_list_offset.min(max_offset);
        if sel_in_scroll < off {
            off = sel_in_scroll;
        } else if sel_in_scroll >= off + scroll_height {
            off = (sel_in_scroll - scroll_height + 1).min(max_offset);
        }
        off
    };

    let footer_start = total.saturating_sub(footer_rows);
    let scroll_start = header_rows + offset;
    let scroll_end = scroll_start + scroll_height;
    let selected_row_style = item_style(true, &app.theme);

    // Paint the visible items in order: header, scrolled middle, footer. The
    // selection highlight spans the full dialog inner width.
    let border = Style::default().fg(app.theme.border);
    let background = Style::default().bg(app.theme.background);
    draw_box(frame, area, title, border, background);
    let style = dialog_style(&app.theme);
    let buf = frame.buffer_mut();
    buf.set_style(inner, style);
    let visible = (0..total).filter(|&i| {
        i < header_rows || i >= footer_start || (scroll_start..scroll_end).contains(&i)
    });
    for (y, i) in (inner.y..inner.bottom()).zip(visible) {
        if i == selected && i >= header_rows && i < footer_start {
            let row = Rect::new(inner.x, y, inner.width, 1);
            buf.set_style(row, style.patch(selected_row_style));
        }
        items.paint(buf, i, inner.x, y, inner.width);
    }
    items.recycle();

    // Scrollbar beside the middle region only when it overflows.
    if scrollable_len > scroll_height && scroll_height > 0 && area.width > 0 {
        let scrollbar_area = Rect::new(
            area.x + area.width - 1,
            inner.y + header_rows as u16,
            1,
            scroll_height as u16,
        );
        let mut scrollbar_state = ScrollbarState::new(scrollable_len)
            .viewport_content_length(scroll_height)
            .position(offset);
        let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
            .style(Style::default().fg(app.theme.text_dim));
        frame.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
    }

    app.dialog_area = Some(area);
    app.dialog_inner = Some(inner);
    app.dialog_list_offset = offset;
    app.dialog_header_rows = header_rows;
    app.dialog_scroll_rows = scroll_height.min(scrollable_len);
}

/// A horizontal rule, to cut to length.
const RULE: &str = "────────────────────────────────────────────────────────────";

/// One entry of the help screen.
enum Help {
    Section(&'static str),
    /// Key or gesture, and what it does.
    Row(&'static str, &'static str),
    /// Free text; lines after the first are indented further.
    Note(&'static str),
}

/// The help screen's content. Key names are the same in every language.
fn help_entries(tr: &Strings) -> [Help; 92] {
    use Help::{Note, Row, Section};
    [
        Section(tr.help_navigation),
        Row("Tab", tr.help_next_tab),
        Row("Shift+Tab", tr.help_previous_tab),
        Row("Up/Down, j/k", tr.help_move),
        Row("Left/Right", tr.help_focus),
        Row("Enter", tr.help_activate),
        Row("PgUp/PgDown", tr.help_page),
        Row("Home/End, g/G", tr.help_first_last),
        Row("0-9", tr.help_pid_digits),
        Section(tr.help_function_keys),
        Row("F1, ?", tr.help_f1),
        Row("F2, S", tr.help_f2),
        Row("F3, /", tr.help_f3),
        Row("F4, \\", tr.help_f4),
        Row("F5, t", tr.help_f5),
        Row("F6, >, ., <, ,", tr.help_f6),
        Row("F7, ]", tr.help_f7),
        Row("F8, [", tr.help_f8),
        Row("F9", tr.help_f9),
        Row("F10, q, Q", tr.help_quit),
        Section(tr.help_tagging),
        Row("Space", tr.help_tag),
        Row("c", tr.help_tag_children),
        Row("Ctrl+T", tr.help_tag_name),
        Row("Ctrl+A", tr.help_tag_visible),
        Row("U", tr.help_untag),
        Row("u", tr.help_user_filter),
        Row("F", tr.help_follow),
        Note(tr.help_tag_note),
        Section(tr.help_tree),
        Row("+, =", tr.help_expand),
        Row("-", tr.help_collapse),
        Row("*", tr.help_expand_all),
        Row("Backspace", tr.help_collapse_parent),
        Row(tr.mouse_double_click, tr.help_tag_branch),
        Section(tr.help_search_sort),
        Row("n", tr.help_find_next),
        Row("Shift+F3", tr.help_find_previous),
        Row("Esc", tr.help_clear_search),
        Row("N", tr.help_sort_pid),
        Row("P", tr.help_sort_cpu),
        Row("M", tr.help_sort_memory),
        Row("T", tr.help_sort_time),
        Row("I", tr.help_sort_reverse),
        Section(tr.help_actions),
        Row("Enter", tr.help_details),
        Row("Left / Right", tr.help_scroll_command),
        Row("e", tr.help_environment),
        Row("E", tr.help_efficiency),
        Row("F9 (S / R)", tr.help_kill_suspend),
        Row("o, O", tr.help_open_location),
        Row("y", tr.help_copy_path),
        Row("Y", tr.help_copy_pid),
        Row("w", tr.help_wrap_path),
        Row("a", tr.help_affinity),
        Row("i", tr.help_irix),
        Row("h, ?", tr.help_show_help),
        Row("Z", tr.help_pause),
        Section(tr.help_display),
        Row("#", tr.help_toggle_header),
        Row("p", tr.help_toggle_path),
        Row("K", tr.help_kernel_threads),
        Row("H", tr.help_user_threads),
        Row("Ctrl+L", tr.help_redraw),
        Note(tr.help_gpu_note),
        Section(tr.help_mouse),
        Row(tr.mouse_click_process, tr.help_click_process),
        Row(tr.mouse_double_click, tr.help_double_click),
        Row(tr.mouse_right_click, tr.help_right_click),
        Row(tr.mouse_middle_click, tr.help_middle_click),
        Row(tr.mouse_click_header, tr.help_click_header),
        Row(tr.mouse_click_meter, tr.help_click_meter),
        Row(tr.mouse_click_key, tr.help_click_key),
        Row(tr.mouse_scroll, tr.help_mouse_scroll),
        Row(tr.mouse_click_row, tr.help_click_row),
        Row(tr.mouse_click_outside, tr.help_click_outside),
        Section(tr.help_command_line),
        Row("-d, --delay MS", tr.help_opt_delay),
        Row("-u, --user USER", tr.help_opt_user),
        Row("-t, --tree", tr.help_opt_tree),
        Row("-s, --sort COLUMN", tr.help_opt_sort),
        Row("-p, --pid PID,...", tr.help_opt_pid),
        Row("-F, --filter STR", tr.help_opt_filter),
        Row("-n, --max-iterations N", tr.help_opt_iterations),
        Row("--no-mouse", tr.help_opt_no_mouse),
        Row("--no-color", tr.help_opt_no_color),
        Row("--no-meters", tr.help_opt_no_meters),
        Row("--readonly", tr.help_opt_readonly),
        Section(tr.help_general),
        Row("Ctrl+C", tr.help_quit),
        Row("Esc", tr.help_escape),
        Note(""),
    ]
}

/// Add the help screen's lines numbered `wanted` to `lines`, for a dialog with
/// `width` cells inside. Returns how many lines it has in all.
fn help_lines(
    tr: &Strings,
    width: usize,
    wanted: std::ops::Range<usize>,
    lines: &mut TextLines,
) -> usize {
    use unicode_width::UnicodeWidthStr;

    const RULE: &str = "  ─────────────────────────────────────────────────────────────";
    const BLANKS: &str = "                              ";

    // Keys and gestures are padded to one width, so what they do lines up.
    let keys_width = [
        tr.mouse_click_process,
        tr.mouse_double_click,
        tr.mouse_right_click,
        tr.mouse_middle_click,
        tr.mouse_click_header,
        tr.mouse_click_meter,
        tr.mouse_click_key,
        tr.mouse_scroll,
        tr.mouse_click_row,
        tr.mouse_click_outside,
    ]
    .into_iter()
    .map(|gesture| gesture.width() + 2)
    .fold(19, usize::max)
    .min(BLANKS.len() - 4);
    // Text that does not fit continues below, unless hardly any room is left.
    let wrap_width = |indent: usize| match width.saturating_sub(indent) {
        0..20 => 0,
        room => room,
    };

    let mut total = 0;
    let mut line = |parts: &[&str]| {
        if wanted.contains(&total) {
            for part in parts {
                lines.push(PLAIN, part);
            }
            lines.end();
        }
        total += 1;
    };
    line(&[]);
    wrap_text(tr.help_intro, wrap_width(2), |_, text| {
        line(&["  ", text.trim_start()]);
    });
    line(&[]);
    for (index, entry) in help_entries(tr).into_iter().enumerate() {
        match entry {
            Help::Section(title) => {
                if index > 0 {
                    line(&[]);
                }
                line(&[RULE]);
                line(&["  ", title]);
                line(&[RULE]);
            }
            Help::Row(keys, text) => {
                let gap = keys_width.saturating_sub(keys.width()).max(2);
                let mut first = true;
                wrap_text(text, wrap_width(4 + keys.width() + gap), |_, text| {
                    if std::mem::take(&mut first) {
                        line(&["    ", keys, &BLANKS[..gap], text]);
                    } else {
                        line(&[&BLANKS[..4 + keys_width], text.trim_start()]);
                    }
                });
            }
            Help::Note(text) => {
                for (index, text) in text.lines().enumerate() {
                    let mut indent = if index == 0 { "    " } else { "          " };
                    wrap_text(text, wrap_width(indent.len()), |_, text| {
                        line(&[indent, text.trim_start()]);
                        indent = "          ";
                    });
                }
            }
        }
    }
    line(&[]);
    for text in [tr.help_scroll, tr.help_close] {
        wrap_text(text, wrap_width(2), |_, text| {
            line(&["  ", text.trim_start()]);
        });
    }
    line(&[]);
    total
}

/// Width that fits text of `widest` cells inside a bordered dialog, but at
/// least `min` (`centered_rect_fixed` caps it to the screen).
fn dialog_width(min: u16, widest: usize) -> u16 {
    min.max(u16::try_from(widest + 2).unwrap_or(u16::MAX))
}

/// [`dialog_width`] for a list with a title: neither is cut off.
fn list_width(min: u16, title: &str, items: &TextLines) -> u16 {
    dialog_width(min, items.width(0..items.len()).max(cells(title) + 2))
}

/// Terminal cells `text` takes when written out.
fn cells(text: impl std::fmt::Display) -> usize {
    struct Cells(usize);
    impl std::fmt::Write for Cells {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 += unicode_width::UnicodeWidthStr::width(text);
            Ok(())
        }
    }
    let mut cells = Cells(0);
    let _ = std::fmt::Write::write_fmt(&mut cells, format_args!("{text}"));
    cells.0
}

/// Draw help dialog
pub fn draw_help(frame: &mut Frame, app: &mut App) {
    let DialogState::Help { scroll } = &mut app.dialog else {
        return;
    };
    let area = centered_rect(80, 80, frame.area());
    let theme = &app.theme;

    let visible_lines = usize::from(area.height.saturating_sub(2));
    let mut lines = TextLines::take();
    let width = usize::from(area.width.saturating_sub(2));
    let total_lines = help_lines(app.tr, width, 0..0, &mut lines);
    *scroll = (*scroll).min(total_lines.saturating_sub(visible_lines));
    help_lines(app.tr, width, *scroll..*scroll + visible_lines, &mut lines);

    let title = app.tr.title_help;
    render_scrolled_lines(frame, area, title, theme, lines, 0, total_lines, *scroll);
    cache_dialog_geometry(app, area);
}

/// Draw search dialog
pub fn draw_search(frame: &mut Frame, app: &mut App) {
    draw_input(frame, app, app.tr.title_search, "/", "");
}

/// Draw filter dialog
pub fn draw_filter(frame: &mut Frame, app: &mut App) {
    draw_input(frame, app, app.tr.title_filter, app.tr.label_filter, " ");
}

/// Draw a one-line text field after `label` and `gap`.
fn draw_input(frame: &mut Frame, app: &mut App, title: &str, label: &str, gap: &str) {
    let Some((buffer, cursor)) = app.dialog.input_buffer() else {
        return;
    };
    let width = dialog_width(50, cells(title) + 2);
    let area = centered_rect_fixed(width, 3, frame.area());
    let theme = &app.theme;
    // Border, label, input, border, and a cell for the cursor at the end.
    let label_width = (cells(label) + gap.len()).min(40) as u16;
    let max_input_width = area.width.saturating_sub(label_width + 3) as usize;
    let (visible_buffer, cursor_width) = input_window(buffer, cursor, max_input_width);
    let mut lines = TextLines::take();
    lines.line(PLAIN, format_args!("{label}{gap}{visible_buffer}"));

    let border = Style::default().fg(theme.border);
    let inner = draw_box(frame, area, title, border, PLAIN);
    paint_lines(frame, inner, dialog_style(theme), &lines, 0);
    lines.recycle();

    if area.width >= label_width + 3 && area.height >= 3 {
        let max_x = area.right().saturating_sub(2);
        let cursor_x = (area.x + 1 + label_width + cursor_width as u16).min(max_x);
        frame.set_cursor_position((cursor_x, area.y + 1));
    }
    cache_dialog_geometry(app, area);
}

/// The part of `buffer` to show in `width` cells so that the cursor is in it,
/// and the cursor's cell in that part.
fn input_window(buffer: &str, cursor: usize, width: usize) -> (&str, usize) {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    if width == 0 {
        return ("", 0);
    }
    // Input editing stores byte offsets; display only complete clusters.
    let cursor = buffer
        .grapheme_indices(true)
        .map(|(idx, _)| idx)
        .chain(std::iter::once(buffer.len()))
        .take_while(|idx| *idx <= cursor.min(buffer.len()))
        .last()
        .unwrap_or(0);
    let mut start = 0;
    if buffer[..cursor].width() > width {
        start = buffer[..cursor]
            .grapheme_indices(true)
            .map(|(idx, _)| idx)
            .chain(std::iter::once(cursor))
            .find(|idx| buffer[*idx..cursor].width() <= width)
            .unwrap_or(cursor);
    }
    let mut end = start;
    let mut used_width = 0;
    for cluster in buffer[start..].graphemes(true) {
        let cluster_width = cluster.width();
        if used_width + cluster_width > width {
            break;
        }
        end += cluster.len();
        used_width += cluster_width;
    }
    (&buffer[start..end], buffer[start..cursor].width())
}

/// Draw sort selection dialog
pub fn draw_sort_select(frame: &mut Frame, app: &mut App) {
    let DialogState::SortSelect { index } = &app.dialog else {
        return;
    };
    let index = *index;
    let columns = SortColumn::all();

    let mut items = TextLines::take();
    for (idx, col) in columns.iter().enumerate() {
        let indicator = if *col == app.sort_column {
            if app.sort_ascending { " ▲" } else { " ▼" }
        } else {
            ""
        };
        items.line(
            item_style(idx == index, &app.theme),
            format_args!(" {}{indicator}", pad_cells(col.label(app.tr), 12)),
        );
    }
    let title = app.tr.title_sort;
    let width = list_width(30, title, &items);
    let area = centered_rect_fixed(width, (columns.len() + 2) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 0);
}

/// Wide enough that no question or action is cut off, whatever the language.
fn kill_dialog_width(tr: &Strings) -> u16 {
    let hint = format_args!(
        "[Y/Enter] {}  [S] {}  [R] {}  [N/Esc] {}",
        tr.action_kill, tr.action_suspend, tr.action_resume, tr.action_cancel
    );
    let widest = cells(tr.kill_ask_one)
        .max(cells(fill(tr.kill_ask_many, &[&9999])))
        .max(cells(hint));
    dialog_width(59, widest)
}

/// Draw kill confirmation dialog
pub fn draw_kill_confirm(frame: &mut Frame, app: &mut App) {
    let DialogState::Kill { request } = &app.dialog else {
        return;
    };
    let tagged_count = request.tagged_count();

    // Determine dialog height based on tagged processes
    let base_height = if tagged_count > 0 { 10 } else { 9 };
    let extra_height = tagged_count.min(8) as u16; // Show up to 8 tagged processes
    let height = base_height + extra_height;

    let theme = &app.theme;
    let tr = app.tr;
    let kill_width = kill_dialog_width(tr);
    let question = Style::default()
        .fg(theme.failed_read)
        .add_modifier(Modifier::BOLD);
    let text = Style::default().fg(theme.text);
    let dim = Style::default().fg(theme.text_dim);
    let pid_style = Style::default().fg(theme.meter_value_warn);

    let mut lines = TextLines::take();
    if tagged_count > 0 {
        // Multiple processes - show list
        lines.line(question, fill(tr.kill_ask_many, &[&tagged_count]));
        lines.end();

        // List tagged processes (show up to 8)
        for (shown, target) in request.targets().iter().enumerate() {
            if shown >= 8 {
                lines.push(dim, "  ");
                lines.line(dim, fill(tr.kill_more, &[&(tagged_count - 8)]));
                break;
            }
            lines.push(pid_style, format_args!("  {} ", target.identity.pid));
            lines.line(text, &target.name);
        }
    } else {
        let Some(target) = request.targets().first() else {
            return;
        };
        lines.line(question, tr.kill_ask_one);
        lines.end();

        let labels = [tr.kill_pid, tr.kill_name, tr.kill_command];
        let label_width = labels.map(cells).into_iter().max().unwrap_or(0) + 1;
        let [pid, name, command] = labels.map(|label| pad_cells(label, label_width));
        lines.push(dim, pid);
        lines.line(pid_style, target.identity.pid);
        lines.push(dim, name);
        lines.line(text, &target.name);
        let area_width = kill_width.min(frame.area().width);
        let cmd_max = (area_width as usize)
            .saturating_sub(label_width + 4)
            .max(12);
        let (shown, ellipsis) = truncate_str(&target.command, cmd_max);
        lines.push(dim, command);
        lines.line(dim, format_args!("{shown}{ellipsis}"));
    }

    // The keys are the same in every language.
    lines.end();
    for (key, color, action, gap) in [
        ("[Y/Enter]", theme.meter_value_ok, tr.action_kill, "  "),
        ("[S]", theme.meter_value_warn, tr.action_suspend, "  "),
        ("[R]", theme.meter_label, tr.action_resume, "  "),
        ("[N/Esc]", theme.failed_read, tr.action_cancel, ""),
    ] {
        lines.push(Style::default().fg(color), key);
        lines.push(PLAIN, format_args!(" {action}{gap}"));
    }
    lines.end();

    let area = centered_rect_fixed(kill_width, height, frame.area());
    render_confirmation(frame, area, tr.title_kill, theme, lines);
    cache_dialog_geometry(app, area);
}

/// Draw a question about something that cannot be undone.
fn render_confirmation(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    theme: &Theme,
    lines: TextLines,
) {
    let border = Style::default().fg(theme.failed_read);
    let background = Style::default().bg(theme.background);
    let inner = draw_box(frame, area, title, border, background);
    paint_lines(frame, inner, dialog_style(theme), &lines, 0);
    lines.recycle();
}

/// Draw reset settings confirmation dialog
pub fn draw_confirm_reset(frame: &mut Frame, app: &mut App) {
    let theme = &app.theme;
    let tr = app.tr;

    let mut lines = TextLines::take();
    lines.line(
        Style::default()
            .fg(theme.failed_read)
            .add_modifier(Modifier::BOLD),
        tr.reset_ask,
    );
    lines.end();
    lines.line(Style::default().fg(theme.text_dim), tr.reset_note);
    lines.end();
    lines.push(Style::default().fg(theme.meter_value_ok), "[Y/Enter]");
    lines.push(PLAIN, format_args!(" {}  ", tr.action_reset));
    lines.push(Style::default().fg(theme.failed_read), "[N/Esc]");
    lines.push(PLAIN, format_args!(" {}", tr.action_cancel));
    lines.end();

    let width = dialog_width(52, lines.width(0..lines.len()));
    let area = centered_rect_fixed(width, 8, frame.area());
    render_confirmation(frame, area, tr.title_reset, theme, lines);
    cache_dialog_geometry(app, area);
}

/// Draw priority class dialog
pub fn draw_priority(frame: &mut Frame, app: &mut App) {
    use crate::app::WindowsPriorityClass;

    let DialogState::Priority {
        class_index,
        identity,
        name,
        ..
    } = &app.dialog
    else {
        return;
    };
    let class_index = *class_index;
    let identity = *identity;
    let pid = identity.pid;
    let tr = app.tr;
    let title = pooled_fmt(format_args!("{}", fill(tr.title_priority, &[&pid, name])));
    let classes = WindowsPriorityClass::all();

    // Read efficiency state from the captured pid (not the live selection): a
    // background re-sort can move a different process under the cursor while the
    // dialog is open, which would otherwise display a mismatched flag.
    let efficiency_mode = app
        .process_by_identity(identity)
        .map(|p| p.efficiency_mode)
        .unwrap_or(false);

    let theme = &app.theme;

    // Build list of priority classes with base priority values
    let name_width = classes
        .iter()
        .map(|class| cells(class.name(tr)))
        .fold(14, usize::max);
    let mut items = TextLines::take();
    for (idx, class) in classes.iter().enumerate() {
        let selected = idx == class_index;
        items.line(
            item_style(selected, theme),
            format_args!(
                "{}{} {}",
                if selected { "▶ " } else { "  " },
                pad_cells(class.name(tr), name_width),
                fill(
                    tr.priority_base,
                    &[&format_args!("{:>2}", class.base_priority())]
                )
            ),
        );
    }

    // Add separator, efficiency mode option, and key hint as pinned footer
    // rows (not selectable, so they stay out of the scroll range and remain
    // visible even when the class list scrolls on short terminals).
    items.end();
    let footer = items.len();
    let dim = Style::default().fg(theme.text_dim);
    items.push(
        Style::default().fg(theme.label),
        format_args!("  {} ", tr.priority_efficiency),
    );
    if efficiency_mode {
        let on = Style::default().fg(theme.meter_value_ok);
        items.line(on, format_args!("{} 🌿", tr.priority_efficiency_on));
    } else if crate::system::efficiency_read_supported() {
        items.line(dim, tr.priority_efficiency_off);
    } else {
        items.line(dim, tr.priority_efficiency_unknown);
    }
    items.line(dim, tr.priority_hint);
    let area = centered_rect_fixed(
        dialog_width(55, items.width(footer..items.len())),
        (classes.len() + 8) as u16,
        frame.area(),
    );

    render_list_dialog(frame, app, area, &title, items, class_index, 0, 3);
    recycle_string(title);
}

/// Draw setup menu
pub fn draw_setup(frame: &mut Frame, app: &mut App) {
    let DialogState::Setup { selected } = &app.dialog else {
        return;
    };
    let selected = *selected;
    let theme = &app.theme;
    let tr = app.tr;
    let area = centered_rect(60, 60, frame.area());
    // Values line up in one column after the widest label.
    let label_width = SetupItem::ALL
        .iter()
        .map(|item| cells(item.label(tr)))
        .fold(28, usize::max);

    // Entries come from SetupEntry::ALL — headers and items in display order.
    let mut items = TextLines::take();
    for (idx, entry) in SetupEntry::ALL.iter().enumerate() {
        match entry {
            SetupEntry::Section(section) => {
                let title = section.title(tr);
                let rule_len = 42usize.saturating_sub(cells(title) + 4);
                let heading = Style::default()
                    .fg(theme.meter_label)
                    .add_modifier(Modifier::BOLD);
                items.push(heading, format_args!("── {title} "));
                items.line(
                    Style::default().fg(theme.border),
                    &RULE[..rule_len * "─".len()],
                );
            }
            SetupEntry::Item(item) => {
                items.push(
                    item_style(idx == selected, theme),
                    format_args!("   {} ", pad_cells(item.label(tr), label_width)),
                );
                let value = Style::default().fg(theme.meter_value_ok);
                if *item == SetupItem::RefreshRate {
                    items.line(value, format_args!("{} ms", app.config.refresh_rate_ms));
                } else {
                    items.line(value, setup_item_value(*item, app));
                }
            }
        }
    }
    let width = list_width(area.width, tr.title_setup, &items);
    let area = Rect {
        y: area.y,
        ..centered_rect_fixed(width, area.height, frame.area())
    };
    render_list_dialog(frame, app, area, tr.title_setup, items, selected, 0, 0);
}

/// The displayed value for a Setup row, read from live app/config state.
fn setup_item_value(item: SetupItem, app: &App) -> &str {
    let tr = app.tr;
    match item {
        SetupItem::RefreshRate => "", // a number, see `draw_setup`
        SetupItem::AutoUpdate => yes_no(app.config.auto_update, tr),
        SetupItem::MouseEnabled => yes_no(app.config.mouse_enabled, tr),
        SetupItem::CpuMeterMode => meter_mode_name(app.config.cpu_meter_mode, tr),
        SetupItem::MemoryMeterMode => meter_mode_name(app.config.memory_meter_mode, tr),
        SetupItem::GpuMeterMode => meter_mode_name(app.config.gpu_meter_mode, tr),
        SetupItem::NpuMeterMode => meter_mode_name(app.config.npu_meter_mode, tr),
        SetupItem::ShowKernelThreads => yes_no(app.config.show_kernel_threads, tr),
        SetupItem::ShowUserThreads => yes_no(app.config.show_user_threads, tr),
        SetupItem::ShowProgramPath => yes_no(app.config.show_program_path, tr),
        SetupItem::HighlightBasename => yes_no(app.config.highlight_basename, tr),
        SetupItem::HighlightNewProcesses => yes_no(app.config.highlight_new_processes, tr),
        SetupItem::HighlightLargeNumbers => yes_no(app.config.highlight_large_numbers, tr),
        SetupItem::IrixMode => yes_no(app.config.irix_mode, tr),
        SetupItem::CountCpusFromOne => yes_no(app.config.count_cpus_from_one, tr),
        SetupItem::TreeView => yes_no(app.tree_view, tr),
        SetupItem::ConfirmKill => yes_no(app.config.confirm_kill, tr),
        SetupItem::Language => app.language.name,
        SetupItem::ColorScheme => app.config.color_scheme.name(tr),
        SetupItem::ConfigureColumns => "→",
        SetupItem::GpuMeterAdapter => {
            (app.config.gpu_meter_adapter.as_deref()).unwrap_or(tr.gpu_auto)
        }
        SetupItem::ResetAllSettings => "⚠",
    }
}

fn yes_no(value: bool, tr: &Strings) -> &'static str {
    if value { tr.yes } else { tr.no }
}

fn meter_mode_name(mode: crate::config::MeterMode, tr: &Strings) -> &'static str {
    use crate::config::MeterMode;
    match mode {
        MeterMode::Bar => tr.mode_bar,
        MeterMode::Text => tr.mode_text,
        MeterMode::Graph => tr.mode_graph,
        MeterMode::Hidden => tr.mode_hidden,
    }
}

/// The process details as text, one `label  value` row per line.
fn process_info_text(proc: &crate::system::ProcessInfo, tr: &Strings) -> impl std::fmt::Display {
    let status_desc = match proc.status {
        b'R' => tr.state_running,
        b'S' => tr.state_sleeping,
        b'D' => tr.state_disk_wait,
        b'I' => tr.state_idle,
        b'Z' => tr.state_zombie,
        b'T' => tr.state_stopped,
        b'?' => tr.state_not_exposed,
        _ => tr.unknown,
    };
    let exe_path: &str = if proc.exe_path.is_empty() {
        tr.info_access_denied
    } else {
        &proc.exe_path
    };
    let architecture = match proc.arch.as_str() {
        "" => tr.info_native,
        name => name,
    };
    let (elevated, shield) = if proc.is_elevated {
        (tr.yes, " 🛡️")
    } else {
        (tr.no, "")
    };
    let (efficiency, leaf) = if proc.efficiency_mode {
        (tr.yes, " 🌿")
    } else if crate::system::efficiency_read_supported() {
        (tr.no, "")
    } else {
        (tr.info_efficiency_unknown, "")
    };
    let tenths =
        |value: f32| pooled_display(move |text| crate::numfmt::push_tenths(text, value, 0));
    let bytes = |bytes: u64| pooled_display(move |text| crate::system::push_bytes(text, bytes));

    // Values line up in one column after the widest label.
    let label_width = [
        tr.info_pid,
        tr.info_parent_pid,
        tr.info_name,
        tr.info_user,
        tr.info_status,
        tr.info_architecture,
        tr.info_base_priority,
        tr.info_priority_class,
        tr.info_elevated,
        tr.info_efficiency,
        tr.info_threads,
        tr.info_handles,
        tr.info_cpu_usage,
        tr.info_memory_usage,
        tr.info_virtual_memory,
        tr.info_resident_memory,
        tr.info_shared_memory,
        tr.info_cpu_time,
        tr.info_read_rate,
        tr.info_write_rate,
        tr.info_read_total,
        tr.info_write_total,
        tr.info_gpu_usage,
        tr.info_gpu_memory,
        tr.info_npu_usage,
        tr.info_npu_memory,
    ]
    .into_iter()
    .map(cells)
    .fold(15, usize::max);

    std::fmt::from_fn(move |f| {
        let mut first = true;
        let mut section = |title: &str, rows: &[(&str, &dyn std::fmt::Display)]| {
            if std::mem::take(&mut first) {
                write!(f, " {title}\n\n")?;
            } else {
                write!(f, "\n{}\n\n{title}\n\n", &RULE[..55 * "─".len()])?;
            }
            for (label, value) in rows {
                writeln!(f, "{} {value}", pad_cells(label, label_width))?;
            }
            Ok(())
        };
        section(
            tr.info_process,
            &[
                (tr.info_pid, &proc.pid),
                (tr.info_parent_pid, &proc.parent_pid),
                (tr.info_name, &proc.name),
                (tr.info_user, &proc.user),
                (
                    tr.info_status,
                    &format_args!("{} ({status_desc})", proc.status_char()),
                ),
                (tr.info_architecture, &architecture),
            ],
        )?;
        section(
            tr.info_scheduling,
            &[
                (tr.info_base_priority, &proc.priority),
                (
                    tr.info_priority_class,
                    &crate::app::WindowsPriorityClass::from_base_priority(proc.priority).name(tr),
                ),
                (tr.info_elevated, &format_args!("{elevated}{shield}")),
                (tr.info_efficiency, &format_args!("{efficiency}{leaf}")),
            ],
        )?;
        section(
            tr.info_resources,
            &[
                (tr.info_threads, &proc.thread_count),
                (tr.info_handles, &proc.handle_count),
                (
                    tr.info_cpu_usage,
                    &format_args!("{}%", tenths(proc.cpu_percent)),
                ),
                (
                    tr.info_memory_usage,
                    &format_args!("{}%", tenths(proc.mem_percent)),
                ),
                (tr.info_virtual_memory, &bytes(proc.virtual_mem)),
                (tr.info_resident_memory, &bytes(proc.resident_mem)),
                (tr.info_shared_memory, &bytes(proc.shared_mem)),
                (tr.info_cpu_time, &proc.format_cpu_time()),
            ],
        )?;
        section(
            tr.info_disk,
            &[
                (
                    tr.info_read_rate,
                    &format_args!("{}/s", bytes(proc.io_read_rate)),
                ),
                (
                    tr.info_write_rate,
                    &format_args!("{}/s", bytes(proc.io_write_rate)),
                ),
                (tr.info_read_total, &bytes(proc.io_read_bytes)),
                (tr.info_write_total, &bytes(proc.io_write_bytes)),
            ],
        )?;
        section(
            tr.info_accelerators,
            &[
                (
                    tr.info_gpu_usage,
                    &format_args!("{}%", tenths(proc.gpu_percent)),
                ),
                (tr.info_gpu_memory, &bytes(proc.gpu_memory)),
                (
                    tr.info_npu_usage,
                    &format_args!("{}%", tenths(proc.npu_percent)),
                ),
                (tr.info_npu_memory, &bytes(proc.npu_memory)),
            ],
        )?;
        section(tr.info_paths, &[])?;
        write!(
            f,
            "{}\n   {exe_path}\n\n{}",
            tr.info_executable, tr.info_hint
        )
    })
}

/// Draw process info dialog
pub fn draw_process_info(frame: &mut Frame, app: &mut App) {
    let theme = &app.theme;
    let DialogState::ProcessInfo { target, scroll } = &mut app.dialog else {
        return;
    };
    let area = centered_rect(70, 80, frame.area());

    // Use captured target to prevent race condition with list refresh
    let mut lines = TextLines::take();
    let wrap_width = area.width.saturating_sub(2) as usize;
    lines.wrapped(PLAIN, process_info_text(target, app.tr), wrap_width);

    render_scrollable_dialog(frame, area, &target.name, theme, lines, scroll);
    cache_dialog_geometry(app, area);
}

/// Draw error message
pub fn draw_error(frame: &mut Frame, app: &mut App) {
    app.sync_error_scroll();
    let Some((error, _)) = &app.last_error else {
        return;
    };
    let width = frame.area().width.min(60);
    let mut lines = TextLines::take();
    lines.wrapped(PLAIN, error, width.saturating_sub(2).max(1) as usize);
    let height = lines.len().saturating_add(3).min(u16::MAX as usize) as u16;
    let area = centered_rect_fixed(width, height, frame.area());
    let theme = &app.theme;
    let style = Style::default().fg(theme.failed_read).bg(theme.background);
    let inner = draw_box(frame, area, app.tr.title_error, style, style);
    let visible = if inner.height <= 1 {
        inner.height as usize
    } else {
        (inner.height - 1) as usize
    };
    app.error_visible_rows = visible;
    app.error_scroll = app
        .error_scroll
        .min(lines.len().saturating_sub(visible.max(1)));
    let content_area = Rect {
        height: visible as u16,
        ..inner
    };
    paint_lines(frame, content_area, style, &lines, app.error_scroll);
    lines.recycle();
    if inner.height > 0 {
        let (long, short) = (app.tr.error_hint, app.tr.error_hint_short);
        let hint = if usize::from(width) >= 50.max(cells(long) + 2) {
            long
        } else if usize::from(width) >= 24.max(cells(short) + 2) {
            short
        } else {
            "Esc"
        };
        let y = inner.y + inner.height - 1;
        let buf = frame.buffer_mut();
        buf.set_style(Rect::new(inner.x, y, inner.width, 1), style);
        buf.set_spans(inner.x, y, &[Span::raw(hint)], PLAIN, inner.width);
    }
    cache_dialog_geometry(app, area);
}

/// `s` cut to `max_len` cells: what is left of it, and the ellipsis if it was
/// cut.
fn truncate_str(s: &str, max_len: usize) -> (&str, &'static str) {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    if s.width() <= max_len {
        return (s, "");
    }
    if max_len == 0 {
        return ("", "");
    }
    let mut current_width = 0;
    for (index, c) in s.grapheme_indices(true) {
        let char_width = c.width();
        if current_width + char_width >= max_len {
            return (&s[..index], "\u{2026}");
        }
        current_width += char_width;
    }
    (s, "")
}

/// Draw user selection dialog
pub fn draw_user_select(frame: &mut Frame, app: &mut App) {
    let DialogState::UserSelect { index, users } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;
    let num_items = users.len() + 1; // +1 for "All users"

    let all = std::iter::once(app.tr.users_all);
    let mut items = TextLines::take();
    for (idx, user) in all.chain(users.iter().map(String::as_str)).enumerate() {
        items.line(item_style(idx == index, theme), format_args!(" {user}"));
    }
    let title = app.tr.title_users;
    let width = list_width(35, title, &items);
    let area = centered_rect_fixed(width, (num_items + 2).min(20) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 0);
}

/// Explain that environment inspection is unavailable.
pub fn draw_environment(frame: &mut Frame, app: &mut App) {
    let DialogState::Environment { identity, .. } = &app.dialog else {
        return;
    };
    let area = centered_rect(80, 80, frame.area());

    let tr = app.tr;
    let width = area.width.saturating_sub(2) as usize;
    let mut lines = TextLines::take();
    if let Some(proc) = app.process_by_identity(*identity) {
        lines.wrapped(
            PLAIN,
            format_args!("{} (PID: {})", proc.name, proc.pid),
            width,
        );
        lines.end();
        lines.wrapped(PLAIN, tr.environment_unavailable, width);
        lines.end();
        lines.wrapped(PLAIN, tr.environment_close, width);
    } else {
        lines.wrapped(PLAIN, tr.environment_unavailable, width);
        lines.end();
        lines.wrapped(PLAIN, tr.process_gone, width);
    }

    let DialogState::Environment { scroll, .. } = &mut app.dialog else {
        return;
    };
    render_scrollable_dialog(frame, area, tr.title_environment, &app.theme, lines, scroll);
    cache_dialog_geometry(app, area);
}

/// Draw the language picker
pub fn draw_language(frame: &mut Frame, app: &mut App) {
    let DialogState::Language { index, downloaded } = &app.dialog else {
        return;
    };
    let index = *index;

    let mut items = TextLines::take();
    for (row, (language, downloaded)) in LANGUAGES.iter().zip(downloaded).enumerate() {
        let style = item_style(row == index, &app.theme);
        let marker = if language == app.language { "●" } else { " " };
        items.push(style, format_args!(" {marker} {}", language.name));
        if language.english_name != language.name {
            items.push(style, format_args!(" - {}", language.english_name));
        }
        if !downloaded {
            items.push(style, format_args!(" {}", app.tr.language_download));
        }
        items.end();
    }
    let title = app.tr.title_language;
    let width = list_width(44, title, &items);
    let area = centered_rect_fixed(width, (items.len() + 2) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 0);
}

/// Draw color scheme selection dialog
pub fn draw_color_scheme(frame: &mut Frame, app: &mut App) {
    let DialogState::ColorScheme { index } = &app.dialog else {
        return;
    };
    let index = *index;
    let schemes = ColorScheme::all();

    let mut items = TextLines::take();
    for (idx, scheme) in schemes.iter().enumerate() {
        let indicator = if *scheme == app.config.color_scheme {
            " ●"
        } else {
            "  "
        };
        items.line(
            item_style(idx == index, &app.theme),
            format_args!("{indicator} {}", scheme.name(app.tr)),
        );
    }
    let title = app.tr.title_colors;
    let width = list_width(30, title, &items);
    let area = centered_rect_fixed(width, (schemes.len() + 2) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 0);
}

/// Draw GPU meter adapter selection dialog
pub fn draw_gpu_select(frame: &mut Frame, app: &mut App) {
    let DialogState::GpuSelect { index, names } = &app.dialog else {
        return;
    };
    let index = *index;

    // "Automatic" is index 0, then the adapters.
    let current = app.config.gpu_meter_adapter.as_deref();
    let auto = std::iter::once((current.is_none(), app.tr.gpu_auto_long));
    let adapters = names
        .iter()
        .map(|name| (current == Some(name.as_str()), name.as_str()));
    let mut items = TextLines::take();
    for (i, (is_current, name)) in auto.chain(adapters).enumerate() {
        let marker = if is_current { "●" } else { " " };
        items.line(
            item_style(i == index, &app.theme),
            format_args!("{marker} {name}"),
        );
    }
    let title = app.tr.title_gpu;
    let width = list_width(44, title, &items);
    let area = centered_rect_fixed(width, (names.len() + 3).min(16) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 0);
}

/// Draw wrapped executable path (arguments are not collected).
pub fn draw_command_wrap(frame: &mut Frame, app: &mut App) {
    let DialogState::CommandWrap { identity, .. } = &app.dialog else {
        return;
    };
    let area = centered_rect(80, 70, frame.area());

    let tr = app.tr;
    let mut lines = TextLines::take();
    if let Some(proc) = app.process_by_identity(*identity) {
        lines.line(PLAIN, fill(tr.path_process, &[&proc.name, &proc.pid]));
        lines.end();
        lines.line(PLAIN, tr.path_label);
        lines.end();
        // The historical command field contains only an executable path/name.
        let width = area.width.saturating_sub(4) as usize;
        lines.wrapped_line(PLAIN, "  ", &proc.command, width);
    } else {
        lines.line(PLAIN, tr.path_no_process);
    }

    let DialogState::CommandWrap { scroll, .. } = &mut app.dialog else {
        return;
    };
    render_scrollable_dialog(frame, area, tr.title_path, &app.theme, lines, scroll);
    cache_dialog_geometry(app, area);
}

/// Draw column configuration dialog
pub fn draw_column_config(frame: &mut Frame, app: &mut App) {
    let DialogState::ColumnConfig { index } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;
    let columns = SortColumn::all();

    let mut items = TextLines::take();
    for (idx, col) in columns.iter().enumerate() {
        let position = app.column_position_in_active_tab(col.name());
        let is_visible = app.is_column_visible_in_active_tab(col.name());
        let style = checkbox_style(idx == index, is_visible, theme);
        // Show position in visible order if visible
        match position {
            Some(position) => items.push(style, format_args!("{:>2}", position + 1)),
            None => items.push(style, "  "),
        }
        let checkbox = if is_visible { "[✓]" } else { "[ ]" };
        items.line(style, format_args!(" {checkbox} {}", col.label(app.tr)));
    }

    // Add help text at bottom (pinned as footer rows so it stays visible while
    // the column list scrolls on short terminals).
    items.end();
    items.line(Style::default().fg(theme.text_dim), app.tr.columns_hint);

    let title = app.tr.title_columns;
    let width = list_width(50, title, &items);
    let area = centered_rect_fixed(width, (columns.len() + 4) as u16, frame.area());
    render_list_dialog(frame, app, area, title, items, index, 0, 2);
}

/// Style of a list item with a checkbox.
fn checkbox_style(is_selected: bool, is_checked: bool, theme: &Theme) -> Style {
    if is_selected {
        selected_style(theme)
    } else if is_checked {
        Style::default()
            .fg(theme.meter_value_ok)
            .bg(theme.background)
    } else {
        Style::default().fg(theme.text_dim).bg(theme.background)
    }
}

/// Draw CPU affinity dialog
pub fn draw_affinity(frame: &mut Frame, app: &mut App) {
    let DialogState::Affinity {
        mask,
        selected,
        identity,
    } = &app.dialog
    else {
        return;
    };
    let mask = *mask;
    let selected = *selected;
    let identity = *identity;
    let cpu_count = app.system_metrics.cpu.core_usage.len();
    let height = (cpu_count + 4).min(20) as u16;

    let theme = &app.theme;

    // Rows 0 and 1 (process name + blank) are pinned header rows; the CPU rows
    // that follow are the selectable region, so the navigable `selected` (a CPU
    // index) maps to item index `selected + 2`.
    let mut items = TextLines::take();
    let heading = Style::default().fg(theme.meter_label).bg(theme.background);
    // Display the captured target, matching the process apply_affinity() acts on.
    match app.process_by_identity(identity) {
        Some(p) => items.line(heading, format_args!("{} (PID: {})", p.name, p.pid)),
        None => items.line(heading, app.tr.unknown),
    }
    items.end();

    for cpu_idx in 0..cpu_count {
        let is_set = cpu_idx < 64 && (mask & (1u64 << cpu_idx)) != 0;
        let checkbox = if is_set { "[✓]" } else { "[ ]" };
        items.line(
            checkbox_style(cpu_idx == selected, is_set, theme),
            format_args!("{checkbox} {} {cpu_idx}", app.tr.meter_cpu),
        );
    }

    let title = app.tr.title_affinity;
    let width = list_width(35, title, &items);
    let area = centered_rect_fixed(width, height, frame.area());
    render_list_dialog(frame, app, area, title, items, selected + 2, 2, 0);
}

#[cfg(test)]
mod tests {
    #[test]
    fn input_and_dialog_truncation_keep_whole_graphemes() {
        let text = "x👍🏽A";
        assert_eq!(super::input_window(text, text.len(), 3), ("👍🏽A", 3));
        assert_eq!(super::input_window("👍🏽", "👍🏽".len(), 1), ("", 0));
        assert_eq!(super::truncate_str("👍🏽AB", 3), ("👍🏽", "…"));
    }
}
