//! The UI in a downloaded language. Chinese characters take two cells, so
//! these check that text is measured in cells: borders stay straight, columns
//! line up, clicks land on the right label and no instruction is cut off.

use std::time::{Duration, Instant};

use htop_win::app::{App, DialogState, SetupItem, SortColumn, UIElement};
use htop_win::config::Config;
use htop_win::data::SystemSnapshot;
use htop_win::i18n::{EN, LANGUAGES, Language, Strings, pack};
use htop_win::system::{
    CpuInfo, GpuInfo, ProcessArch, ProcessEnrichmentRequirements, ProcessInfo, SystemMetrics,
};
use htop_win::terminal::{Buffer, Frame, Rect};

const SIZES: [(u16, u16); 3] = [(80, 24), (100, 30), (160, 50)];

fn chinese() -> &'static Strings {
    pack::parse(include_bytes!("../lang/zh-Hans.json"))
        .unwrap()
        .strings
}

fn process(i: u32) -> ProcessInfo {
    let name = ["chrome.exe", "进程.exe"][i as usize % 2];
    ProcessInfo {
        pid: 0x7FF0_0000 + i * 4, // never a live PID
        parent_pid: 4,
        name: name.into(),
        exe_path: format!(r"C:\App\{name}").into(),
        command: format!(r"C:\App\{name}").into(),
        user: "alice".into(),
        status: b'?',
        cpu_percent: 1.0,
        mem_percent: 1.0,
        virtual_mem: 1 << 30,
        resident_mem: 1 << 28,
        shared_mem: 1 << 20,
        priority: 8,
        cpu_time: 10_000_000,
        thread_count: 3,
        start_time: 1_700_000_000,
        create_time_100ns: 133_000_000_000_000_000 + u64::from(i),
        handle_count: 10,
        io_read_bytes: 1,
        io_write_bytes: 1,
        io_read_rate: 1,
        io_write_rate: 1,
        gpu_percent: 0.0,
        gpu_memory: 0,
        npu_percent: 0.0,
        npu_memory: 0,
        name_lower: name.into(),
        command_lower: name.into(),
        user_lower: "alice".into(),
        efficiency_mode: false,
        is_elevated: false,
        arch: ProcessArch::Native,
        exe_updated: false,
        exe_deleted: false,
    }
}

fn app() -> App {
    let mut app = App::new(Config::default());
    let mut metrics = SystemMetrics::default();
    metrics.cpu = CpuInfo {
        core_usage: vec![10.0; 8],
        core_breakdown: Vec::new(),
    };
    drop(app.apply_snapshot(SystemSnapshot {
        metrics,
        processes: (0..30).map(process).collect(),
        refresh_duration: Duration::ZERO,
        enrichment: ProcessEnrichmentRequirements::visible(true),
        published_at: Instant::now(),
    }));
    app.update_displayed_processes();
    app.set_language(&LANGUAGES[1], chinese(), false);
    app
}

fn render(app: &mut App, (width, height): (u16, u16)) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    htop_win::ui::draw(&mut Frame::new(&mut buffer), app);
    buffer
}

/// The text from column `x` on, wide characters once.
fn text_from(buffer: &Buffer, x: u16, y: u16) -> String {
    (x..buffer.area.right())
        .filter_map(|x| buffer.get(x, y))
        .filter(|cell| !cell.is_continuation)
        .map(|cell| cell.symbol.as_str().to_string())
        .collect()
}

fn screen(buffer: &Buffer) -> String {
    (0..buffer.area.height)
        .map(|y| text_from(buffer, 0, y) + "\n")
        .collect()
}

/// The cell column where `text` starts in row `y`.
fn column_of(buffer: &Buffer, y: u16, text: &str) -> Option<u16> {
    (0..buffer.area.width).find(|&x| {
        buffer.get(x, y).is_some_and(|cell| !cell.is_continuation)
            && text_from(buffer, x, y).starts_with(text)
    })
}

#[test]
fn dialogs_keep_straight_borders_and_whole_titles() {
    let tr = chinese();
    type Open = fn(&mut App);
    let dialogs: [(&str, Open); 11] = [
        (tr.title_help, |app| {
            app.dialog = DialogState::Help { scroll: 0 }
        }),
        (tr.title_search, |app| app.start_search()),
        (tr.title_filter, |app| app.start_filter()),
        (tr.title_kill, |app| app.enter_kill_mode()),
        (tr.title_reset, |app| app.dialog = DialogState::ConfirmReset),
        (tr.title_setup, |app| {
            app.dialog = DialogState::Setup { selected: 1 }
        }),
        (tr.title_path, |app| app.enter_command_wrap_mode()),
        (tr.title_columns, |app| app.enter_column_config_mode()),
        (tr.title_affinity, |app| app.enter_affinity_mode()),
        (tr.title_colors, |app| {
            app.dialog = DialogState::ColorScheme { index: 0 }
        }),
        (tr.title_language, |app| app.enter_language_mode()),
    ];
    for size in SIZES {
        for (title, open) in &dialogs {
            let mut app = app();
            open(&mut app);
            let buffer = render(&mut app, size);
            let label = format!("{title} at {size:?}\n{}", screen(&buffer));
            let heading = format!("┌ {title} ");
            let (left, top) = (0..size.1)
                .find_map(|y| Some((column_of(&buffer, y, &heading)?, y)))
                .unwrap_or_else(|| panic!("no title: {label}"));
            let symbol = |x, y| buffer.get(x, y).unwrap().symbol.as_str().to_string();
            let right = (left..size.0).find(|&x| symbol(x, top) == "┐").unwrap();
            let bottom = (top..size.1).find(|&y| symbol(left, y) == "└").unwrap();
            assert_eq!(symbol(right, bottom), "┘", "{label}");
            for y in top + 1..bottom {
                assert_eq!(symbol(left, y), "│", "{label}");
                assert!(
                    ["│", "█", "░"].contains(&symbol(right, y).as_str()),
                    "{label}"
                );
            }
        }
    }
}

#[test]
fn confirmations_are_never_cut_off() {
    let tr = chinese();
    let actions = format!(
        "[Y/Enter] {}  [S] {}  [R] {}  [N/Esc] {}",
        tr.action_kill, tr.action_suspend, tr.action_resume, tr.action_cancel
    );
    for size in SIZES {
        let mut app = app();
        app.enter_kill_mode();
        let text = screen(&render(&mut app, size));
        assert!(text.contains(tr.kill_ask_one), "{text}");
        assert!(text.contains(&actions), "{text}");

        for process in &app.processes[..12] {
            app.tagged_pids.insert(process.identity());
        }
        app.enter_kill_mode();
        let text = screen(&render(&mut app, size));
        assert!(text.contains("强制终止已标记的 12 个进程？"), "{text}");
        assert!(text.contains(&actions), "{text}");

        app.dialog = DialogState::ConfirmReset;
        let text = screen(&render(&mut app, size));
        assert!(text.contains(tr.reset_ask), "{text}");
        assert!(text.contains(tr.reset_note), "{text}");

        app.tagged_pids.clear();
        app.enter_priority_mode(0);
        assert!(screen(&render(&mut app, size)).contains(tr.priority_hint));
    }
}

#[test]
fn setup_values_line_up() {
    let tr = chinese();
    let mut app = app();
    app.dialog = DialogState::Setup {
        selected: SetupItem::RefreshRate.index(),
    };
    let buffer = render(&mut app, (120, 50));
    let value_column = |label: &str, value: &str| {
        let y = (0..50)
            .find(|&y| column_of(&buffer, y, &format!("{label} ")).is_some())
            .unwrap_or_else(|| panic!("{label}\n{}", screen(&buffer)));
        let start = column_of(&buffer, y, label).unwrap();
        (start..120).find(|&x| {
            text_from(&buffer, x, y).starts_with(value)
                && buffer.get(x - 1, y).unwrap().symbol.as_str() == " "
        })
    };
    let expected = value_column(tr.setup_refresh_rate, "1500 ms");
    assert!(expected.is_some());
    assert_eq!(value_column(tr.setup_mouse, tr.yes), expected);
    assert_eq!(value_column(tr.setup_language, "简体中文"), expected);
    assert_eq!(value_column(tr.setup_irix_mode, tr.yes), expected);
    assert_eq!(value_column(tr.setup_cpu_meter, tr.mode_bar), expected);
}

#[test]
fn function_key_clicks_match_the_labels() {
    let tr = chinese();
    let labels = [
        tr.key_help,
        tr.key_setup,
        tr.key_search,
        tr.key_filter,
        tr.key_tree,
        tr.key_sort,
        tr.key_raise_priority,
        tr.key_lower_priority,
        tr.key_kill,
        tr.key_quit,
    ];
    let mut app = app();
    let buffer = render(&mut app, (120, 30));
    for (key, label) in (1u8..).zip(labels) {
        let text = format!("F{key}{label}");
        let (x, y) = (0..30)
            .find_map(|y| Some((column_of(&buffer, y, &text)?, y)))
            .unwrap_or_else(|| panic!("{text}\n{}", screen(&buffer)));
        assert_eq!(
            app.ui_bounds.element_at(x, y),
            Some(UIElement::FunctionKey(key))
        );
        // The last cell of the label too.
        let last = x + 1 + u8::from(key > 9) as u16 + label.chars().count() as u16 * 2;
        assert_eq!(
            app.ui_bounds.element_at(last, y),
            Some(UIElement::FunctionKey(key)),
            "{text}"
        );
    }
}

#[test]
fn the_hint_shows_until_a_language_is_set() {
    let windows = ["zh-CN".to_string(), "en-US".to_string()];
    let hint = LANGUAGES[1].hint;
    let shown = |app: &mut App| screen(&render(app, (100, 30))).contains(hint);

    let mut app = App::new(Config::default());
    app.start_language(None, &windows);
    assert!(std::ptr::eq(app.tr, &EN), "nothing changes by itself");
    assert!(shown(&mut app));
    app.set_language(&LANGUAGES[1], chinese(), false);
    assert!(!shown(&mut app));

    // English chosen earlier: Windows' language is no longer suggested.
    let mut app = App::new(Config {
        language: Some("en".into()),
        ..Config::default()
    });
    app.start_language(None, &windows);
    assert!(!shown(&mut app));

    // A saved language this version does not know: English, no hint, no error.
    let mut app = App::new(Config {
        language: Some("xx".into()),
        ..Config::default()
    });
    app.start_language(None, &windows);
    assert_eq!(app.language, Language::english());
    assert!(app.last_error.is_none());

    let mut app = App::new(Config::default());
    app.start_language(None, &["fr-FR".to_string(), "en-US".to_string()]);
    assert!(app.language_hint.is_none());
}

/// Every meter on, and processes in every state.
fn full_app() -> App {
    let mut app = app();
    let adapter = GpuInfo {
        name: "Adapter".into(),
        utilization: 40.0,
        mem_used: 1 << 30,
        mem_total: 8 << 30,
        dedicated_used: 1 << 30,
        dedicated_total: 8 << 30,
        shared_used: 0,
    };
    app.system_metrics.memory.total = 32 << 30;
    app.system_metrics.memory.used = 8 << 30;
    app.system_metrics.memory.swap_total = 8 << 30;
    app.system_metrics.gpu = Some(adapter.clone());
    app.system_metrics.npu = Some(adapter);
    app.system_metrics.battery_percent = Some(50.0);
    app.system_metrics.hostname = "host".into();
    app.config.show_battery = true;
    app.config.show_clock = true;
    app.config.show_network_io = true;
    app.config.show_disk_io = true;
    for (i, process) in app.processes.iter_mut().enumerate() {
        process.status = b"RSDIZT?"[i % 7];
        process.priority = [4, 6, 8, 10, 13, 24][i % 6];
        process.efficiency_mode = i % 2 == 0;
    }
    app
}

fn show_columns(app: &mut App, columns: &[SortColumn]) {
    app.screen_tabs[0].columns = columns.iter().map(|c| c.name().to_string()).collect();
    app.update_visible_columns_cache();
}

#[test]
fn the_main_screen_has_no_english_left() {
    // Names written the same way in Chinese, units, and this test's data.
    let expected = [
        "CPU", "GPU", "NPU", "PID", "I", "O", "s", "K", "M", "G", "T", "B", "d", "h", "m", "F",
        "chrome", "exe", "alice", "host",
    ];
    for name in SortColumn::all().chunks(9) {
        let mut app = full_app();
        show_columns(&mut app, name);
        let text = screen(&render(&mut app, (160, 50)));
        for word in text.split(|ch: char| !ch.is_ascii_alphabetic()) {
            assert!(
                word.is_empty() || expected.contains(&word),
                "{word:?} in\n{text}"
            );
        }
    }
}

#[test]
fn headings_are_whole_and_clickable_with_their_sort_arrow() {
    let tr = chinese();
    let mut layouts = vec![(120, app().cached_visible_columns.clone())];
    layouts.extend(
        SortColumn::all()
            .chunks(7)
            .map(|columns| (100, columns.to_vec())),
    );
    for (width, columns) in layouts {
        for &sorted in &columns {
            let mut app = full_app();
            show_columns(&mut app, &columns);
            app.sort_column = sorted;
            app.sort_ascending = false;
            let buffer = render(&mut app, (width, 40));
            let y = app.ui_bounds.column_header_y;
            let mut end = 0;
            for (&column, bounds) in columns.iter().zip(app.ui_bounds.columns.clone()) {
                let arrow = if column == sorted { "▼" } else { "" };
                let heading = format!("{}{arrow}", column.label(tr));
                assert!(
                    text_from(&buffer, bounds.x, y).starts_with(&heading),
                    "{heading} at {}\n{}",
                    bounds.x,
                    screen(&buffer)
                );
                assert!(bounds.x >= end, "columns overlap");
                end = bounds.x + bounds.width;
                for x in [bounds.x, end - 1] {
                    assert_eq!(app.ui_bounds.column_at_x(x), Some(column));
                }
            }
            assert!(end <= width);
        }
    }
}

#[test]
fn states_and_priority_classes_are_whole_at_80_columns() {
    let tr = chinese();
    let mut app = full_app();
    let text = screen(&render(&mut app, (80, 50)));
    for word in [
        tr.cell_running,
        tr.cell_sleeping,
        tr.cell_disk_wait,
        tr.cell_idle,
        tr.cell_zombie,
        tr.cell_stopped,
        tr.cell_unknown,
        tr.class_below_normal,
        tr.class_normal,
        tr.class_above_normal,
        tr.class_realtime,
    ] {
        assert!(text.contains(word), "{word}\n{text}");
    }
    assert!(text.contains(&format!("{}🌿", tr.cell_running)), "{text}");
}

#[test]
fn meters_end_at_the_same_column() {
    let tr = chinese();
    for size in SIZES {
        let mut app = full_app();
        let buffer = render(&mut app, size);
        let end = |label: &str| {
            let heading = format!("{label}[");
            let (x, y) = (0..size.1)
                .find_map(|y| Some((column_of(&buffer, y, &heading)?, y)))
                .unwrap_or_else(|| panic!("{heading}\n{}", screen(&buffer)));
            let width = (x..size.0)
                .position(|x| buffer.get(x, y).unwrap().symbol.as_str() == "]")
                .unwrap();
            width as u16
        };
        let expected = end(tr.meter_memory);
        for label in [tr.meter_swap, tr.meter_gpu, tr.meter_npu] {
            assert_eq!(end(label), expected, "{label}\n{}", screen(&buffer));
        }
    }
}

#[test]
fn only_built_in_tab_names_are_translated() {
    let tr = chinese();
    let mut app = app();
    app.screen_tabs[1].name = "Main I/O".into();
    let buffer = render(&mut app, (100, 30));
    let y = app.ui_bounds.tab_bar_y;
    for (index, title) in [tr.tab_main, "Main I/O"].iter().enumerate() {
        let x = column_of(&buffer, y, &format!("[{title}]")).unwrap();
        assert_eq!(
            app.ui_bounds.element_at(x, y),
            Some(UIElement::ScreenTab(index))
        );
    }
    assert_eq!(app.screen_tabs[0].name, "Main", "the saved name stays");
}

#[test]
fn saved_names_stay_english() {
    let mut app = app();
    for column in SortColumn::all() {
        assert_eq!(SortColumn::from_name(column.name()), Some(*column));
    }
    assert!(app.toggle_column_in_active_tab(SortColumn::Elevated.name()));
    assert!(app.screen_tabs[0].columns.iter().any(|name| name == "ELEV"));
    assert!(
        app.screen_tabs[0]
            .columns
            .iter()
            .all(|name| name.is_ascii()),
        "{:?}",
        app.screen_tabs[0].columns
    );
}
