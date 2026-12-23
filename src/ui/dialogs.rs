use crate::terminal::{
    Block, Borders, Clear, Frame, Line, List, ListItem, Modifier, Paragraph, Rect, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Span, Style,
};

use crate::app::{App, DialogState, SetupEntry, SetupItem, SortColumn};
use crate::i18n::{LANGUAGES, Strings, fill};
use crate::system::format_bytes;
use crate::ui::colors::ColorScheme;
use crate::ui::{centered_rect, centered_rect_fixed, pad_cells};
use std::borrow::Cow;

use crate::ui::colors::Theme;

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

/// Word-wrap one logical line to `width` columns, preserving its leading
/// indentation and hard-splitting words longer than the available width
/// (e.g. long unbroken paths).
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    if width == 0 || text.width() <= width {
        return vec![text.to_string()];
    }

    let indent: String = text.chars().take_while(|c| *c == ' ').collect();
    let indent_width = indent.width();
    let avail = width.saturating_sub(indent_width).max(1);

    let mut lines = Vec::new();
    let mut current = String::new();
    let mut current_width = 0usize;

    let rest = &text[indent.len()..];
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut token_is_space = None;
    for ch in rest.chars() {
        let is_space = ch.is_whitespace();
        if token_is_space.is_some_and(|was_space| was_space != is_space) {
            tokens.push((token_is_space.unwrap(), std::mem::take(&mut token)));
        }
        token_is_space = Some(is_space);
        token.push(ch);
    }
    if let Some(is_space) = token_is_space {
        tokens.push((is_space, token));
    }

    for (_is_space, word) in tokens {
        let word_width = word.width();
        if current_width > 0 && current_width + word_width > avail {
            lines.push(format!("{indent}{current}"));
            current.clear();
            current_width = 0;
        }
        if current_width + word_width <= avail {
            current.push_str(&word);
            current_width += word_width;
        } else {
            for c in word.graphemes(true) {
                let char_width = c.width();
                if current_width > 0 && current_width + char_width > avail {
                    lines.push(format!("{indent}{current}"));
                    current.clear();
                    current_width = 0;
                }
                current.push_str(c);
                current_width += char_width;
            }
        }
    }
    if !current.is_empty() {
        lines.push(format!("{indent}{current}"));
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// `text` as drawable lines of at most `width` cells: itself if it fits.
fn wrap_lines(text: &str, width: usize) -> impl Iterator<Item = Line<'_>> {
    let fits = width == 0 || unicode_width::UnicodeWidthStr::width(text) <= width;
    let wrapped = if fits {
        Vec::new()
    } else {
        wrap_text(text, width)
    };
    fits.then(|| Line::from(text))
        .into_iter()
        .chain(wrapped.into_iter().map(Line::from))
}

/// Render a scrollable line-based dialog. Clamps `*scroll` so content can't
/// be scrolled past its end — total/visible line counts are only known here
/// at render time, and a draw runs between every two input events, so input
/// handlers leave offsets unbounded (e.g. End sets usize::MAX).
fn render_scrollable_dialog(
    frame: &mut Frame,
    area: Rect,
    block: Block,
    style: Style,
    lines: Vec<Line>,
    scroll: &mut usize,
) {
    let total_lines = lines.len();
    let visible_lines = area.height.saturating_sub(2) as usize; // Account for border
    *scroll = (*scroll).min(total_lines.saturating_sub(visible_lines));

    let visible = lines.into_iter().skip(*scroll).take(visible_lines);
    render_scrolled_lines(frame, area, block, style, visible, total_lines, *scroll);
}

/// Render the `visible` lines of a text dialog, which start at line `scroll`
/// of `total_lines`.
fn render_scrolled_lines<'a>(
    frame: &mut Frame,
    area: Rect,
    block: Block,
    style: Style,
    visible: impl Iterator<Item = Line<'a>>,
    total_lines: usize,
    scroll: usize,
) {
    let visible_lines = area.height.saturating_sub(2) as usize; // Account for border
    let items: Vec<ListItem> = visible.map(ListItem::new).collect();
    let list = List::new(items).block(block).style(style);

    frame.render_widget(Clear, area);
    frame.render_widget(list, area);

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
            .style(Style::default().fg(style.fg.unwrap_or(crate::terminal::Color::Reset)));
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
/// `header_rows` leading items pinned to the top, a scrollable middle region
/// that auto-scrolls to keep `selected` visible, and `footer_rows` trailing
/// items pinned to the bottom. A scrollbar is drawn beside the middle region
/// only when it overflows. `selected` is an index into `items` within the
/// scrollable range (`header_rows ..= items.len()-footer_rows-1`). The drawn
/// geometry (area, inner rect, scroll offset, header rows) is cached on `app`
/// so the mouse handler can map a click back to the item under it.
#[allow(clippy::too_many_arguments)]
fn render_list_dialog(
    frame: &mut Frame,
    app: &mut App,
    area: Rect,
    block: Block,
    style: Style,
    items: Vec<ListItem>,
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

    // Collect the visible items in order: header, scrolled middle, footer.
    // Apply `selected_row_style` at the ListItem level so selection highlights
    // span the full dialog inner width.
    let visible: Vec<ListItem> = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let keep =
                i < header_rows || i >= footer_start || (i >= scroll_start && i < scroll_end);
            if !keep {
                return None;
            }
            if i == selected && i >= header_rows && i < footer_start {
                Some(item.style(selected_row_style))
            } else {
                Some(item)
            }
        })
        .collect();

    let list = List::new(visible).block(block).style(style);
    frame.render_widget(Clear, area);
    frame.render_widget(list, area);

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

/// The help screen's lines numbered `wanted`, and how many it has in all.
fn help_lines(tr: &'static Strings, wanted: std::ops::Range<usize>) -> (Vec<Line<'static>>, usize) {
    use unicode_width::UnicodeWidthStr;

    const RULE: &str = "  ─────────────────────────────────────────────────────────────";
    /// Keys are padded to this many cells.
    const KEYS: usize = 19;
    const BLANKS: &str = "                   ";
    const _: () = assert!(BLANKS.len() == KEYS);

    let mut lines = Vec::with_capacity(wanted.len());
    let mut total = 0;
    let mut line = |parts: &[&'static str]| {
        if wanted.contains(&total) {
            lines.push(Line::from(
                parts
                    .iter()
                    .map(|part| Span::raw(*part))
                    .collect::<Vec<_>>(),
            ));
        }
        total += 1;
    };
    line(&[]);
    line(&["  ", tr.help_intro]);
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
                let gap = KEYS.saturating_sub(keys.width()).max(2);
                line(&["    ", keys, &BLANKS[..gap], text]);
            }
            Help::Note(text) => {
                for (index, text) in text.lines().enumerate() {
                    let indent = if index == 0 { "    " } else { "          " };
                    line(&[indent, text]);
                }
            }
        }
    }
    line(&[]);
    line(&["  ", tr.help_scroll]);
    line(&["  ", tr.help_close]);
    line(&[]);
    (lines, total)
}

/// Width that fits `lines` inside a bordered dialog, but at least `min`
/// (`centered_rect_fixed` caps it to the screen).
fn dialog_width(min: u16, lines: &[Line]) -> u16 {
    let widest = lines.iter().map(Line::width).max().unwrap_or(0);
    min.max(u16::try_from(widest + 2).unwrap_or(u16::MAX))
}

/// A dialog title with its surrounding spaces.
fn title(text: &str) -> Line<'_> {
    Line::from(vec![Span::raw(" "), Span::raw(text), Span::raw(" ")])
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
    let theme = app.theme.clone();

    let visible_lines = usize::from(area.height.saturating_sub(2));
    let (_, total_lines) = help_lines(app.tr, 0..0);
    *scroll = (*scroll).min(total_lines.saturating_sub(visible_lines));
    let (lines, _) = help_lines(app.tr, *scroll..*scroll + visible_lines);
    let block = Block::default()
        .title(title(app.tr.title_help))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    render_scrolled_lines(
        frame,
        area,
        block,
        Style::default().fg(theme.text).bg(theme.background),
        lines.into_iter(),
        total_lines,
        *scroll,
    );
    cache_dialog_geometry(app, area);
}

/// Draw search dialog
pub fn draw_search(frame: &mut Frame, app: &mut App) {
    let (buffer, cursor) = match app.dialog.input_buffer() {
        Some((b, c)) => (b.to_string(), c),
        None => return,
    };
    let area = centered_rect_fixed(50, 3, frame.area());
    let theme = app.theme.clone();
    let max_input_width = area.width.saturating_sub(4) as usize;
    let (visible_buffer, cursor_width) = input_window(&buffer, cursor, max_input_width);

    let input = Paragraph::new(format!("/{}", visible_buffer))
        .block(
            Block::default()
                .title(title(app.tr.title_search))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border)),
        )
        .style(Style::default().fg(theme.text).bg(theme.background));

    frame.render_widget(Clear, area);
    frame.render_widget(input, area);

    if area.width >= 4 && area.height >= 3 {
        let max_x = area.right().saturating_sub(2);
        let cursor_x = (area.x + 2 + cursor_width as u16).min(max_x);
        frame.set_cursor_position((cursor_x, area.y + 1));
    }
    cache_dialog_geometry(app, area);
}

/// Draw filter dialog
pub fn draw_filter(frame: &mut Frame, app: &mut App) {
    let (buffer, cursor) = match app.dialog.input_buffer() {
        Some((b, c)) => (b.to_string(), c),
        None => return,
    };
    let area = centered_rect_fixed(50, 3, frame.area());
    let theme = &app.theme;
    let label = format!("{} ", app.tr.label_filter);
    // Border, label, input, border, and a cell for the cursor at the end.
    let label_width = unicode_width::UnicodeWidthStr::width(label.as_str()).min(40) as u16;
    let max_input_width = area.width.saturating_sub(label_width + 3) as usize;
    let (visible_buffer, cursor_width) = input_window(&buffer, cursor, max_input_width);

    let input = Paragraph::new(format!("{label}{visible_buffer}"))
        .block(
            Block::default()
                .title(title(app.tr.title_filter))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.border)),
        )
        .style(Style::default().fg(theme.text).bg(theme.background));

    frame.render_widget(Clear, area);
    frame.render_widget(input, area);

    if area.width >= label_width + 3 && area.height >= 3 {
        let max_x = area.right().saturating_sub(2);
        let cursor_x = (area.x + 1 + label_width + cursor_width as u16).min(max_x);
        frame.set_cursor_position((cursor_x, area.y + 1));
    }
    cache_dialog_geometry(app, area);
}

fn input_window(buffer: &str, cursor: usize, width: usize) -> (String, usize) {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    if width == 0 {
        return (String::new(), 0);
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
    let mut visible = String::new();
    let mut used_width = 0;
    for cluster in buffer[start..].graphemes(true) {
        let cluster_width = cluster.width();
        if used_width + cluster_width > width {
            break;
        }
        visible.push_str(cluster);
        used_width += cluster_width;
    }
    (visible, buffer[start..cursor].width())
}

/// Draw sort selection dialog
pub fn draw_sort_select(frame: &mut Frame, app: &mut App) {
    let DialogState::SortSelect { index } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;
    let columns = SortColumn::all();
    let area = centered_rect_fixed(30, (columns.len() + 2) as u16, frame.area());

    let items: Vec<ListItem> = columns
        .iter()
        .enumerate()
        .map(|(idx, col)| {
            let indicator = if *col == app.sort_column {
                if app.sort_ascending { " ▲" } else { " ▼" }
            } else {
                ""
            };

            ListItem::new(Line::from(vec![Span::styled(
                format!(" {}{indicator}", pad_cells(col.label(app.tr), 12)),
                item_style(idx == index, theme),
            )]))
        })
        .collect();

    let block = Block::default()
        .title(title(app.tr.title_sort))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 0);
}

/// The kill dialog's action line. The keys are the same in every language.
fn kill_hint(tr: &'static Strings, theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled("[Y/Enter]", Style::default().fg(theme.meter_value_ok)),
        Span::raw(" "),
        Span::raw(tr.action_kill),
        Span::raw("  "),
        Span::styled("[S]", Style::default().fg(theme.meter_value_warn)),
        Span::raw(" "),
        Span::raw(tr.action_suspend),
        Span::raw("  "),
        Span::styled("[R]", Style::default().fg(theme.meter_label)),
        Span::raw(" "),
        Span::raw(tr.action_resume),
        Span::raw("  "),
        Span::styled("[N/Esc]", Style::default().fg(theme.failed_read)),
        Span::raw(" "),
        Span::raw(tr.action_cancel),
    ])
}

/// Wide enough that no question or action is cut off, whatever the language.
fn kill_dialog_width(tr: &Strings, hint: &Line) -> u16 {
    let widest = cells(tr.kill_ask_one)
        .max(cells(fill(tr.kill_ask_many, &[&9999])))
        .max(hint.width());
    (widest as u16 + 2).max(59)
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
    let hint = kill_hint(tr, theme);
    let kill_width = kill_dialog_width(tr, &hint);

    // Build content lines
    let mut lines: Vec<Line> = Vec::new();

    if tagged_count > 0 {
        // Multiple processes - show list
        lines.push(Line::from(Span::styled(
            fill(tr.kill_ask_many, &[&tagged_count]).to_string(),
            Style::default()
                .fg(theme.failed_read)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));

        // List tagged processes (show up to 8)
        for (shown, target) in request.targets().iter().enumerate() {
            if shown >= 8 {
                lines.push(Line::from(Span::styled(
                    format!("  {}", fill(tr.kill_more, &[&(tagged_count - 8)])),
                    Style::default().fg(theme.text_dim),
                )));
                break;
            }
            let proc_name = &target.name;
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {} ", target.identity.pid),
                    Style::default().fg(theme.meter_value_warn),
                ),
                Span::styled(proc_name, Style::default().fg(theme.text)),
            ]));
        }
    } else {
        let Some(target) = request.targets().first() else {
            return;
        };
        let (pid, name, command) = (target.identity.pid, &target.name, &target.command);
        lines.push(Line::from(Span::styled(
            tr.kill_ask_one,
            Style::default()
                .fg(theme.failed_read)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));

        let labels = [tr.kill_pid, tr.kill_name, tr.kill_command];
        let label_width = labels.map(cells).into_iter().max().unwrap_or(0) + 1;
        let label = |index: usize| {
            Span::styled(
                pad_cells(labels[index], label_width).to_string(),
                Style::default().fg(theme.text_dim),
            )
        };
        lines.push(Line::from(vec![
            label(0),
            Span::styled(
                format!("{}", pid),
                Style::default().fg(theme.meter_value_warn),
            ),
        ]));
        lines.push(Line::from(vec![
            label(1),
            Span::styled(name.as_str(), Style::default().fg(theme.text)),
        ]));
        let area_width = kill_width.min(frame.area().width);
        let cmd_max = (area_width.saturating_sub(10) as usize).max(12);
        lines.push(Line::from(vec![
            label(2),
            Span::styled(
                truncate_str(command, cmd_max),
                Style::default().fg(theme.text_dim),
            ),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(hint);

    let area = centered_rect_fixed(kill_width, height, frame.area());
    let dialog = Paragraph::new(lines)
        .block(
            Block::default()
                .title(title(tr.title_kill))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.failed_read))
                .style(Style::default().bg(theme.background)),
        )
        .style(Style::default().fg(theme.text).bg(theme.background));

    frame.render_widget(Clear, area);
    frame.render_widget(dialog, area);
    cache_dialog_geometry(app, area);
}

/// Draw reset settings confirmation dialog
pub fn draw_confirm_reset(frame: &mut Frame, app: &mut App) {
    let theme = &app.theme;
    let tr = app.tr;

    let lines = vec![
        Line::from(Span::styled(
            tr.reset_ask,
            Style::default()
                .fg(theme.failed_read)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(
            tr.reset_note,
            Style::default().fg(theme.text_dim),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("[Y/Enter]", Style::default().fg(theme.meter_value_ok)),
            Span::raw(" "),
            Span::raw(tr.action_reset),
            Span::raw("  "),
            Span::styled("[N/Esc]", Style::default().fg(theme.failed_read)),
            Span::raw(" "),
            Span::raw(tr.action_cancel),
        ]),
    ];
    let area = centered_rect_fixed(dialog_width(52, &lines), 8, frame.area());

    let dialog = Paragraph::new(lines)
        .block(
            Block::default()
                .title(title(tr.title_reset))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme.failed_read))
                .style(Style::default().bg(theme.background)),
        )
        .style(Style::default().fg(theme.text).bg(theme.background));

    frame.render_widget(Clear, area);
    frame.render_widget(dialog, area);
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
    let dialog_title = format!(" {} ", fill(tr.title_priority, &[&pid, name]));
    let classes = WindowsPriorityClass::all();

    // Read efficiency state from the captured pid (not the live selection): a
    // background re-sort can move a different process under the cursor while the
    // dialog is open, which would otherwise display a mismatched flag.
    let efficiency_mode = app
        .process_by_identity(identity)
        .map(|p| p.efficiency_mode)
        .unwrap_or(false);

    let theme = app.theme.clone();

    // Build list of priority classes with base priority values
    let name_width = classes
        .iter()
        .map(|class| unicode_width::UnicodeWidthStr::width(class.name(tr)))
        .fold(14, usize::max);
    let mut items: Vec<ListItem> = classes
        .iter()
        .enumerate()
        .map(|(idx, class)| {
            let indicator = if idx == class_index { "▶ " } else { "  " };
            let style = if idx == class_index {
                selected_style(&theme)
            } else {
                normal_style(&theme)
            };
            ListItem::new(Line::from(Span::styled(
                format!(
                    "{}{} {}",
                    indicator,
                    pad_cells(class.name(tr), name_width),
                    fill(
                        tr.priority_base,
                        &[&format_args!("{:>2}", class.base_priority())]
                    )
                ),
                style,
            )))
        })
        .collect();

    // Add separator, efficiency mode option, and key hint as pinned footer
    // rows (not selectable, so they stay out of the scroll range and remain
    // visible even when the class list scrolls on short terminals).
    items.push(ListItem::new(Line::from("")));
    let label = Style::default().fg(theme.label);
    let mut efficiency = vec![
        Span::styled("  ", label),
        Span::styled(tr.priority_efficiency, label),
        Span::styled(" ", label),
    ];
    if efficiency_mode {
        let on = Style::default().fg(theme.meter_value_ok);
        efficiency.push(Span::styled(tr.priority_efficiency_on, on));
        efficiency.push(Span::styled(" 🌿", on));
    } else {
        efficiency.push(Span::styled(
            if crate::system::efficiency_read_supported() {
                tr.priority_efficiency_off
            } else {
                tr.priority_efficiency_unknown
            },
            Style::default().fg(theme.text_dim),
        ));
    }
    let efficiency_line = Line::from(efficiency);
    let hint_line = Line::from(Span::styled(
        tr.priority_hint,
        Style::default().fg(theme.text_dim),
    ));
    let footer = [efficiency_line, hint_line];
    let area = centered_rect_fixed(
        dialog_width(55, &footer),
        (classes.len() + 8) as u16,
        frame.area(),
    );
    items.extend(footer.map(ListItem::new));

    let block = Block::default()
        .title(dialog_title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, class_index, 0, 3);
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
        .map(|item| unicode_width::UnicodeWidthStr::width(item.label(tr)))
        .fold(28, usize::max);

    // Entries come from SetupEntry::ALL — headers and items in display order.
    let items: Vec<ListItem> = SetupEntry::ALL
        .iter()
        .enumerate()
        .map(|(idx, entry)| match entry {
            SetupEntry::Section(section) => {
                let title = section.title(tr);
                let title_width = unicode_width::UnicodeWidthStr::width(title);
                let rule_len = 42usize.saturating_sub(title_width + 4);
                let heading = Style::default()
                    .fg(theme.meter_label)
                    .add_modifier(Modifier::BOLD);
                ListItem::new(Line::from(vec![
                    Span::styled("── ", heading),
                    Span::styled(title, heading),
                    Span::styled(" ", heading),
                    Span::styled(
                        &RULE[..rule_len * "─".len()],
                        Style::default().fg(theme.border),
                    ),
                ]))
            }
            SetupEntry::Item(item) => ListItem::new(Line::from(vec![
                Span::styled(
                    format!("   {} ", pad_cells(item.label(tr), label_width)),
                    item_style(idx == selected, theme),
                ),
                Span::styled(
                    setup_item_value(*item, app),
                    Style::default().fg(theme.meter_value_ok),
                ),
            ])),
        })
        .collect();

    let block = Block::default()
        .title(title(tr.title_setup))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, selected, 0, 0);
}

/// The displayed value for a Setup row, read from live app/config state.
fn setup_item_value(item: SetupItem, app: &App) -> Cow<'static, str> {
    let tr = app.tr;
    match item {
        SetupItem::RefreshRate => format!("{} ms", app.config.refresh_rate_ms).into(),
        SetupItem::AutoUpdate => yes_no(app.config.auto_update, tr).into(),
        SetupItem::MouseEnabled => yes_no(app.config.mouse_enabled, tr).into(),
        SetupItem::CpuMeterMode => meter_mode_name(app.config.cpu_meter_mode, tr).into(),
        SetupItem::MemoryMeterMode => meter_mode_name(app.config.memory_meter_mode, tr).into(),
        SetupItem::GpuMeterMode => meter_mode_name(app.config.gpu_meter_mode, tr).into(),
        SetupItem::NpuMeterMode => meter_mode_name(app.config.npu_meter_mode, tr).into(),
        SetupItem::ShowKernelThreads => yes_no(app.config.show_kernel_threads, tr).into(),
        SetupItem::ShowUserThreads => yes_no(app.config.show_user_threads, tr).into(),
        SetupItem::ShowProgramPath => yes_no(app.config.show_program_path, tr).into(),
        SetupItem::HighlightBasename => yes_no(app.config.highlight_basename, tr).into(),
        SetupItem::HighlightNewProcesses => yes_no(app.config.highlight_new_processes, tr).into(),
        SetupItem::HighlightLargeNumbers => yes_no(app.config.highlight_large_numbers, tr).into(),
        SetupItem::IrixMode => yes_no(app.config.irix_mode, tr).into(),
        SetupItem::CountCpusFromOne => yes_no(app.config.count_cpus_from_one, tr).into(),
        SetupItem::TreeView => yes_no(app.tree_view, tr).into(),
        SetupItem::ConfirmKill => yes_no(app.config.confirm_kill, tr).into(),
        SetupItem::Language => app.language.name.into(),
        SetupItem::ColorScheme => app.config.color_scheme.name(tr).into(),
        SetupItem::ConfigureColumns => "→".into(),
        SetupItem::GpuMeterAdapter => match &app.config.gpu_meter_adapter {
            Some(name) => name.clone().into(),
            None => tr.gpu_auto.into(),
        },
        SetupItem::ResetAllSettings => "⚠".into(),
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
fn process_info_text(proc: &crate::system::ProcessInfo, tr: &Strings) -> String {
    use std::fmt::Write as _;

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
    let tenths = |value: f32| crate::numfmt::tenths_str(value, 0);

    let mut out = String::with_capacity(2048);
    let mut section = |title: &str, rows: &[(&str, &dyn std::fmt::Display)]| {
        if out.is_empty() {
            let _ = write!(out, " {title}\n\n");
        } else {
            let _ = write!(out, "\n{}\n\n{title}\n\n", &RULE[..55 * "─".len()]);
        }
        for (label, value) in rows {
            let _ = writeln!(out, "{} {value}", pad_cells(label, 15));
        }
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
    );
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
    );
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
            (tr.info_virtual_memory, &format_bytes(proc.virtual_mem)),
            (tr.info_resident_memory, &format_bytes(proc.resident_mem)),
            (tr.info_shared_memory, &format_bytes(proc.shared_mem)),
            (tr.info_cpu_time, &proc.format_cpu_time()),
        ],
    );
    section(
        tr.info_disk,
        &[
            (
                tr.info_read_rate,
                &format_args!("{}/s", format_bytes(proc.io_read_rate)),
            ),
            (
                tr.info_write_rate,
                &format_args!("{}/s", format_bytes(proc.io_write_rate)),
            ),
            (tr.info_read_total, &format_bytes(proc.io_read_bytes)),
            (tr.info_write_total, &format_bytes(proc.io_write_bytes)),
        ],
    );
    section(
        tr.info_accelerators,
        &[
            (
                tr.info_gpu_usage,
                &format_args!("{}%", tenths(proc.gpu_percent)),
            ),
            (tr.info_gpu_memory, &format_bytes(proc.gpu_memory)),
            (
                tr.info_npu_usage,
                &format_args!("{}%", tenths(proc.npu_percent)),
            ),
            (tr.info_npu_memory, &format_bytes(proc.npu_memory)),
        ],
    );
    section(tr.info_paths, &[]);
    let _ = write!(
        out,
        "{}\n   {exe_path}\n\n{}",
        tr.info_executable, tr.info_hint
    );
    out
}

/// Draw process info dialog
pub fn draw_process_info(frame: &mut Frame, app: &mut App) {
    let theme = &app.theme;
    let DialogState::ProcessInfo { target, scroll } = &mut app.dialog else {
        return;
    };
    let area = centered_rect(70, 80, frame.area());

    // Use captured target to prevent race condition with list refresh
    let content = process_info_text(target, app.tr);

    let wrap_width = area.width.saturating_sub(2) as usize;
    let lines: Vec<Line> = content
        .lines()
        .flat_map(|line| wrap_lines(line, wrap_width))
        .collect();

    let block = Block::default()
        .title(format!(" {} ", target.name))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    render_scrollable_dialog(
        frame,
        area,
        block,
        Style::default().fg(theme.text).bg(theme.background),
        lines,
        scroll,
    );
    cache_dialog_geometry(app, area);
}

/// Draw error message
pub fn draw_error(frame: &mut Frame, app: &mut App, error: &str) {
    app.sync_error_scroll();
    let width = frame.area().width.min(60);
    let lines: Vec<Line> = error
        .lines()
        .flat_map(|line| wrap_lines(line, width.saturating_sub(2).max(1) as usize))
        .collect();
    let height = lines.len().saturating_add(3).min(u16::MAX as usize) as u16;
    let area = centered_rect_fixed(width, height, frame.area());
    let theme = &app.theme;
    let style = Style::default().fg(theme.failed_read).bg(theme.background);
    let block = Block::default()
        .title(title(app.tr.title_error))
        .borders(Borders::ALL)
        .border_style(style)
        .style(style);
    let inner = block.inner(area);
    let visible = if inner.height <= 1 {
        inner.height as usize
    } else {
        (inner.height - 1) as usize
    };
    app.error_visible_rows = visible;
    app.error_scroll = app
        .error_scroll
        .min(lines.len().saturating_sub(visible.max(1)));
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    let content_area = Rect {
        height: visible as u16,
        ..inner
    };
    frame.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .skip(app.error_scroll)
                .take(visible)
                .collect::<Vec<_>>(),
        )
        .style(style),
        content_area,
    );
    if inner.height > 0 {
        use unicode_width::UnicodeWidthStr;
        let (long, short) = (app.tr.error_hint, app.tr.error_hint_short);
        let hint = if usize::from(width) >= 50.max(long.width() + 2) {
            long
        } else if usize::from(width) >= 24.max(short.width() + 2) {
            short
        } else {
            "Esc"
        };
        frame.render_widget(
            Paragraph::new(hint).style(style),
            Rect {
                y: inner.y + inner.height - 1,
                height: 1,
                ..inner
            },
        );
    }
    cache_dialog_geometry(app, area);
}

fn truncate_str(s: &str, max_len: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    if s.width() <= max_len {
        s.to_string()
    } else if max_len == 0 {
        String::new()
    } else {
        let mut result = String::with_capacity(max_len + 3);
        let mut current_width = 0;
        for c in s.graphemes(true) {
            let char_width = c.width();
            if current_width + char_width >= max_len {
                result.push('\u{2026}'); // ellipsis
                break;
            }
            result.push_str(c);
            current_width += char_width;
        }
        result
    }
}

/// Draw user selection dialog
pub fn draw_user_select(frame: &mut Frame, app: &mut App) {
    let DialogState::UserSelect { index, users } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;
    let num_items = users.len() + 1; // +1 for "All users"
    let area = centered_rect_fixed(35, (num_items + 2).min(20) as u16, frame.area());

    let mut items: Vec<ListItem> = Vec::with_capacity(num_items);

    // "All users" option
    items.push(ListItem::new(Line::from(Span::styled(
        format!(" {}", app.tr.users_all),
        item_style(index == 0, theme),
    ))));

    // Individual users
    for (idx, user) in users.iter().enumerate() {
        items.push(ListItem::new(Line::from(Span::styled(
            format!(" {}", user),
            item_style(idx + 1 == index, theme),
        ))));
    }

    let block = Block::default()
        .title(title(app.tr.title_users))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 0);
}

/// Explain that environment inspection is unavailable.
pub fn draw_environment(frame: &mut Frame, app: &mut App) {
    let DialogState::Environment { identity, .. } = &app.dialog else {
        return;
    };
    let identity = *identity;
    let area = centered_rect(80, 80, frame.area());
    let theme = app.theme.clone();

    let tr = app.tr;
    let content = app
        .process_by_identity(identity)
        .map(|proc| {
            format!(
                "{} (PID: {})\n\n{}\n\n{}",
                proc.name, proc.pid, tr.environment_unavailable, tr.environment_close
            )
        })
        .unwrap_or_else(|| format!("{}\n\n{}", tr.environment_unavailable, tr.process_gone));

    let wrap_width = area.width.saturating_sub(2) as usize;
    let lines: Vec<Line> = content
        .lines()
        .flat_map(|line| wrap_lines(line, wrap_width))
        .collect();

    let DialogState::Environment { scroll, .. } = &mut app.dialog else {
        return;
    };
    let block = Block::default()
        .title(title(tr.title_environment))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    render_scrollable_dialog(
        frame,
        area,
        block,
        Style::default().fg(theme.text).bg(theme.background),
        lines,
        scroll,
    );
    cache_dialog_geometry(app, area);
}

/// Draw the language picker
pub fn draw_language(frame: &mut Frame, app: &mut App) {
    let DialogState::Language { index, downloaded } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;

    let lines: Vec<Line> = LANGUAGES
        .iter()
        .zip(downloaded)
        .enumerate()
        .map(|(row, (language, downloaded))| {
            let marker = if language == app.language { "●" } else { " " };
            let style = item_style(row == index, theme);
            let mut parts = vec![" ", marker, " ", language.name];
            if language.english_name != language.name {
                parts.extend([" - ", language.english_name]);
            }
            if !downloaded {
                parts.extend([" ", app.tr.language_download]);
            }
            Line::from(
                parts
                    .into_iter()
                    .map(|part| Span::styled(part, style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let area = centered_rect_fixed(
        dialog_width(44, &lines),
        (lines.len() + 2) as u16,
        frame.area(),
    );
    let items = lines.into_iter().map(ListItem::new).collect();

    let block = Block::default()
        .title(title(app.tr.title_language))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));
    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 0);
}

/// Draw color scheme selection dialog
pub fn draw_color_scheme(frame: &mut Frame, app: &mut App) {
    let DialogState::ColorScheme { index } = &app.dialog else {
        return;
    };
    let index = *index;
    let theme = &app.theme;
    let schemes = ColorScheme::all();
    let area = centered_rect_fixed(30, (schemes.len() + 2) as u16, frame.area());

    let items: Vec<ListItem> = schemes
        .iter()
        .enumerate()
        .map(|(idx, scheme)| {
            let indicator = if *scheme == app.config.color_scheme {
                " ●"
            } else {
                "  "
            };
            ListItem::new(Line::from(vec![Span::styled(
                format!("{} {}", indicator, scheme.name(app.tr)),
                item_style(idx == index, theme),
            )]))
        })
        .collect();

    let block = Block::default()
        .title(title(app.tr.title_colors))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 0);
}

/// Draw GPU meter adapter selection dialog
pub fn draw_gpu_select(frame: &mut Frame, app: &mut App) {
    let DialogState::GpuSelect { index, names } = &app.dialog else {
        return;
    };
    let index = *index;
    let names = names.clone();
    let theme = &app.theme;
    let num = names.len() + 1;
    let area = centered_rect_fixed(44, (num + 2).min(16) as u16, frame.area());

    let current = app.config.gpu_meter_adapter.as_deref();
    let mut items: Vec<ListItem> = Vec::with_capacity(num);
    items.push(ListItem::new(Line::from(Span::styled(
        format!(
            "{} {}",
            if current.is_none() { "●" } else { " " },
            app.tr.gpu_auto_long
        ),
        item_style(index == 0, theme),
    ))));
    for (i, name) in names.iter().enumerate() {
        let marker = if current == Some(name.as_str()) {
            "●"
        } else {
            " "
        };
        items.push(ListItem::new(Line::from(Span::styled(
            format!("{} {}", marker, name),
            item_style(i + 1 == index, theme),
        ))));
    }

    let block = Block::default()
        .title(title(app.tr.title_gpu))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));
    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 0);
}

/// Draw wrapped executable path (arguments are not collected).
pub fn draw_command_wrap(frame: &mut Frame, app: &mut App) {
    let DialogState::CommandWrap { identity, .. } = &app.dialog else {
        return;
    };
    let identity = *identity;
    let area = centered_rect(80, 70, frame.area());
    let theme = app.theme.clone();

    let tr = app.tr;
    let text_lines = if let Some(proc) = app.process_by_identity(identity) {
        let mut lines = vec![
            fill(tr.path_process, &[&proc.name, &proc.pid]).to_string(),
            String::new(),
            tr.path_label.to_string(),
            String::new(),
        ];

        // The historical command field contains only an executable path/name.
        let max_width = area.width.saturating_sub(4) as usize;
        for segment in wrap_text(&proc.command, max_width) {
            lines.push(format!("  {}", segment));
        }

        lines
    } else {
        vec![tr.path_no_process.to_string()]
    };

    let lines: Vec<Line> = text_lines.into_iter().map(Line::from).collect();

    let DialogState::CommandWrap { scroll, .. } = &mut app.dialog else {
        return;
    };
    let block = Block::default()
        .title(title(tr.title_path))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    render_scrollable_dialog(
        frame,
        area,
        block,
        Style::default().fg(theme.text).bg(theme.background),
        lines,
        scroll,
    );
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
    let area = centered_rect_fixed(50, (columns.len() + 4) as u16, frame.area());

    let mut items: Vec<ListItem> = columns
        .iter()
        .enumerate()
        .map(|(idx, col)| {
            let col_name = col.name();
            let is_visible = app.is_column_visible_in_active_tab(col_name);
            let checkbox = if is_visible { "[✓]" } else { "[ ]" };
            // Show position in visible order if visible
            let order_str = if let Some(pos) = app.column_position_in_active_tab(col_name) {
                format!("{:>2}", pos + 1)
            } else {
                "  ".to_string()
            };
            let style = if idx == index {
                selected_style(theme)
            } else if is_visible {
                Style::default()
                    .fg(theme.meter_value_ok)
                    .bg(theme.background)
            } else {
                Style::default().fg(theme.text_dim).bg(theme.background)
            };
            ListItem::new(Line::from(vec![Span::styled(
                format!("{} {} {}", order_str, checkbox, col.label(app.tr)),
                style,
            )]))
        })
        .collect();

    // Add help text at bottom (pinned as footer rows so it stays visible while
    // the column list scrolls on short terminals).
    items.push(ListItem::new(Line::from("")));
    items.push(ListItem::new(Line::from(vec![Span::styled(
        app.tr.columns_hint,
        Style::default().fg(theme.text_dim),
    )])));

    let block = Block::default()
        .title(title(app.tr.title_columns))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, index, 0, 2);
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
    let area = centered_rect_fixed(35, height, frame.area());

    // Display the captured target, matching the process apply_affinity() acts on.
    let proc_name = app
        .process_by_identity(identity)
        .map(|p| format!("{} (PID: {})", p.name, p.pid))
        .unwrap_or_else(|| app.tr.unknown.to_string());

    let theme = &app.theme;

    // Rows 0 and 1 (process name + blank) are pinned header rows; the CPU rows
    // that follow are the selectable region, so the navigable `selected` (a CPU
    // index) maps to item index `selected + 2`.
    let mut items: Vec<ListItem> = vec![ListItem::new(Line::from(vec![Span::styled(
        proc_name,
        Style::default().fg(theme.meter_label).bg(theme.background),
    )]))];

    items.push(ListItem::new(Line::from("")));

    for cpu_idx in 0..cpu_count {
        let is_set = cpu_idx < 64 && (mask & (1u64 << cpu_idx)) != 0;
        let checkbox = if is_set { "[✓]" } else { "[ ]" };
        let style = if cpu_idx == selected {
            selected_style(theme)
        } else if is_set {
            Style::default()
                .fg(theme.meter_value_ok)
                .bg(theme.background)
        } else {
            Style::default().fg(theme.text_dim).bg(theme.background)
        };
        items.push(ListItem::new(Line::from(vec![Span::styled(
            format!("{checkbox} {} {cpu_idx}", app.tr.meter_cpu),
            style,
        )])));
    }

    let block = Block::default()
        .title(title(app.tr.title_affinity))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme.border))
        .style(Style::default().bg(theme.background));

    let style = Style::default().fg(theme.text).bg(theme.background);
    render_list_dialog(frame, app, area, block, style, items, selected + 2, 2, 0);
}

#[cfg(test)]
mod tests {
    use super::wrap_text;

    #[test]
    fn input_and_dialog_truncation_keep_whole_graphemes() {
        let text = "x👍🏽A";
        assert_eq!(super::input_window(text, text.len(), 3), ("👍🏽A".into(), 3));
        assert_eq!(super::input_window("👍🏽", "👍🏽".len(), 1), (String::new(), 0));
        assert_eq!(super::truncate_str("👍🏽AB", 3), "👍🏽…");
        assert_eq!(wrap_text("👍🏽AB", 2), ["👍🏽", "AB"]);
    }

    #[test]
    fn wrap_text_short_line_unchanged() {
        assert_eq!(wrap_text("hello world", 20), vec!["hello world"]);
        assert_eq!(wrap_text("", 10), vec![""]);
        // Internal alignment spacing survives when no wrapping is needed
        assert_eq!(
            wrap_text("PID             123", 40),
            vec!["PID             123"]
        );
    }

    #[test]
    fn wrap_text_exact_width() {
        assert_eq!(wrap_text("abcde", 5), vec!["abcde"]);
    }

    #[test]
    fn wrap_text_wraps_at_word_boundaries() {
        assert_eq!(wrap_text("foo bar baz", 7), vec!["foo bar", " baz"]);
    }

    #[test]
    fn wrap_text_hard_splits_long_words() {
        assert_eq!(
            wrap_text("C:\\averyveryverylongpath", 10),
            vec!["C:\\averyve", "ryverylong", "path"]
        );
    }

    #[test]
    fn wrap_text_preserves_indent() {
        assert_eq!(
            wrap_text("   foo bar baz", 7),
            vec!["   foo ", "   bar ", "   baz"]
        );
    }

    #[test]
    fn wrap_text_zero_width_is_passthrough() {
        assert_eq!(wrap_text("abc", 0), vec!["abc"]);
    }

    #[test]
    fn wrap_text_wide_chars() {
        // Each ideograph is two columns wide, so only two fit in four columns
        assert_eq!(wrap_text("日日日", 4), vec!["日日", "日"]);
    }
}
