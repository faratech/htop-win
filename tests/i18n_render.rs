//! The UI in every downloaded language. Chinese, Japanese and Korean
//! characters take two cells, so these check that text is measured in cells:
//! borders stay straight, columns line up, clicks land on the right label and
//! no instruction is cut off.

mod common;

use std::time::{Duration, Instant};

use htop_win::app::{App, DialogState, SetupItem, SortColumn, UIElement};
use htop_win::config::Config;
use htop_win::data::SystemSnapshot;
use htop_win::i18n::{EN, Language, Strings, fill};
use htop_win::system::{
    CpuInfo, GpuInfo, ProcessArch, ProcessEnrichmentRequirements, ProcessInfo, SystemMetrics,
};
use htop_win::terminal::{Buffer, Frame, Rect};
use unicode_width::UnicodeWidthStr;

const SIZES: [(u16, u16); 3] = [(80, 24), (100, 30), (160, 50)];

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

fn app((language, tr): (&'static Language, &'static Strings)) -> App {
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
    app.set_language(language, tr, false);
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
    for pack in common::packs() {
        let tr = pack.1;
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
                let mut app = app(pack);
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
}

#[test]
fn confirmations_are_never_cut_off() {
    for pack in common::packs() {
        let tr = pack.1;
        let actions = format!(
            "[Y/Enter] {}  [S] {}  [R] {}  [N/Esc] {}",
            tr.action_kill, tr.action_suspend, tr.action_resume, tr.action_cancel
        );
        for size in SIZES {
            let mut app = app(pack);
            app.enter_kill_mode();
            let text = screen(&render(&mut app, size));
            assert!(text.contains(tr.kill_ask_one), "{text}");
            assert!(text.contains(&actions), "{text}");

            for process in &app.processes[..12] {
                app.tagged_pids.insert(process.identity());
            }
            app.enter_kill_mode();
            let text = screen(&render(&mut app, size));
            assert!(
                text.contains(&fill(tr.kill_ask_many, &[&12]).to_string()),
                "{text}"
            );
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
}

#[test]
fn a_long_command_ends_in_an_ellipsis() {
    for pack in common::languages() {
        for size in SIZES {
            let mut app = app(pack);
            app.processes[0].command = "x".repeat(300).into();
            app.enter_kill_mode();
            let text = screen(&render(&mut app, size));
            let label = pack.1.kill_command;
            assert!(
                text.lines().any(|l| l.contains(label) && l.contains("x…")),
                "{}: {text}",
                pack.0.tag
            );
        }
    }
}

#[test]
fn setup_values_line_up() {
    for pack in common::packs() {
        let tr = pack.1;
        let mut app = app(pack);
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
        assert_eq!(value_column(tr.setup_language, pack.0.name), expected);
        assert_eq!(value_column(tr.setup_irix_mode, tr.yes), expected);
        assert_eq!(value_column(tr.setup_cpu_meter, tr.mode_bar), expected);
    }
}

#[test]
fn function_key_clicks_match_the_labels() {
    for pack in common::packs() {
        let tr = pack.1;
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
        let mut app = app(pack);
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
            let last = x + 1 + u8::from(key > 9) as u16 + label.width() as u16;
            assert_eq!(
                app.ui_bounds.element_at(last, y),
                Some(UIElement::FunctionKey(key)),
                "{text}"
            );
        }
    }
}

#[test]
fn raising_and_lowering_the_priority_look_different_at_80_columns() {
    for pack in common::packs() {
        let buffer = render(&mut app(pack), (80, 24));
        let keys = text_from(&buffer, 0, 22);
        let (_, keys) = keys.split_once("F7").unwrap();
        let (raise, rest) = keys.split_once("F8").unwrap();
        let (lower, _) = rest.split_once("F9").unwrap();
        assert_ne!(raise.trim(), lower.trim(), "{}", pack.0.tag);
    }
}

#[test]
fn the_hint_shows_until_a_language_is_set() {
    let windows = ["zh-CN".to_string(), "en-US".to_string()];
    let (chinese, tr) = common::language("zh-Hans");
    let hint = chinese.hint;
    let shown = |app: &mut App| screen(&render(app, (100, 30))).contains(hint);

    let mut app = App::new(Config::default());
    app.start_language(None, &windows);
    assert!(std::ptr::eq(app.tr, &EN), "nothing changes by itself");
    assert!(shown(&mut app));
    app.set_language(chinese, tr, false);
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
    app.start_language(None, &["nl-NL".to_string(), "en-US".to_string()]);
    assert!(app.language_hint.is_none());
}

/// Every meter on, and processes in every state.
fn full_app(pack: (&'static Language, &'static Strings)) -> App {
    let mut app = app(pack);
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
    app.system_metrics.memory.swap_total = 32 << 30;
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
    // Names written the same way everywhere, units, and this test's data.
    let expected = [
        "CPU", "GPU", "NPU", "PID", "PPID", "I", "O", "s", "K", "M", "G", "T", "B", "d", "h", "m",
        "F", "chrome", "exe", "alice", "host",
    ];
    // In a language with a script of its own, anything else is a leftover.
    for tag in ["ja", "ko", "ru", "zh-Hans", "zh-Hant"] {
        let pack = common::language(tag);
        for columns in SortColumn::all().chunks(9) {
            let mut app = full_app(pack);
            show_columns(&mut app, columns);
            let text = screen(&render(&mut app, (160, 50)));
            for word in text.split(|ch: char| !ch.is_ascii_alphabetic()) {
                // Russian keeps the state letters.
                let state = tag == "ru" && ["R", "S", "D", "I", "Z", "T"].contains(&word);
                assert!(
                    word.is_empty() || state || expected.contains(&word),
                    "{tag}: {word:?} in\n{text}"
                );
            }
        }
    }
}

#[test]
fn headings_are_whole_and_clickable_with_their_sort_arrow() {
    for pack in common::packs() {
        let tr = pack.1;
        // 120 columns is how wide a new terminal window is.
        let mut layouts = vec![(120, app(pack).cached_visible_columns.clone())];
        layouts.extend(
            SortColumn::all()
                .chunks(7)
                .map(|columns| (100, columns.to_vec())),
        );
        for (width, columns) in layouts {
            for &sorted in &columns {
                let mut app = full_app(pack);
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
}

#[test]
fn states_and_priority_classes_are_whole_at_80_columns() {
    for pack in common::packs() {
        let tr = pack.1;
        let mut app = full_app(pack);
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
}

/// A number cut short reads as another number: PID 123456 as 12345, 1.0G as
/// "1.". So blanks go before digits, and what still has no room ends in "…".
#[test]
fn numbers_are_whole_or_visibly_cut() {
    const PID: u32 = 999_996;
    let numbers = [
        (SortColumn::Pid, "999996"),
        (SortColumn::PPid, "999992"),
        (SortColumn::Priority, "24"),
        (SortColumn::Threads, "463"),
        (SortColumn::Virt, "1023M"),
        (SortColumn::Res, "9.5G"),
        (SortColumn::Shr, "1000K"),
        (SortColumn::Cpu, "100.0"),
        (SortColumn::Mem, "99.5"),
        (SortColumn::Time, "12h34:56"),
        (SortColumn::HandleCount, "12345"),
        (SortColumn::IoRate, "1000M"),
        (SortColumn::IoReadRate, "500M"),
        (SortColumn::IoWriteRate, "500M"),
        (SortColumn::IoRead, "7.5T"),
        (SortColumn::IoWrite, "0"),
        (SortColumn::Gpu, "100.0"),
        (SortColumn::GpuMem, "9.5G"),
        (SortColumn::NpuMem, "0"),
    ];
    const MAIN: [SortColumn; 13] = [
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
    let all: Vec<SortColumn> = numbers.iter().map(|&(column, _)| column).collect();

    common::each_language(|language, tr| {
        let mut app = app((language, tr));
        for process in &mut app.processes {
            process.pid = PID;
            process.parent_pid = PID - 4;
            process.priority = 24;
            process.thread_count = 463;
            process.virtual_mem = 1023 << 20;
            process.resident_mem = 19 << 29;
            process.shared_mem = 1000 << 10;
            process.cpu_percent = 100.0;
            process.mem_percent = 99.5;
            process.cpu_time = (12 * 3600 + 34 * 60 + 56) * 10_000_000;
            process.handle_count = 12_345;
            process.io_read_rate = 500 << 20;
            process.io_write_rate = 500 << 20;
            process.io_read_bytes = 15 << 39;
            process.io_write_bytes = 0;
            process.gpu_percent = 100.0;
            process.gpu_memory = 19 << 29;
        }
        for (columns, whole_from) in [(&MAIN[..], 80), (&all[..], 113)] {
            show_columns(&mut app, columns);
            for colored in [true, false] {
                app.config.highlight_large_numbers = colored;
                for width in 30..=130 {
                    let buffer = render(&mut app, (width, 24));
                    let top = app.ui_bounds.process_list_y_start;
                    for bound in app.ui_bounds.columns.iter().filter(|b| b.width > 0) {
                        let Some(&(_, full)) = numbers.iter().find(|n| n.0 == bound.column) else {
                            continue;
                        };
                        // The first row is selected, and marked if there is room.
                        for y in [top, top + 1] {
                            let row = text_from(&buffer, bound.x, y);
                            let cell: String = row.chars().take(bound.width.into()).collect();
                            // The selected row writes 1023.0M where there is room.
                            let shown = cell.replace(".0M", "M").replace(".0K", "K");
                            let shown = shown.trim_start_matches('▶').trim();
                            let place = format!(
                                "{} {width} columns, {:?}: {cell:?}",
                                language.tag, bound.column
                            );
                            if width >= whole_from {
                                assert_eq!(shown, full, "{place}");
                            } else if shown != full {
                                let start = shown.strip_suffix('…');
                                assert!(start.is_some_and(|s| full.starts_with(s)), "{place}");
                            }
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn meters_end_at_the_same_column() {
    for pack in common::packs() {
        let tr = pack.1;
        for size in SIZES {
            let mut app = full_app(pack);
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
}

#[test]
fn only_built_in_tab_names_are_translated() {
    for pack in common::packs() {
        let tr = pack.1;
        let mut app = app(pack);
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
}

#[test]
fn saved_names_stay_english() {
    let mut app = app(common::language("zh-Hans"));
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
