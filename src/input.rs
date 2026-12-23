use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::app::{App, DialogState, SetupEntry, SetupItem, SortColumn};
use crate::i18n::LANGUAGES;

/// Handle scroll keys for dialogs. Returns true if the key was handled.
/// Content length isn't known here; offsets are clamped at render time
/// (ui::dialogs::render_scrollable_dialog), so End just saturates to MAX.
fn handle_scroll_keys(scroll: &mut usize, key: KeyCode) -> bool {
    match key {
        KeyCode::Up | KeyCode::Char('k') => {
            *scroll = scroll.saturating_sub(1);
            true
        }
        KeyCode::Down | KeyCode::Char('j') => {
            *scroll = scroll.saturating_add(1);
            true
        }
        KeyCode::PageUp => {
            *scroll = scroll.saturating_sub(10);
            true
        }
        KeyCode::PageDown => {
            *scroll = scroll.saturating_add(10);
            true
        }
        KeyCode::Home => {
            *scroll = 0;
            true
        }
        KeyCode::End => {
            *scroll = usize::MAX;
            true
        }
        _ => false,
    }
}

/// Move a bounded selection index for list/menu dialogs. Returns true if the
/// key was a navigation key. Never closes the dialog — stray keys return false
/// so each handler's own arms (or nothing) deal with them. This gives every
/// list dialog identical Up/Down/j/k/PgUp/PgDn/Home/End behavior.
fn handle_list_nav(selected: &mut usize, len: usize, key: KeyCode) -> bool {
    if len == 0 {
        return false;
    }
    let last = len - 1;
    match key {
        KeyCode::Up | KeyCode::Char('k') => {
            *selected = selected.saturating_sub(1);
            true
        }
        KeyCode::Down | KeyCode::Char('j') => {
            *selected = (*selected + 1).min(last);
            true
        }
        KeyCode::PageUp => {
            *selected = selected.saturating_sub(10);
            true
        }
        KeyCode::PageDown => {
            *selected = (*selected + 10).min(last);
            true
        }
        KeyCode::Home => {
            *selected = 0;
            true
        }
        KeyCode::End => {
            *selected = last;
            true
        }
        _ => false,
    }
}

/// Handle keyboard events. Returns true if the app should quit.
pub fn handle_key_event(app: &mut App, key: KeyEvent) -> bool {
    // Only handle key press events, ignore release and repeat
    // This prevents "key bounce" issues where dialogs close immediately.
    // (The main loop consults is_noop_key_event first so such events — and
    // bare modifier presses — skip this call and its redraw entirely.)
    if key.kind != KeyEventKind::Press {
        return false;
    }

    // F10 is the global quit command advertised by the footer. Handle it
    // before dialog/error dispatch so every keyboard path behaves identically.
    if key.code == KeyCode::F(10) {
        return app.handle_function_key(10);
    }

    // Ctrl+C is the conventional emergency exit; treat it as global as F10.
    // Previously it was only reachable from the normal-mode handler, so a
    // error overlay or an open text dialog must not swallow it.
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return true;
    }

    if app.last_error.is_some() {
        app.sync_error_scroll();
        let page = app.error_visible_rows.max(1);
        match key.code {
            KeyCode::Up => app.error_scroll = app.error_scroll.saturating_sub(1),
            KeyCode::Down => app.error_scroll = app.error_scroll.saturating_add(1),
            KeyCode::PageUp => app.error_scroll = app.error_scroll.saturating_sub(page),
            KeyCode::PageDown => app.error_scroll = app.error_scroll.saturating_add(page),
            KeyCode::Home => app.error_scroll = 0,
            KeyCode::End => app.error_scroll = usize::MAX,
            _ => app.clear_error(),
        }
        return false;
    }

    match &app.dialog {
        DialogState::None => handle_normal_keys(app, key),
        DialogState::Help { .. } => handle_help_keys(app, key),
        DialogState::Search { .. } => handle_search_keys(app, key),
        DialogState::Filter { .. } => handle_filter_keys(app, key),
        DialogState::SortSelect { .. } => handle_sort_select_keys(app, key),
        DialogState::Kill { .. } => handle_kill_keys(app, key),
        DialogState::Priority { .. } => handle_priority_keys(app, key),
        DialogState::Setup { .. } => handle_setup_keys(app, key),
        DialogState::ProcessInfo { .. } => handle_process_info_keys(app, key),
        DialogState::UserSelect { .. } => handle_user_select_keys(app, key),
        DialogState::Environment { .. } => handle_environment_keys(app, key),
        DialogState::Language { .. } => handle_language_keys(app, key),
        DialogState::ColorScheme { .. } => handle_color_scheme_keys(app, key),
        DialogState::GpuSelect { .. } => handle_gpu_select_keys(app, key),
        DialogState::CommandWrap { .. } => handle_command_wrap_keys(app, key),
        DialogState::ColumnConfig { .. } => handle_column_config_keys(app, key),
        DialogState::Affinity { .. } => handle_affinity_keys(app, key),
        DialogState::ConfirmReset => handle_confirm_reset_keys(app, key),
    }
}

/// True when dispatching this key event provably cannot change any application
/// state, so the caller can skip both the handler call and the redraw +
/// collector sync that otherwise follow every handled event (issue #83).
///
/// Deliberately conservative: an event is only a no-op if its handling is
/// inert by construction; anything uncertain redraws.
pub fn is_noop_key_event(app: &App, key: &KeyEvent) -> bool {
    // Releases and repeats are dropped by handle_key_event before it touches
    // state — and the Windows backend delivers a release for every mapped key,
    // so treating them as work doubles the cost of each keystroke.
    if key.kind != KeyEventKind::Press {
        return true;
    }
    // A bare modifier press carries no actionable code: no handler arm matches
    // KeyCode::Modifier, and handle_normal_keys deliberately leaves a pending
    // user-picker request alive for it. The one shared path it could still
    // reach is the error banner, which any press clears.
    matches!(key.code, KeyCode::Modifier(_)) && app.last_error.is_none()
}

/// Same contract as [`is_noop_key_event`] for mouse events (issue #83).
///
/// `handle_mouse_event` ignores Moved/Drag/Up and horizontal scrolling
/// outright, so the only way such an event can change state is that handler's
/// unconditional prelude, which clears a visible error banner on every mouse
/// event. Clicks and vertical scrolls always take the full path, so they are
/// never classified as no-ops here.
pub fn is_noop_mouse_event(app: &App, mouse: &MouseEvent) -> bool {
    match mouse.kind {
        MouseEventKind::Moved
        | MouseEventKind::Drag(_)
        | MouseEventKind::Up(_)
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => app.last_error.is_none(),
        _ => false,
    }
}

fn handle_normal_keys(app: &mut App, key: KeyEvent) -> bool {
    use crate::app::FocusRegion;

    // Any other command cancels a deferred user-picker request — but a bare
    // modifier press carries no command intent, and leaving it alone keeps it
    // a provable no-op for is_noop_key_event (issue #83).
    if key.code != KeyCode::Char('u') && !matches!(key.code, KeyCode::Modifier(_)) {
        app.cancel_pending_user_select();
    }

    // Check for max iterations exit
    if let Some(max) = app.max_iterations
        && app.iteration_count >= max
    {
        return true;
    }

    match key.code {
        // Quit
        KeyCode::Char('q') | KeyCode::Char('Q') => return true,
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return true,

        // Tab: switch screen tabs (like htop's Main/I/O tabs)
        KeyCode::Tab => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.prev_screen_tab();
            } else {
                app.next_screen_tab();
            }
        }
        KeyCode::BackTab => {
            app.prev_screen_tab();
        }

        // Redraw screen (Ctrl+L): repaint every cell on the next frame. Data
        // collection stays on the collector thread (issue #100).
        KeyCode::Char('l') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.full_redraw_requested = true;
        }

        // Arrow key navigation - depends on focus region
        KeyCode::Up => {
            match app.focus_region {
                FocusRegion::ProcessList => app.select_up(),
                FocusRegion::Header | FocusRegion::Footer => {
                    // Up in header/footer goes to process list
                    app.focus_region = FocusRegion::ProcessList;
                }
            }
        }
        KeyCode::Char('k') if !key.modifiers.contains(KeyModifiers::CONTROL) => app.select_up(),
        KeyCode::Down | KeyCode::Char('j') => {
            match app.focus_region {
                FocusRegion::ProcessList => app.select_down(),
                FocusRegion::Header | FocusRegion::Footer => {
                    // Down in header/footer goes to process list
                    app.focus_region = FocusRegion::ProcessList;
                }
            }
        }
        KeyCode::Left => app.navigate_left(),
        KeyCode::Right => app.navigate_right(),
        KeyCode::PageUp => app.page_up(),
        KeyCode::PageDown => app.page_down(),
        KeyCode::Home | KeyCode::Char('g') => app.select_first(),
        KeyCode::End | KeyCode::Char('G') => app.select_last(),

        // Tagging
        KeyCode::Char(' ') => {
            app.toggle_tag();
            app.select_down();
        }
        KeyCode::Char('U') => app.untag_all(),
        KeyCode::Char('c') if !key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.tag_with_children();
        }
        // Tag all processes with the same name (Ctrl+T)
        KeyCode::Char('t') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.tag_all_by_name();
        }
        // Tag/untag all visible processes (Ctrl+A)
        KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.tag_all_visible();
        }

        // User filter
        KeyCode::Char('u') => {
            app.enter_user_select_mode();
        }

        // Follow mode
        KeyCode::Char('F') => {
            app.toggle_follow_mode();
        }

        // Pause updates
        KeyCode::Char('Z') => {
            app.paused = !app.paused;
        }

        // Toggle header meters (#)
        KeyCode::Char('#') => {
            app.toggle_header();
        }

        // Toggle kernel threads (K)
        KeyCode::Char('K') => {
            app.config.show_kernel_threads = !app.config.show_kernel_threads;
            app.needs_process_update = true;
        }

        // Toggle user threads (H)
        KeyCode::Char('H') => {
            app.config.show_user_threads = !app.config.show_user_threads;
            app.needs_process_update = true;
        }

        // Toggle program path (p)
        KeyCode::Char('p') => {
            app.config.show_program_path = !app.config.show_program_path;
            app.needs_process_update = true;
        }

        // Wrapped command display (w)
        KeyCode::Char('w') => {
            app.enter_command_wrap_mode();
        }

        // CPU affinity (a)
        KeyCode::Char('a') => {
            app.enter_affinity_mode();
        }

        // Tree expand/collapse
        KeyCode::Char('+') | KeyCode::Char('=') => {
            if app.tree_view {
                app.expand_tree();
            }
        }
        KeyCode::Char('-') => {
            if app.tree_view {
                app.collapse_tree();
            }
        }
        KeyCode::Char('*') => {
            if app.tree_view {
                if app.collapsed_pids.is_empty() {
                    app.collapse_all();
                } else {
                    app.expand_all();
                }
            }
        }
        // Collapse to parent (Backspace)
        KeyCode::Backspace => {
            if app.tree_view {
                app.collapse_to_parent();
            }
        }

        // Process environment variables (Linux htop `e`)
        KeyCode::Char('e') => {
            app.enter_environment_mode();
        }

        // Windows Efficiency Mode (EcoQoS) (`E`)
        KeyCode::Char('E') => {
            app.toggle_selected_efficiency_mode();
        }

        // Irix / Solaris CPU% mode toggle (`i`)
        KeyCode::Char('i') => {
            app.toggle_irix_mode();
        }

        // Open executable file location in Explorer
        KeyCode::Char('o') | KeyCode::Char('O') => {
            app.open_file_location();
        }

        // Copy path / PID to clipboard
        KeyCode::Char('y') => {
            app.copy_selected_process_path();
        }
        KeyCode::Char('Y') => {
            app.copy_selected_process_pid();
        }

        // Clear active search query and highlights
        KeyCode::Esc => {
            if !app.search_string.is_empty() {
                app.clear_search();
            }
        }

        // Function keys
        KeyCode::F(1) | KeyCode::Char('?') | KeyCode::Char('h') => {
            app.handle_function_key(1);
        }
        KeyCode::F(2) | KeyCode::Char('S') => {
            app.handle_function_key(2);
        }
        KeyCode::F(3) if key.modifiers.contains(KeyModifiers::SHIFT) => {
            app.find_prev();
        }
        KeyCode::F(3) => {
            if !app.search_string.is_empty() {
                app.find_next();
            } else {
                app.handle_function_key(3);
            }
        }
        KeyCode::Char('/') => {
            app.handle_function_key(3);
        }
        KeyCode::F(4) | KeyCode::Char('\\') => {
            app.handle_function_key(4);
        }
        KeyCode::F(5) | KeyCode::Char('t') => {
            app.handle_function_key(5);
        }
        // Sort column menu (F6, >, ., <, ,)
        KeyCode::F(6)
        | KeyCode::Char('>')
        | KeyCode::Char('.')
        | KeyCode::Char('<')
        | KeyCode::Char(',') => {
            app.handle_function_key(6);
        }
        // Higher priority (F7, ])
        KeyCode::F(7) | KeyCode::Char(']') => {
            app.handle_function_key(7);
        }
        // Lower priority (F8, [)
        KeyCode::F(8) | KeyCode::Char('[') => {
            app.handle_function_key(8);
        }
        KeyCode::F(9) => {
            app.handle_function_key(9);
        }
        KeyCode::Char('k') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.enter_kill_mode();
        }

        // Search navigation
        KeyCode::Char('n') => app.find_next(),

        // Activate focused element (Enter)
        // In process list: opens process info
        // In footer: activates the focused function key
        // In header: toggles header visibility
        KeyCode::Enter => {
            if app.activate_focused() {
                return true; // Quit was requested
            }
        }

        // Sort shortcuts
        KeyCode::Char('N') => app.set_sort_column(SortColumn::Pid), // Sort by PID
        KeyCode::Char('P') => app.set_sort_column(SortColumn::Cpu), // Sort by CPU
        KeyCode::Char('M') => app.set_sort_column(SortColumn::Mem), // Sort by Memory
        KeyCode::Char('T') => app.set_sort_column(SortColumn::Time), // Sort by Time

        // Reverse sort
        KeyCode::Char('I') => {
            app.sort_ascending = !app.sort_ascending;
            if app.active_tab == 0 {
                app.cli_preserved.tab0_sort = None;
            }
            app.needs_process_update = true;
        }

        // Digit keys for PID search (0-9)
        KeyCode::Char(c) if c.is_ascii_digit() => {
            app.handle_pid_digit(c);
        }

        _ => {}
    }
    false
}

fn handle_help_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q') => {
            app.dialog = DialogState::None;
        }
        other => {
            // Scroll on nav keys; ignore any other stray key (previously a
            // stray key closed Help, unlike the other scrollable dialogs).
            if let DialogState::Help { ref mut scroll } = app.dialog {
                handle_scroll_keys(scroll, other);
            }
        }
    }
    false
}

fn handle_search_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            app.cancel_dialog();
        }
        KeyCode::Enter => {
            app.update_search_from_dialog(false);
            app.dialog = DialogState::None;
        }
        KeyCode::F(3) => {
            app.update_search_from_dialog(false);
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.find_prev();
            } else {
                app.find_next();
            }
        }
        KeyCode::Backspace => {
            app.input_backspace();
            // Live search
            if let Some((buf, _)) = app.dialog.input_buffer() {
                app.search_string = buf.to_string();
            }
            app.apply_search();
        }
        KeyCode::Delete => {
            app.input_delete();
            if let Some((buf, _)) = app.dialog.input_buffer() {
                app.search_string = buf.to_string();
            }
            app.apply_search();
        }
        KeyCode::Left => {
            app.input_left();
        }
        KeyCode::Right => {
            app.input_right();
        }
        KeyCode::Home => {
            if let DialogState::Search { cursor, .. } = &mut app.dialog {
                *cursor = 0;
            }
        }
        KeyCode::End => {
            if let DialogState::Search { buffer, cursor, .. } = &mut app.dialog {
                *cursor = buffer.len();
            }
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if let DialogState::Search { buffer, cursor, .. } = &mut app.dialog {
                buffer.clear();
                *cursor = 0;
            }
            app.search_string.clear();
            app.apply_search();
        }
        KeyCode::Char(c)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.modifiers.contains(KeyModifiers::ALT)) =>
        {
            app.input_char(c);
            app.apply_search();
        }
        _ => {}
    }
    false
}

fn handle_filter_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            app.cancel_dialog();
        }
        KeyCode::Enter => {
            app.apply_filter();
            app.dialog = DialogState::None;
        }
        KeyCode::Backspace => {
            app.input_backspace();
            // Live filter - update filter string and compiled matcher
            if let Some((buf, _)) = app.dialog.input_buffer() {
                let buf = buf.to_string();
                app.set_filter(buf);
            }
            app.needs_process_update = true;
        }
        KeyCode::Delete => {
            app.input_delete();
            if let Some((buf, _)) = app.dialog.input_buffer() {
                let buf = buf.to_string();
                app.set_filter(buf);
            }
            app.needs_process_update = true;
        }
        KeyCode::Left => {
            app.input_left();
        }
        KeyCode::Right => {
            app.input_right();
        }
        KeyCode::Home => {
            if let DialogState::Filter { cursor, .. } = &mut app.dialog {
                *cursor = 0;
            }
        }
        KeyCode::End => {
            if let DialogState::Filter { buffer, cursor, .. } = &mut app.dialog {
                *cursor = buffer.len();
            }
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            if let DialogState::Filter { buffer, cursor, .. } = &mut app.dialog {
                buffer.clear();
                *cursor = 0;
            }
            app.clear_filter();
            app.needs_process_update = true;
        }
        KeyCode::Char(c)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.modifiers.contains(KeyModifiers::ALT)) =>
        {
            app.input_char(c);
            // Live filter - update filter string and compiled matcher
            if let Some((buf, _)) = app.dialog.input_buffer() {
                let buf = buf.to_string();
                app.set_filter(buf);
            }
            app.needs_process_update = true;
        }
        _ => {}
    }
    false
}

fn handle_sort_select_keys(app: &mut App, key: KeyEvent) -> bool {
    let columns = SortColumn::all();
    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::None;
        }
        KeyCode::Enter => {
            if let DialogState::SortSelect { index } = app.dialog
                && index < columns.len()
            {
                app.set_sort_column(columns[index]);
            }
            app.dialog = DialogState::None;
        }
        other => {
            if let DialogState::SortSelect { ref mut index } = app.dialog {
                handle_list_nav(index, columns.len(), other);
            }
        }
    }
    false
}

fn handle_kill_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        // Cancel: Esc, n, N, Delete, Backspace
        KeyCode::Esc | KeyCode::Delete | KeyCode::Backspace => {
            app.dialog = DialogState::None;
        }
        KeyCode::Char('n') | KeyCode::Char('N') => {
            app.dialog = DialogState::None;
        }
        // Confirm: Enter, y, Y, Space
        KeyCode::Enter | KeyCode::Char(' ') => {
            app.kill_target_process();
            app.dialog = DialogState::None;
        }
        KeyCode::Char('y') | KeyCode::Char('Y') => {
            app.kill_target_process();
            app.dialog = DialogState::None;
        }
        // Suspend / Resume (Windows equivalent of SIGSTOP / SIGCONT)
        KeyCode::Char('s') | KeyCode::Char('S') => {
            app.suspend_target_process();
            app.dialog = DialogState::None;
        }
        KeyCode::Char('r') | KeyCode::Char('R') => {
            app.resume_target_process();
            app.dialog = DialogState::None;
        }
        _ => {}
    }
    false
}

fn handle_priority_keys(app: &mut App, key: KeyEvent) -> bool {
    use crate::app::WindowsPriorityClass;

    let max_index = WindowsPriorityClass::all().len() - 1;

    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::None;
        }
        KeyCode::Enter => {
            if let DialogState::Priority { class_index, .. } = app.dialog {
                let priority_class = WindowsPriorityClass::from_index(class_index);
                app.set_priority_selected(priority_class);
            }
            app.dialog = DialogState::None;
        }
        // Right = increase priority (higher index)
        KeyCode::Right => {
            if let DialogState::Priority {
                ref mut class_index,
                ..
            } = app.dialog
                && *class_index < max_index
            {
                *class_index += 1;
            }
        }
        // Left = decrease priority (lower index)
        KeyCode::Left => {
            if let DialogState::Priority {
                ref mut class_index,
                ..
            } = app.dialog
                && *class_index > 0
            {
                *class_index -= 1;
            }
        }
        // E = toggle efficiency mode
        KeyCode::Char('e') | KeyCode::Char('E') => {
            app.toggle_efficiency_mode();
        }
        // Up/Down/j/k/PgUp/PgDn/Home/End select a priority class.
        other => {
            if let DialogState::Priority {
                ref mut class_index,
                ..
            } = app.dialog
            {
                handle_list_nav(class_index, max_index + 1, other);
            }
        }
    }
    false
}

fn handle_setup_keys(app: &mut App, key: KeyEvent) -> bool {
    use crate::config::MeterMode;
    use crate::ui::colors::ColorScheme;

    let selected = match app.dialog {
        DialogState::Setup { selected } => selected,
        _ => return false,
    };

    // Helper to cycle meter mode forward
    let cycle_meter_mode = |mode: MeterMode| -> MeterMode {
        match mode {
            MeterMode::Bar => MeterMode::Text,
            MeterMode::Text => MeterMode::Graph,
            MeterMode::Graph => MeterMode::Hidden,
            MeterMode::Hidden => MeterMode::Bar,
        }
    };

    // Helper to cycle meter mode backward
    let cycle_meter_mode_rev = |mode: MeterMode| -> MeterMode {
        match mode {
            MeterMode::Bar => MeterMode::Hidden,
            MeterMode::Text => MeterMode::Bar,
            MeterMode::Graph => MeterMode::Text,
            MeterMode::Hidden => MeterMode::Graph,
        }
    };

    match key.code {
        KeyCode::Esc | KeyCode::F(2) => {
            app.close_setup();
        }
        KeyCode::Enter | KeyCode::Char(' ') => {
            // Toggle the selected setting or open its submenu
            let Some(SetupEntry::Item(item)) = SetupEntry::ALL.get(selected) else {
                return false;
            };
            match item {
                SetupItem::RefreshRate => {
                    app.cli_preserved.refresh_rate_ms = None;
                    // Cycle refresh rate: 100 -> 250 -> 500 -> 1000 -> 1500 -> 2000 -> 5000 -> 100
                    app.config.refresh_rate_ms = match app.config.refresh_rate_ms {
                        100 => 250,
                        250 => 500,
                        500 => 1000,
                        1000 => 1500,
                        1500 => 2000,
                        2000 => 5000,
                        _ => 100,
                    };
                    app.mark_config_dirty();
                }
                SetupItem::AutoUpdate => {
                    app.cli_preserved.auto_update = None;
                    app.config.auto_update = !app.config.auto_update;
                    app.mark_config_dirty();
                }
                SetupItem::MouseEnabled => {
                    app.cli_preserved.mouse_enabled = None;
                    app.config.mouse_enabled = !app.config.mouse_enabled;
                    app.mark_config_dirty();
                }
                SetupItem::CpuMeterMode => {
                    app.config.cpu_meter_mode = cycle_meter_mode(app.config.cpu_meter_mode);
                    app.ensure_meter_visible(*item);
                    app.mark_config_dirty();
                }
                SetupItem::MemoryMeterMode => {
                    app.config.memory_meter_mode = cycle_meter_mode(app.config.memory_meter_mode);
                    app.ensure_meter_visible(*item);
                    app.mark_config_dirty();
                }
                SetupItem::GpuMeterMode => {
                    // Meter only appears on GPU machines
                    app.config.gpu_meter_mode = cycle_meter_mode(app.config.gpu_meter_mode);
                    app.ensure_meter_visible(*item);
                    app.mark_config_dirty();
                }
                SetupItem::NpuMeterMode => {
                    // Meter only appears on NPU machines
                    app.config.npu_meter_mode = cycle_meter_mode(app.config.npu_meter_mode);
                    app.ensure_meter_visible(*item);
                    app.mark_config_dirty();
                }
                SetupItem::ShowKernelThreads => {
                    app.config.show_kernel_threads = !app.config.show_kernel_threads;
                    app.needs_process_update = true;
                    app.mark_config_dirty();
                }
                SetupItem::ShowUserThreads => {
                    app.config.show_user_threads = !app.config.show_user_threads;
                    app.needs_process_update = true;
                    app.mark_config_dirty();
                }
                SetupItem::ShowProgramPath => {
                    app.config.show_program_path = !app.config.show_program_path;
                    app.needs_process_update = true;
                    app.mark_config_dirty();
                }
                SetupItem::HighlightBasename => {
                    app.config.highlight_basename = !app.config.highlight_basename;
                    app.needs_process_update = true;
                    app.mark_config_dirty();
                }
                SetupItem::HighlightNewProcesses => {
                    app.cli_preserved.highlight_new_processes = None;
                    app.cli_preserved.highlight_duration_ms = None;
                    app.config.highlight_new_processes = !app.config.highlight_new_processes;
                    app.mark_config_dirty();
                }
                SetupItem::HighlightLargeNumbers => {
                    app.config.highlight_large_numbers = !app.config.highlight_large_numbers;
                    app.mark_config_dirty();
                }
                SetupItem::IrixMode => {
                    app.toggle_irix_mode();
                }
                SetupItem::CountCpusFromOne => {
                    app.config.count_cpus_from_one = !app.config.count_cpus_from_one;
                    app.mark_config_dirty();
                }
                SetupItem::TreeView => {
                    app.cli_preserved.tree_view_default = None;
                    app.toggle_tree_view();
                    app.config.tree_view_default = app.tree_view;
                    app.mark_config_dirty();
                }
                SetupItem::ConfirmKill => {
                    app.config.confirm_kill = !app.config.confirm_kill;
                    app.mark_config_dirty();
                }
                SetupItem::Language => {
                    app.enter_language_mode();
                }
                SetupItem::ColorScheme => {
                    let schemes = ColorScheme::all();
                    let index = schemes
                        .iter()
                        .position(|s| *s == app.config.color_scheme)
                        .unwrap_or(0);
                    app.dialog = DialogState::ColorScheme { index };
                }
                SetupItem::ConfigureColumns => {
                    app.enter_column_config_mode();
                }
                SetupItem::GpuMeterAdapter => {
                    app.enter_gpu_select_mode();
                }
                SetupItem::ResetAllSettings => {
                    app.dialog = DialogState::ConfirmReset;
                }
            }
        }
        KeyCode::Left | KeyCode::Right => {
            // Allow left/right to adjust values for some settings
            let forward = key.code == KeyCode::Right;
            let mut changed = false;
            match SetupEntry::ALL.get(selected) {
                Some(SetupEntry::Item(SetupItem::AutoUpdate)) => {
                    app.cli_preserved.auto_update = None;
                    app.config.auto_update = !app.config.auto_update;
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::MouseEnabled)) => {
                    app.cli_preserved.mouse_enabled = None;
                    app.config.mouse_enabled = !app.config.mouse_enabled;
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::HighlightBasename)) => {
                    app.config.highlight_basename = !app.config.highlight_basename;
                    app.needs_process_update = true;
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::RefreshRate)) => {
                    app.cli_preserved.refresh_rate_ms = None;
                    app.config.refresh_rate_ms = if forward {
                        match app.config.refresh_rate_ms {
                            100 => 250,
                            250 => 500,
                            500 => 1000,
                            1000 => 1500,
                            1500 => 2000,
                            2000 => 5000,
                            _ => 100,
                        }
                    } else {
                        match app.config.refresh_rate_ms {
                            5000 => 2000,
                            2000 => 1500,
                            1500 => 1000,
                            1000 => 500,
                            500 => 250,
                            250 => 100,
                            _ => 5000,
                        }
                    };
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::CpuMeterMode)) => {
                    app.config.cpu_meter_mode = if forward {
                        cycle_meter_mode(app.config.cpu_meter_mode)
                    } else {
                        cycle_meter_mode_rev(app.config.cpu_meter_mode)
                    };
                    app.ensure_meter_visible(SetupItem::CpuMeterMode);
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::MemoryMeterMode)) => {
                    app.config.memory_meter_mode = if forward {
                        cycle_meter_mode(app.config.memory_meter_mode)
                    } else {
                        cycle_meter_mode_rev(app.config.memory_meter_mode)
                    };
                    app.ensure_meter_visible(SetupItem::MemoryMeterMode);
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::GpuMeterMode)) => {
                    app.config.gpu_meter_mode = if forward {
                        cycle_meter_mode(app.config.gpu_meter_mode)
                    } else {
                        cycle_meter_mode_rev(app.config.gpu_meter_mode)
                    };
                    app.ensure_meter_visible(SetupItem::GpuMeterMode);
                    changed = true;
                }
                Some(SetupEntry::Item(SetupItem::NpuMeterMode)) => {
                    app.config.npu_meter_mode = if forward {
                        cycle_meter_mode(app.config.npu_meter_mode)
                    } else {
                        cycle_meter_mode_rev(app.config.npu_meter_mode)
                    };
                    app.ensure_meter_visible(SetupItem::NpuMeterMode);
                    changed = true;
                }
                _ => {}
            }
            if changed {
                app.mark_config_dirty();
            }
        }
        // Up/Down/j/k/PgUp/PgDn/Home/End move the selection, skipping section headers.
        other => {
            if let DialogState::Setup { ref mut selected } = app.dialog {
                handle_setup_nav(selected, other);
            }
        }
    }
    false
}

fn handle_confirm_reset_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
            app.reset_settings();
            app.dialog = DialogState::Setup {
                selected: SetupItem::first_navigable_index(),
            };
        }
        KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
            app.dialog = DialogState::Setup {
                selected: SetupItem::ResetAllSettings.index(),
            };
        }
        _ => {}
    }
    false
}

/// Navigate the Setup dialog, automatically skipping non-selectable section headers.
fn handle_setup_nav(selected: &mut usize, key: KeyCode) {
    let len = SetupEntry::ALL.len();
    if len == 0 {
        return;
    }
    match key {
        KeyCode::Up | KeyCode::Char('k') => {
            let mut next = selected.checked_sub(1).unwrap_or(len - 1);
            while matches!(SetupEntry::ALL.get(next), Some(SetupEntry::Section(_))) {
                next = next.checked_sub(1).unwrap_or(len - 1);
            }
            *selected = next;
        }
        KeyCode::Down | KeyCode::Char('j') => {
            let mut next = if *selected + 1 >= len {
                0
            } else {
                *selected + 1
            };
            while matches!(SetupEntry::ALL.get(next), Some(SetupEntry::Section(_))) {
                next = if next + 1 >= len { 0 } else { next + 1 };
            }
            *selected = next;
        }
        KeyCode::Home => {
            *selected = SetupItem::first_navigable_index();
        }
        KeyCode::End => {
            let mut last = len.saturating_sub(1);
            while matches!(SetupEntry::ALL.get(last), Some(SetupEntry::Section(_))) && last > 0 {
                last -= 1;
            }
            *selected = last;
        }
        KeyCode::PageUp => {
            let mut next = selected
                .saturating_sub(5)
                .max(SetupItem::first_navigable_index());
            while matches!(SetupEntry::ALL.get(next), Some(SetupEntry::Section(_))) {
                if next > 0 {
                    next -= 1;
                } else {
                    next = SetupItem::first_navigable_index();
                    break;
                }
            }
            *selected = next;
        }
        KeyCode::PageDown => {
            let last = len.saturating_sub(1);
            let mut next = (*selected + 5).min(last);
            while matches!(SetupEntry::ALL.get(next), Some(SetupEntry::Section(_))) {
                if next < last {
                    next += 1;
                } else {
                    next = selected.saturating_sub(1);
                    break;
                }
            }
            *selected = next;
        }
        _ => {}
    }
}

fn handle_process_info_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.dialog = DialogState::None;
        }
        _ => {
            if let DialogState::ProcessInfo { ref mut scroll, .. } = app.dialog {
                handle_scroll_keys(scroll, key.code);
            }
        }
    }
    false
}

fn handle_user_select_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::None;
        }
        KeyCode::Enter => {
            if let DialogState::UserSelect { index, ref users } = app.dialog {
                if index == 0 {
                    // "All users" option
                    app.user_filter = None;
                } else if let Some(user) = users.get(index - 1) {
                    app.user_filter = Some(user.clone());
                }
            }
            app.needs_process_update = true;
            app.dialog = DialogState::None;
        }
        other => {
            // List length is users + 1 for the "[All users]" row.
            if let DialogState::UserSelect {
                ref mut index,
                ref users,
            } = app.dialog
            {
                handle_list_nav(index, users.len() + 1, other);
            }
        }
    }
    false
}

fn handle_environment_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.dialog = DialogState::None;
        }
        _ => {
            if let DialogState::Environment { ref mut scroll, .. } = app.dialog {
                handle_scroll_keys(scroll, key.code);
            }
        }
    }
    false
}

fn handle_language_keys(app: &mut App, key: KeyEvent) -> bool {
    let DialogState::Language { index, .. } = &mut app.dialog else {
        return false;
    };
    match key.code {
        KeyCode::Esc | KeyCode::Enter => {
            let choice = LANGUAGES.get(*index);
            app.dialog = DialogState::Setup {
                selected: SetupItem::Language.index(),
            };
            if key.code == KeyCode::Enter
                && let Some(language) = choice
            {
                app.choose_language(language);
            }
        }
        other => {
            handle_list_nav(index, LANGUAGES.len(), other);
        }
    }
    false
}

fn handle_color_scheme_keys(app: &mut App, key: KeyEvent) -> bool {
    use crate::ui::colors::ColorScheme;
    let schemes = ColorScheme::all();

    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::Setup {
                selected: SetupItem::ColorScheme.index(),
            };
        }
        KeyCode::Enter => {
            if let DialogState::ColorScheme { index } = app.dialog
                && let Some(scheme) = schemes.get(index)
            {
                app.cli_preserved.color_scheme = None;
                app.config.color_scheme = *scheme;
                app.update_theme();
                app.mark_config_dirty();
                app.save_config();
            }
            app.dialog = DialogState::Setup {
                selected: SetupItem::ColorScheme.index(),
            };
        }
        other => {
            if let DialogState::ColorScheme { ref mut index } = app.dialog {
                handle_list_nav(index, schemes.len(), other);
            }
        }
    }
    false
}

fn handle_gpu_select_keys(app: &mut App, key: KeyEvent) -> bool {
    let len = match &app.dialog {
        DialogState::GpuSelect { names, .. } => names.len() + 1, // +1 for "Auto"
        _ => return false,
    };
    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::Setup {
                selected: SetupItem::GpuMeterAdapter.index(),
            };
        }
        KeyCode::Enter => {
            // Index 0 = Auto (None); otherwise the (index-1)th adapter name.
            let choice = match &app.dialog {
                DialogState::GpuSelect { index: 0, .. } => None,
                DialogState::GpuSelect { index, names } => names.get(index - 1).cloned(),
                _ => None,
            };
            app.config.gpu_meter_adapter = choice;
            crate::system::set_gpu_selection(app.config.gpu_meter_adapter.as_deref());
            app.mark_config_dirty();
            app.save_config();
            app.dialog = DialogState::Setup {
                selected: SetupItem::GpuMeterAdapter.index(),
            };
        }
        other => {
            if let DialogState::GpuSelect { ref mut index, .. } = app.dialog {
                handle_list_nav(index, len, other);
            }
        }
    }
    false
}

fn handle_command_wrap_keys(app: &mut App, key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('w') => {
            app.dialog = DialogState::None;
        }
        _ => {
            if let DialogState::CommandWrap { ref mut scroll, .. } = app.dialog {
                handle_scroll_keys(scroll, key.code);
            }
        }
    }
    false
}

fn handle_column_config_keys(app: &mut App, key: KeyEvent) -> bool {
    if !matches!(app.dialog, DialogState::ColumnConfig { .. }) {
        return false;
    }
    let all_columns = SortColumn::all();

    match key.code {
        KeyCode::Esc => {
            app.dialog = DialogState::Setup {
                selected: SetupItem::ConfigureColumns.index(),
            };
        }
        KeyCode::Up | KeyCode::Char('k') => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                // Shift+Up: Move column up in order
                if let DialogState::ColumnConfig { index } = app.dialog
                    && let Some(col) = all_columns.get(index)
                {
                    let col_name = col.name().to_string();
                    if app.move_column_up_in_active_tab(&col_name) {
                        app.save_config();
                    }
                }
            } else {
                // Regular Up: Navigate
                if let DialogState::ColumnConfig { ref mut index } = app.dialog
                    && *index > 0
                {
                    *index -= 1;
                }
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                // Shift+Down: Move column down in order
                if let DialogState::ColumnConfig { index } = app.dialog
                    && let Some(col) = all_columns.get(index)
                {
                    let col_name = col.name().to_string();
                    if app.move_column_down_in_active_tab(&col_name) {
                        app.save_config();
                    }
                }
            } else {
                // Regular Down: Navigate
                if let DialogState::ColumnConfig { ref mut index } = app.dialog
                    && *index < all_columns.len() - 1
                {
                    *index += 1;
                }
            }
        }
        KeyCode::Char(' ') | KeyCode::Enter => {
            // Toggle column visibility in active tab
            if let DialogState::ColumnConfig { index } = app.dialog
                && let Some(col) = all_columns.get(index)
            {
                let col_name = col.name().to_string();
                if app.toggle_column_in_active_tab(&col_name) {
                    app.save_config();
                }
            }
        }
        // Home/End/PgUp/PgDn (Up/Down/j/k are handled above with Shift-reorder).
        // The two trailing footer rows aren't selectable, so the navigable
        // length is just the column count.
        other => {
            if let DialogState::ColumnConfig { ref mut index } = app.dialog {
                handle_list_nav(index, all_columns.len(), other);
            }
        }
    }
    false
}

fn handle_affinity_keys(app: &mut App, key: KeyEvent) -> bool {
    if !matches!(app.dialog, DialogState::Affinity { .. }) {
        return false;
    }
    let cpu_count = app.system_metrics.cpu.core_usage.len().min(64);

    match key.code {
        KeyCode::Esc | KeyCode::Char('q') => {
            app.dialog = DialogState::None;
        }
        KeyCode::Char(' ') => {
            // Toggle CPU in affinity mask
            if let DialogState::Affinity {
                ref mut mask,
                ref selected,
                ..
            } = app.dialog
            {
                if *selected >= 64 {
                    return false;
                }
                let bit = 1u64 << *selected;
                *mask ^= bit;
            }
        }
        KeyCode::Enter => {
            // Apply affinity
            app.apply_affinity();
            app.dialog = DialogState::None;
        }
        KeyCode::Char('a') => {
            // Select all CPUs (safe for 64+ CPU systems)
            if let DialogState::Affinity { ref mut mask, .. } = app.dialog {
                *mask = if cpu_count >= 64 {
                    u64::MAX
                } else {
                    (1u64 << cpu_count) - 1
                };
            }
        }
        KeyCode::Char('n') => {
            // Select no CPUs (will be invalid, but user might want to start fresh)
            if let DialogState::Affinity { ref mut mask, .. } = app.dialog {
                *mask = 0;
            }
        }
        // Up/Down/j/k/PgUp/PgDn/Home/End move the CPU selection.
        other => {
            if let DialogState::Affinity {
                ref mut selected, ..
            } = app.dialog
            {
                handle_list_nav(selected, cpu_count, other);
            }
        }
    }
    false
}

/// Handle mouse events with unified element detection
pub fn handle_mouse_event(app: &mut App, mouse: MouseEvent) -> bool {
    use crate::app::UIAction;
    use std::time::Instant;

    let x = mouse.column;
    let y = mouse.row;

    if matches!(mouse.kind, MouseEventKind::Down(_)) {
        app.cancel_pending_user_select();
    }

    // Footer keys must win over a modal's outside-click behavior, then use the
    // same contextual dispatch as the keyboard (e.g. F3 means Next in Search).
    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left))
        && let Some(crate::app::UIElement::FunctionKey(key)) = app.ui_bounds.element_at(x, y)
        && (app.last_error.is_none() || key == 10)
    {
        return handle_key_event(app, KeyEvent::new(KeyCode::F(key), mouse.modifiers));
    }

    if app.last_error.is_some() {
        app.sync_error_scroll();
        match mouse.kind {
            MouseEventKind::ScrollUp => app.error_scroll = app.error_scroll.saturating_sub(1),
            MouseEventKind::ScrollDown => app.error_scroll = app.error_scroll.saturating_add(1),
            MouseEventKind::Down(_) => app.clear_error(),
            _ => {}
        }
        return false;
    }

    // Check if we're in a dialog/modal mode
    let is_in_dialog = !matches!(app.dialog, DialogState::None);

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            // Double-click detection (shared by the dialog and main-screen paths).
            let now = Instant::now();
            let is_double_click = if let (Some(last_pos), Some(last_time)) =
                (app.last_click_pos, app.last_click_time)
            {
                let same_position = last_pos == (x, y);
                let within_threshold =
                    now.duration_since(last_time).as_millis() < app.double_click_ms as u128;
                same_position && within_threshold
            } else {
                false
            };

            // Update click tracking
            app.last_click_pos = Some((x, y));
            app.last_click_time = Some(now);
            if is_double_click {
                // Clear for the next potential double-click sequence
                app.last_click_pos = None;
                app.last_click_time = None;
            }

            // Dialogs route through the unified click handler.
            if is_in_dialog {
                return handle_dialog_click(app, x, y, is_double_click);
            }

            let action = if is_double_click {
                UIAction::DoubleClick
            } else {
                UIAction::Click
            };

            return handle_element_action(app, x, y, action);
        }
        MouseEventKind::Down(MouseButton::Right) => {
            // Right-click in dialog mode closes the dialog (like Escape)
            if is_in_dialog {
                app.cancel_dialog();
                return false;
            }
            return handle_element_action(app, x, y, UIAction::RightClick);
        }
        MouseEventKind::Down(MouseButton::Middle) => {
            if is_in_dialog {
                return false;
            }
            return handle_element_action(app, x, y, UIAction::MiddleClick);
        }
        MouseEventKind::ScrollUp => {
            if is_in_dialog {
                // Scroll a text dialog, otherwise move a list dialog's selection.
                if !scroll_dialog_content(app, true) {
                    move_dialog_selection(app, false);
                }
            } else {
                app.select_up();
                app.select_up();
                app.select_up();
            }
        }
        MouseEventKind::ScrollDown => {
            if is_in_dialog {
                if !scroll_dialog_content(app, false) {
                    move_dialog_selection(app, true);
                }
            } else {
                app.select_down();
                app.select_down();
                app.select_down();
            }
        }
        _ => {}
    }
    false
}

/// True if `(x, y)` lies within `r` (inclusive of its top-left, exclusive of
/// its bottom-right edge).
fn rect_contains(r: crate::terminal::Rect, x: u16, y: u16) -> bool {
    x >= r.x && x < r.x.saturating_add(r.width) && y >= r.y && y < r.y.saturating_add(r.height)
}

/// The number of navigable (selectable) rows in the active list dialog, or 0
/// for dialogs without a selection. Excludes pinned header/footer rows.
fn dialog_nav_len(app: &App) -> usize {
    match &app.dialog {
        DialogState::SortSelect { .. } | DialogState::ColumnConfig { .. } => {
            SortColumn::all().len()
        }
        DialogState::Setup { .. } => SetupEntry::ALL.len(),
        DialogState::Priority { .. } => crate::app::WindowsPriorityClass::all().len(),
        DialogState::UserSelect { users, .. } => users.len() + 1,
        DialogState::Language { .. } => LANGUAGES.len(),
        DialogState::ColorScheme { .. } => crate::ui::colors::ColorScheme::all().len(),
        DialogState::GpuSelect { names, .. } => names.len() + 1, // +1 for Auto
        DialogState::Affinity { .. } => app.system_metrics.cpu.core_usage.len().min(64),
        _ => 0,
    }
}

/// Mutable handle to the active list dialog's selection field, regardless of
/// whether the variant names it `index`, `selected`, or `class_index`.
fn dialog_selection_mut(dialog: &mut DialogState) -> Option<&mut usize> {
    match dialog {
        DialogState::SortSelect { index }
        | DialogState::ColorScheme { index }
        | DialogState::Language { index, .. }
        | DialogState::ColumnConfig { index }
        | DialogState::GpuSelect { index, .. }
        | DialogState::UserSelect { index, .. } => Some(index),
        DialogState::Setup { selected } | DialogState::Affinity { selected, .. } => Some(selected),
        DialogState::Priority { class_index, .. } => Some(class_index),
        _ => None,
    }
}

/// Scroll a text/content dialog by 3 lines. Returns true if the active dialog
/// was a scrollable text dialog (so the caller can fall back to list selection).
fn scroll_dialog_content(app: &mut App, up: bool) -> bool {
    match &mut app.dialog {
        DialogState::Help { scroll }
        | DialogState::Environment { scroll, .. }
        | DialogState::CommandWrap { scroll, .. }
        | DialogState::ProcessInfo { scroll, .. } => {
            // Clamped to content length at render time.
            *scroll = if up {
                scroll.saturating_sub(3)
            } else {
                scroll.saturating_add(3)
            };
            true
        }
        _ => false,
    }
}

/// Move the active list dialog's selection by 3, clamped to its navigable range.
fn move_dialog_selection(app: &mut App, down: bool) {
    if let DialogState::Setup { ref mut selected } = app.dialog {
        for _ in 0..3 {
            let next = if down {
                SetupEntry::ALL
                    .iter()
                    .enumerate()
                    .skip(selected.saturating_add(1))
                    .find(|(_, entry)| matches!(entry, SetupEntry::Item(_)))
            } else {
                SetupEntry::ALL
                    .iter()
                    .enumerate()
                    .take(*selected)
                    .rfind(|(_, entry)| matches!(entry, SetupEntry::Item(_)))
            };
            if let Some((index, _)) = next {
                *selected = index;
            }
        }
        return;
    }
    let last = dialog_nav_len(app).saturating_sub(1);
    if let Some(sel) = dialog_selection_mut(&mut app.dialog) {
        *sel = if down {
            (*sel + 3).min(last)
        } else {
            sel.saturating_sub(3)
        };
    }
}

/// Unified left-click handling for any open dialog. Confirmation dialogs require
/// an explicit double-click inside the dialog body; otherwise a click outside
/// the dialog closes it, a click on the border is ignored, and a click on a
/// selectable list row selects it (a double-click also activates it, as if Enter
/// were pressed).
fn handle_dialog_click(app: &mut App, x: u16, y: u16, double: bool) -> bool {
    // Hit-test dialog geometry before any modal action. Destructive dialogs must
    // not treat outside/blank clicks as confirmation.
    let Some(area) = app.dialog_area else {
        app.cancel_dialog();
        return false;
    };
    if !rect_contains(area, x, y) {
        app.cancel_dialog();
        return false;
    }

    // Inside the border but on it (or on a content/scrollable dialog): do nothing.
    let Some(inner) = app.dialog_inner else {
        return false;
    };
    if !rect_contains(inner, x, y) {
        return false;
    }

    // Confirmation-style dialogs: only a double-click on the explicit
    // confirmation row confirms.
    // Keyboard Enter/Y remains the normal single-action confirmation path.
    if let DialogState::Kill { .. } = app.dialog {
        if !double || kill_confirmation_row(app, inner) != Some(y) {
            return false;
        }
        app.kill_target_process();
        app.dialog = DialogState::None;
        return false;
    }

    // Map the clicked row to a selectable item. Header rows (above) and footer
    // rows (below the visible selectable rows) aren't selectable.
    let row = (y - inner.y) as usize;
    if row < app.dialog_header_rows {
        return false;
    }
    let scroll_row = row - app.dialog_header_rows;
    if scroll_row >= app.dialog_scroll_rows {
        return false;
    }
    let nav_value = app.dialog_list_offset + scroll_row;

    if !select_dialog_row(app, nav_value) {
        return false; // clicked a blank/footer row — no selectable item there
    }

    // Single click selects only; double-click also activates (like Enter).
    if double {
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::empty());
        return handle_key_event(app, enter);
    }
    false
}

fn kill_confirmation_row(app: &App, inner: crate::terminal::Rect) -> Option<u16> {
    let DialogState::Kill { request } = &app.dialog else {
        return None;
    };
    let tagged_count = request.tagged_count();
    let confirm_index = if tagged_count > 0 {
        let listed = if tagged_count > 8 { 9 } else { tagged_count };
        3 + listed
    } else {
        6
    };
    let row = inner.y.saturating_add(confirm_index as u16);
    (row < inner.y.saturating_add(inner.height)).then_some(row)
}

/// Set the active list dialog's selection to `nav_value` if it is within the
/// navigable range. Returns true if a selectable row was set.
fn select_dialog_row(app: &mut App, nav_value: usize) -> bool {
    let len = dialog_nav_len(app);
    if nav_value >= len {
        return false;
    }
    // Prevent selecting a Section header row in the Setup dialog
    if matches!(app.dialog, DialogState::Setup { .. })
        && matches!(SetupEntry::ALL.get(nav_value), Some(SetupEntry::Section(_)))
    {
        return false;
    }
    if let Some(sel) = dialog_selection_mut(&mut app.dialog) {
        *sel = nav_value;
        true
    } else {
        false
    }
}

/// Handle an action on a UI element at the given position
fn handle_element_action(app: &mut App, x: u16, y: u16, action: crate::app::UIAction) -> bool {
    use crate::app::{UIAction, UIElement};

    // Get the element at this position
    let element = app.ui_bounds.element_at(x, y);

    // For process rows, fill in the actual PID
    let element = match element {
        Some(UIElement::ProcessRow { index, .. }) => {
            let actual_index = app.scroll_offset + index;
            app.displayed(actual_index)
                .map(|process| UIElement::ProcessRow {
                    index,
                    pid: process.pid,
                })
        }
        other => other,
    };

    // Handle the action based on element type
    if let Some(element) = element {
        match (&element, action) {
            // Meter clicks cycle the meter mode. A double-click's second
            // click cycles again so rapid clicking advances every click.
            // CPU meter click - cycle meter mode
            (UIElement::CpuMeter(_), UIAction::Click | UIAction::DoubleClick) => {
                app.config.cpu_meter_mode = app.config.cpu_meter_mode.next();
                app.mark_config_dirty();
            }

            // Memory meter click - cycle meter mode
            (UIElement::MemoryMeter, UIAction::Click | UIAction::DoubleClick) => {
                app.config.memory_meter_mode = app.config.memory_meter_mode.next();
                app.mark_config_dirty();
            }

            // Swap meter click - cycle meter mode (shares with memory)
            (UIElement::SwapMeter, UIAction::Click | UIAction::DoubleClick) => {
                app.config.memory_meter_mode = app.config.memory_meter_mode.next();
                app.mark_config_dirty();
            }

            // GPU meter click - cycle meter mode
            (UIElement::GpuMeter, UIAction::Click | UIAction::DoubleClick) => {
                app.config.gpu_meter_mode = app.config.gpu_meter_mode.next();
                app.mark_config_dirty();
            }

            // NPU meter click - cycle meter mode
            (UIElement::NpuMeter, UIAction::Click | UIAction::DoubleClick) => {
                app.config.npu_meter_mode = app.config.npu_meter_mode.next();
                app.mark_config_dirty();
            }

            // Column header clicks - sort (respecting default_ascending and double-clicks)
            (UIElement::ColumnHeader(col), UIAction::Click | UIAction::DoubleClick) => {
                app.set_sort_column(*col);
            }

            // Process row single click - select
            (UIElement::ProcessRow { index, .. }, UIAction::Click) => {
                let actual_index = app.scroll_offset + index;
                if actual_index < app.displayed_len() {
                    app.follow_pid = None;
                    app.selected_index = actual_index;
                }
            }

            // Process row double click - open process info, or toggle tag branch in tree mode
            (UIElement::ProcessRow { index, pid: _ }, UIAction::DoubleClick) => {
                let actual_index = app.scroll_offset + index;
                if actual_index < app.displayed_len() {
                    app.follow_pid = None;
                    app.selected_index = actual_index;
                    if app.tree_view {
                        // In tree mode, double-click toggles tag for entire branch
                        if let Some(identity) = app.selected_process().map(|p| p.identity()) {
                            app.toggle_tag_branch(identity);
                        }
                    } else {
                        // In normal mode, open process info dialog
                        app.enter_process_info_mode();
                    }
                }
            }

            // Process row right click - tag process
            (UIElement::ProcessRow { index, pid: _ }, UIAction::RightClick) => {
                let actual_index = app.scroll_offset + index;
                if actual_index < app.displayed_len() {
                    app.selected_index = actual_index;
                    // Toggle tag on the process
                    app.toggle_tag();
                }
            }

            // Process row middle click - kill process
            (UIElement::ProcessRow { index, pid: _ }, UIAction::MiddleClick) => {
                let actual_index = app.scroll_offset + index;
                if actual_index < app.displayed_len() {
                    app.selected_index = actual_index;
                    // Open kill dialog
                    app.enter_kill_mode();
                }
            }

            // Screen tab click - switch tab
            (UIElement::ScreenTab(tab_index), UIAction::Click | UIAction::DoubleClick) => {
                if *tab_index != app.active_tab {
                    // Save current tab state
                    if let Some(tab) = app.screen_tabs.get_mut(app.active_tab) {
                        tab.sort_column = app.sort_column;
                        tab.sort_ascending = app.sort_ascending;
                    }
                    app.active_tab = *tab_index;
                    app.apply_active_tab();
                }
            }

            // Function key click - trigger the key
            (UIElement::FunctionKey(key), UIAction::Click) => {
                return app.handle_function_key(*key);
            }

            // Header blank-area double-click deliberately does nothing:
            // hiding the header on a double-click was too easy to trigger
            // accidentally and left no visible way back (issue #28). Use `#`
            // (or Enter with header focus) to toggle the header.

            // Footer area double-click - open setup
            (UIElement::Footer, UIAction::DoubleClick) => {
                app.dialog = DialogState::Setup {
                    selected: SetupItem::first_navigable_index(),
                };
            }

            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{UIAction, UIElement, UIRegion};
    use crate::config::{Config, MeterMode};

    fn test_app() -> App {
        App::new(Config::default())
    }

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::empty())
    }

    #[test]
    fn hash_toggles_header_and_hints_recovery() {
        let mut app = test_app();
        assert!(app.show_header);

        let hash = KeyEvent::new(KeyCode::Char('#'), KeyModifiers::empty());
        assert!(!handle_key_event(&mut app, hash));
        assert!(!app.show_header);
        let (msg, _) = app.status_message.as_ref().expect("recovery hint expected");
        assert!(msg.contains('#'), "hint must mention the # key: {msg}");

        assert!(!handle_key_event(&mut app, hash));
        assert!(app.show_header);
    }

    #[test]
    fn meter_clicks_cycle_without_hiding() {
        let mut app = test_app();
        app.ui_bounds
            .add_region(UIRegion::new(UIElement::CpuMeter(Some(0)), 0, 0, 20, 1));

        // Four clicks wrap the whole cycle; Hidden must never appear because
        // a hidden meter loses its click region and can't be clicked back
        // (issue #28).
        let mut seen = Vec::new();
        for _ in 0..4 {
            handle_element_action(&mut app, 1, 0, UIAction::Click);
            seen.push(app.config.cpu_meter_mode);
        }
        assert_eq!(
            seen,
            vec![
                MeterMode::Text,
                MeterMode::Graph,
                MeterMode::Bar,
                MeterMode::Text
            ]
        );
        // Cycling defers the write instead of saving per click.
        assert!(app.config_dirty);
    }

    #[test]
    fn header_double_click_no_longer_hides() {
        let mut app = test_app();
        // Make the blank header area hit-test as UIElement::Header.
        app.ui_bounds.header_y_end = 5;

        handle_element_action(&mut app, 2, 2, UIAction::DoubleClick);
        assert!(app.show_header, "double-click must not hide the header");
    }

    #[test]
    fn setup_meter_mode_change_forces_visibility() {
        // A user stranded with hidden meters (mode Hidden, show flag false,
        // header toggled off) changes the mode in F2 Setup — the result must
        // actually appear, not stay suppressed by the other two flags.
        let mut app = test_app();
        app.show_header = false;
        app.config.show_cpu_meters = false;
        app.config.cpu_meter_mode = MeterMode::Hidden;

        let cpu_row = SetupItem::CpuMeterMode.index();
        app.dialog = DialogState::Setup { selected: cpu_row };
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::empty());
        assert!(!handle_key_event(&mut app, enter));

        assert_eq!(app.config.cpu_meter_mode, MeterMode::Bar); // Hidden -> Bar
        assert!(app.config.show_cpu_meters);
        assert!(app.show_header);
    }

    #[test]
    fn real_double_click_on_meter_never_hides_anything() {
        let mut app = test_app();
        app.ui_bounds.header_y_end = 6;
        app.ui_bounds
            .add_region(UIRegion::new(UIElement::CpuMeter(Some(0)), 0, 0, 20, 1));

        // Real double-click: two left-downs at the same spot within the
        // threshold, through the full mouse path (detection included).
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 0,
            modifiers: KeyModifiers::empty(),
        };
        handle_mouse_event(&mut app, click);
        handle_mouse_event(&mut app, click);

        assert!(app.show_header, "double-click must not hide the header");
        // Bar -> Text (first click) -> Graph (second click); never Hidden.
        assert_eq!(app.config.cpu_meter_mode, MeterMode::Graph);

        // Double-click on blank header space is inert too.
        let blank = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 15,
            row: 4,
            modifiers: KeyModifiers::empty(),
        };
        handle_mouse_event(&mut app, blank);
        handle_mouse_event(&mut app, blank);
        assert!(app.show_header);
        assert_eq!(app.config.cpu_meter_mode, MeterMode::Graph);
    }

    #[test]
    fn ctrl_l_requests_full_redraw_without_collecting() {
        // Issue #100: Ctrl+L repaints the terminal; it must not run a
        // collection on the UI thread (which skewed the collector's CPU%).
        let mut app = test_app();
        assert!(!app.full_redraw_requested);
        let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
        assert!(!handle_key_event(&mut app, ctrl_l));
        assert!(app.full_redraw_requested);
        assert!(app.processes.is_empty());
        assert!(!app.needs_process_update);
    }

    #[test]
    fn global_f10_and_mouse_footer_f10_both_quit() {
        let mut app = test_app();
        app.dialog = DialogState::Help { scroll: 0 };
        assert!(handle_key_event(&mut app, press(KeyCode::F(10))));

        app.ui_bounds.add_function_key(10, 0, 0, 8);
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 1,
            row: 0,
            modifiers: KeyModifiers::empty(),
        };
        assert!(handle_mouse_event(&mut app, click));
    }

    #[test]
    fn shared_f6_dispatch_preselects_active_sort() {
        let mut app = test_app();
        app.sort_column = SortColumn::Mem;
        assert!(!handle_key_event(&mut app, press(KeyCode::F(6))));
        let DialogState::SortSelect { index } = app.dialog else {
            panic!("expected sort dialog");
        };
        assert_eq!(SortColumn::all()[index], SortColumn::Mem);
    }

    #[test]
    fn gpu_selector_returns_to_its_setup_row() {
        let mut app = test_app();
        app.dialog = DialogState::GpuSelect {
            index: 0,
            names: Vec::new(),
        };
        assert!(!handle_key_event(&mut app, press(KeyCode::Esc)));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected }
                if selected == SetupItem::GpuMeterAdapter.index()
        ));
        assert_ne!(
            SetupItem::GpuMeterAdapter.index(),
            SetupItem::ResetAllSettings.index()
        );
    }

    #[test]
    fn another_command_cancels_pending_user_picker() {
        let mut app = test_app();
        app.enter_user_select_mode();
        assert!(app.canonical_enrichment_requirements().user);

        assert!(!handle_key_event(&mut app, press(KeyCode::F(1))));
        assert!(matches!(app.dialog, DialogState::Help { .. }));
        assert!(!app.canonical_enrichment_requirements().user);
    }

    #[test]
    fn escape_rolls_back_live_search_and_filter_edits() {
        let mut app = test_app();
        app.search_string = "before".to_string();
        app.search_string_lower = "before".to_string();
        app.start_search();
        app.input_char('x');
        app.apply_search();
        assert_eq!(app.search_string, "beforex");
        assert!(!handle_key_event(&mut app, press(KeyCode::Esc)));
        assert_eq!(app.search_string, "before");

        app.set_filter("old");
        app.start_filter();
        app.input_char('x');
        app.apply_filter();
        assert_eq!(app.filter_string, "oldx");
        assert!(!handle_key_event(&mut app, press(KeyCode::Esc)));
        assert_eq!(app.filter_string, "old");
    }

    #[test]
    fn setup_mutations_are_marked_dirty_immediately() {
        let mut app = test_app();
        app.dialog = DialogState::Setup {
            selected: SetupItem::ConfirmKill.index(),
        };
        assert!(!handle_key_event(&mut app, press(KeyCode::Enter)));
        assert!(app.config_dirty);
    }

    #[test]
    fn key_releases_and_modifier_presses_are_noops() {
        use crossterm::event::ModifierKeyCode;

        let app = test_app();
        // The Windows backend delivers a release for every mapped key.
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('q'),
            KeyModifiers::empty(),
            KeyEventKind::Release,
        );
        assert!(is_noop_key_event(&app, &release));
        // A bare modifier press carries no actionable code.
        let shift = KeyEvent::new(
            KeyCode::Modifier(ModifierKeyCode::LeftShift),
            KeyModifiers::SHIFT,
        );
        assert!(is_noop_key_event(&app, &shift));
        // Real presses are never suppressed.
        assert!(!is_noop_key_event(&app, &press(KeyCode::Char('q'))));
    }

    #[test]
    fn noop_classification_yields_to_error_banner_clearing() {
        use crossterm::event::ModifierKeyCode;

        let mut app = test_app();
        app.last_error = Some(("boom".to_string(), std::time::Instant::now()));
        // Any press clears the banner, so it must still redraw.
        assert!(!is_noop_key_event(
            &app,
            &KeyEvent::new(
                KeyCode::Modifier(ModifierKeyCode::RightShift),
                KeyModifiers::empty()
            )
        ));
        let moved = MouseEvent {
            kind: MouseEventKind::Moved,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::empty(),
        };
        assert!(!is_noop_mouse_event(&app, &moved));

        app.clear_error();
        assert!(is_noop_mouse_event(&app, &moved));
    }

    #[test]
    fn mouse_moves_and_releases_are_noops_but_scrolls_are_not() {
        use crossterm::event::{MouseButton as MButton, MouseEventKind as MEventKind};

        let app = test_app();
        let event = |kind| MouseEvent {
            kind,
            column: 3,
            row: 4,
            modifiers: KeyModifiers::empty(),
        };
        assert!(is_noop_mouse_event(&app, &event(MEventKind::Moved)));
        assert!(is_noop_mouse_event(
            &app,
            &event(MEventKind::Up(MButton::Left))
        ));
        assert!(is_noop_mouse_event(
            &app,
            &event(MEventKind::Drag(MButton::Left))
        ));
        assert!(!is_noop_mouse_event(&app, &event(MEventKind::ScrollDown)));
        assert!(!is_noop_mouse_event(
            &app,
            &event(MEventKind::Down(MButton::Left))
        ));
    }

    #[test]
    fn modifier_press_keeps_pending_user_picker_alive() {
        use crossterm::event::ModifierKeyCode;

        let mut app = test_app();
        // No owner data yet, so 'u' defers the picker and announces it.
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('u'))));
        let loading = Some("Loading process owners...");
        assert_eq!(
            app.status_message.as_ref().map(|(m, _)| m.as_str()),
            loading
        );

        // A modifier-only press is not a command: it must neither cancel the
        // request nor clear its status line.
        let shift = KeyEvent::new(
            KeyCode::Modifier(ModifierKeyCode::LeftShift),
            KeyModifiers::empty(),
        );
        assert!(is_noop_key_event(&app, &shift));
        handle_key_event(&mut app, shift);
        assert_eq!(
            app.status_message.as_ref().map(|(m, _)| m.as_str()),
            loading
        );

        // ...while any real key still cancels it (existing behavior).
        handle_key_event(&mut app, press(KeyCode::F(1)));
        assert_ne!(
            app.status_message.as_ref().map(|(m, _)| m.as_str()),
            loading
        );
    }

    #[test]
    fn setup_navigation_skips_section_headers() {
        let mut app = test_app();
        // Start on ColorScheme (last item before Process Display section header)
        app.dialog = DialogState::Setup {
            selected: SetupItem::ColorScheme.index(),
        };

        // Moving Down must skip the "Process Display" section header and land on TreeView
        handle_key_event(&mut app, press(KeyCode::Down));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::TreeView.index()
        ));

        // Moving Up must skip the section header and land back on ColorScheme
        handle_key_event(&mut app, press(KeyCode::Up));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::ColorScheme.index()
        ));

        // Home key jumps to first navigable item (RefreshRate, index 1, not section header 0)
        handle_key_event(&mut app, press(KeyCode::Home));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::RefreshRate.index()
        ));

        // Moving Up from first item wraps around to last item (ResetAllSettings)
        handle_key_event(&mut app, press(KeyCode::Up));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::ResetAllSettings.index()
        ));

        // Moving Down from last item wraps around to first item (RefreshRate)
        handle_key_event(&mut app, press(KeyCode::Down));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::RefreshRate.index()
        ));

        // End key jumps to last item
        handle_key_event(&mut app, press(KeyCode::End));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::ResetAllSettings.index()
        ));
    }

    #[test]
    fn setup_mouse_click_rejects_section_headers() {
        let mut app = test_app();
        app.dialog = DialogState::Setup {
            selected: SetupItem::RefreshRate.index(),
        };

        // Attempting to select row 0 (Section header "General") must be rejected
        assert!(!select_dialog_row(&mut app, 0));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::RefreshRate.index()
        ));

        // Selecting row 2 (AutoUpdate) must succeed
        assert!(select_dialog_row(&mut app, SetupItem::AutoUpdate.index()));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::AutoUpdate.index()
        ));
    }

    #[test]
    fn setup_mouse_wheel_skips_sections_and_clamps_at_endpoints() {
        let items: Vec<_> = SetupEntry::ALL
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| matches!(entry, SetupEntry::Item(_)).then_some(index))
            .collect();
        let mut app = test_app();
        for (position, &selected) in items.iter().enumerate() {
            for down in [false, true] {
                app.dialog = DialogState::Setup { selected };
                let wheel = MouseEvent {
                    kind: if down {
                        MouseEventKind::ScrollDown
                    } else {
                        MouseEventKind::ScrollUp
                    },
                    column: 0,
                    row: 0,
                    modifiers: KeyModifiers::empty(),
                };
                handle_mouse_event(&mut app, wheel);
                let expected_position = if down {
                    (position + 3).min(items.len() - 1)
                } else {
                    position.saturating_sub(3)
                };
                assert!(matches!(app.dialog, DialogState::Setup { selected }
                    if selected == items[expected_position]));
            }
        }

        app.dialog = DialogState::Setup {
            selected: SetupItem::RefreshRate.index(),
        };
        move_dialog_selection(&mut app, false);
        let before = app.config.refresh_rate_ms;
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert_ne!(app.config.refresh_rate_ms, before);
    }

    #[test]
    fn setup_auto_update_toggle() {
        let mut app = test_app();
        assert!(app.config.auto_update);

        app.dialog = DialogState::Setup {
            selected: SetupItem::AutoUpdate.index(),
        };

        // Pressing Enter toggles auto_update to false
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(!app.config.auto_update);
        assert!(app.config_dirty);

        // Pressing Space toggles it back to true
        handle_key_event(&mut app, press(KeyCode::Char(' ')));
        assert!(app.config.auto_update);

        // Pressing Right toggles it
        handle_key_event(&mut app, press(KeyCode::Right));
        assert!(!app.config.auto_update);

        // Pressing Left toggles it
        handle_key_event(&mut app, press(KeyCode::Left));
        assert!(app.config.auto_update);
    }

    #[test]
    fn setup_mouse_and_basename_toggles() {
        let mut app = test_app();
        assert!(app.config.mouse_enabled);
        assert!(!app.config.highlight_basename);

        // Toggle MouseEnabled
        app.dialog = DialogState::Setup {
            selected: SetupItem::MouseEnabled.index(),
        };
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(!app.config.mouse_enabled);
        handle_key_event(&mut app, press(KeyCode::Right));
        assert!(app.config.mouse_enabled);

        // Toggle HighlightBasename
        app.dialog = DialogState::Setup {
            selected: SetupItem::HighlightBasename.index(),
        };
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(app.config.highlight_basename);
        handle_key_event(&mut app, press(KeyCode::Left));
        assert!(!app.config.highlight_basename);
    }

    #[test]
    fn setup_reset_settings_confirm_and_cancel() {
        let mut app = test_app();
        app.config.refresh_rate_ms = 5000;
        app.dialog = DialogState::Setup {
            selected: SetupItem::ResetAllSettings.index(),
        };

        // Pressing Enter opens ConfirmReset dialog rather than immediately resetting
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(matches!(app.dialog, DialogState::ConfirmReset));
        assert_eq!(app.config.refresh_rate_ms, 5000);

        // Pressing 'n' cancels and returns to Setup on ResetAllSettings
        handle_key_event(&mut app, press(KeyCode::Char('n')));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::ResetAllSettings.index()
        ));
        assert_eq!(app.config.refresh_rate_ms, 5000);

        // Open confirm again and press Esc to cancel
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(matches!(app.dialog, DialogState::ConfirmReset));
        handle_key_event(&mut app, press(KeyCode::Esc));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::ResetAllSettings.index()
        ));

        // Open confirm again and press 'y' to confirm reset
        handle_key_event(&mut app, press(KeyCode::Enter));
        assert!(matches!(app.dialog, DialogState::ConfirmReset));
        handle_key_event(&mut app, press(KeyCode::Char('y')));
        assert!(matches!(
            app.dialog,
            DialogState::Setup { selected } if selected == SetupItem::first_navigable_index()
        ));
        assert_eq!(
            app.config.refresh_rate_ms,
            Config::default().refresh_rate_ms
        );
    }

    #[test]
    fn normal_keys_search_prev_and_esc_clear() {
        let mut app = test_app();
        app.search_string = "test".to_string();
        app.search_string_lower = "test".to_string();

        // Esc clears search string in normal mode
        handle_key_event(&mut app, press(KeyCode::Esc));
        assert!(app.search_string.is_empty());
        assert!(app.search_string_lower.is_empty());

        // Shift+F3 triggers find_prev without error
        let shift_f3 = KeyEvent::new(KeyCode::F(3), KeyModifiers::SHIFT);
        assert!(!handle_key_event(&mut app, shift_f3));
    }

    #[test]
    fn normal_keys_process_actions_dispatch() {
        let mut app = test_app();
        // Efficiency mode toggle
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('e'))));
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('E'))));

        // Open file location
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('o'))));
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('O'))));

        // Copy path / PID to clipboard
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('y'))));
        assert!(!handle_key_event(&mut app, press(KeyCode::Char('Y'))));
    }
}
