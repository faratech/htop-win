//! No text is cut off, in any language. Every dialog and state of the main
//! screen is drawn very wide and at the usual sizes: a string that is on the
//! wide screen has to be on the others too.

mod common;

use std::time::{Duration, Instant};

use htop_win::app::{App, DialogState, FocusRegion};
use htop_win::config::{Config, MeterMode};
use htop_win::data::SystemSnapshot;
use htop_win::i18n::{Language, Strings, fill};
use htop_win::system::{
    CpuInfo, GpuInfo, ProcessArch, ProcessEnrichmentRequirements, ProcessInfo, SystemMetrics,
};
use htop_win::terminal::{Buffer, Frame, Rect};
use unicode_width::UnicodeWidthStr;

fn process(i: u32) -> ProcessInfo {
    ProcessInfo {
        pid: 0x7FF0_0000 + i * 4, // never a live PID
        parent_pid: 4,
        name: "#.#".into(),
        exe_path: "#".into(),
        command: "#".into(),
        user: "#".into(),
        status: b'?',
        cpu_percent: 1.0,
        mem_percent: 1.0,
        virtual_mem: 1 << 30,
        resident_mem: 1 << 28,
        shared_mem: 1 << 20,
        priority: [4, 6, 8, 10, 13, 24][i as usize % 6],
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
        name_lower: "#.#".into(),
        command_lower: "#".into(),
        user_lower: "#".into(),
        efficiency_mode: false,
        is_elevated: false,
        arch: ProcessArch::Native,
        exe_updated: false,
        exe_deleted: false,
    }
}

fn app(language: &'static Language, tr: &'static Strings) -> App {
    let mut app = App::new(Config {
        gpu_meter_mode: MeterMode::Bar,
        npu_meter_mode: MeterMode::Bar,
        show_battery: true,
        show_clock: true,
        show_network_io: true,
        show_disk_io: true,
        ..Config::default()
    });
    let adapter = GpuInfo {
        name: "#".into(),
        utilization: 40.0,
        mem_used: 1 << 30,
        mem_total: 8 << 30,
        dedicated_used: 1 << 30,
        dedicated_total: 8 << 30,
        shared_used: 0,
    };
    let mut metrics = SystemMetrics::default();
    metrics.cpu = CpuInfo {
        core_usage: vec![10.0; 2], // leaves room for the network, disk and battery
        core_breakdown: Vec::new(),
    };
    metrics.memory.total = 32 << 30;
    metrics.memory.swap_total = 8 << 30;
    metrics.gpu = Some(adapter.clone());
    metrics.npu = Some(adapter);
    metrics.battery_percent = Some(50.0);
    metrics.hostname = "#".into();
    metrics.uptime = 86_400 * 12;
    metrics.tasks_total = 456;
    metrics.threads_total = 7890;
    metrics.tasks_running = 12;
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

/// What the screen says, without spaces and frames: text wrapped onto a new
/// line reads as one piece. With a dialog open, only what is in it, and the key
/// bar if `keys` is set.
fn text(app: &mut App, width: u16, height: u16, keys: bool) -> String {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    htop_win::ui::draw(&mut Frame::new(&mut buffer), app);
    let is = |x, y, symbol| {
        buffer
            .get(x, y)
            .is_some_and(|c| c.symbol.as_str() == symbol)
    };
    let corner = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .find(|&(x, y)| is(x, y, "┌"));
    let dialog = corner.map(|(left, top)| {
        let right = (left..width).find(|&x| is(x, top, "┐")).unwrap_or(width);
        let bottom = (top..height).find(|&y| is(left, y, "└")).unwrap_or(height);
        (left..=right, top..=bottom)
    });
    let shown = |x: u16, y: u16| {
        (keys && y + 2 == height)
            || dialog
                .as_ref()
                .is_none_or(|(columns, rows)| columns.contains(&x) && rows.contains(&y))
    };
    let cells = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let text: String = cells
        .filter(|&(x, y)| shown(x, y))
        .filter_map(|(x, y)| buffer.get(x, y))
        .filter(|cell| !cell.is_continuation)
        .map(|cell| cell.symbol.as_str().to_string())
        .collect();
    squeeze(&text)
}

fn squeeze(text: &str) -> String {
    let frame = |c: char| c.is_whitespace() || "│┌┐└┘─█░".contains(c);
    text.chars().filter(|&c| !frame(c)).collect()
}

type State = Box<dyn Fn(&mut App)>;

/// The main screen, with each kind of message in the status line.
fn main_screens() -> Vec<(&'static str, State)> {
    fn state(f: impl Fn(&mut App) + 'static) -> State {
        Box::new(f)
    }
    vec![
        ("main", state(|_| {})),
        ("one day", state(|app| app.system_metrics.uptime = 86_400)),
        ("paused", state(|app| app.paused = true)),
        (
            "follow",
            state(|app| app.follow_pid = Some(app.processes[0].identity())),
        ),
        ("user", state(|app| app.user_filter = Some("#".into()))),
        ("filter", state(|app| app.filter_string = "#".into())),
        ("search", state(|app| app.search_string = "#".into())),
        ("tree", state(|app| app.tree_view = true)),
        (
            "tagged",
            state(|app| {
                app.tagged_pids = app.processes.iter().map(ProcessInfo::identity).collect();
            }),
        ),
        (
            "header",
            state(|app| app.focus_region = FocusRegion::Header),
        ),
        (
            "footer",
            state(|app| app.focus_region = FocusRegion::Footer),
        ),
        (
            "update",
            state(|app| {
                app.config.auto_update = true;
                app.update_available = Some(("0.10.10".into(), "#".into()));
            }),
        ),
    ]
}

/// The strings that are whole on a very wide screen but not at `width`.
fn cut_at(width: u16, language: &'static Language, tr: &'static Strings) -> Vec<String> {
    let mut cut = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut compare = |state: &str, main: bool, app: &mut App| {
        // At 80 columns the ten labels of the main screen have 5 cells each.
        let keys = width >= 120;
        let wide = text(app, 400, 400, keys);
        let narrow = text(app, width, 400, keys);
        for (key, english, value) in tr.entries() {
            let kind = key.split('_').next().unwrap();
            let here = match kind {
                "key" => keys,
                // At 80 columns the process table makes its columns narrower.
                "class" | "cell" => main && width >= 120,
                "col" => matches!(state, "columns" | "sort"),
                "meter" | "status" | "tab" => main,
                "label" => true,
                _ => !main,
            };
            if !here {
                continue;
            }
            // Placeholders are filled in: look for the longest part between.
            let part = parts(value).max_by_key(|part| part.width());
            let part = part.unwrap_or_default();
            let is_cut = part.width() > 2 && wide.contains(&part) && !narrow.contains(&part);
            if is_cut && seen.insert(key) {
                cut.push(format!("{key} ({state}, English: {english:?}): {value:?}"));
            }
        }
    };
    let mut app = app(language, tr);
    for (name, dialog) in common::dialogs(&mut app) {
        app.dialog = dialog;
        compare(name, false, &mut app);
    }
    app.dialog = DialogState::None;
    app.last_error = Some(("#".into(), Instant::now()));
    compare("error", false, &mut app);
    for (name, set) in main_screens() {
        let mut app = self::app(language, tr);
        set(&mut app);
        compare(name, true, &mut app);
    }
    cut
}

fn parts(value: &str) -> impl Iterator<Item = String> + '_ {
    let mut rest = value;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let at = (rest.find('{')).filter(|&at| rest.as_bytes().get(at + 2) == Some(&b'}'));
        let (part, after) = match at {
            Some(at) => (&rest[..at], &rest[at + 3..]),
            None => (rest, ""),
        };
        rest = after;
        Some(squeeze(part))
    })
}

/// Messages that get one line, with values of a usual length.
fn messages(tr: &Strings) -> Vec<String> {
    let name = &"notepad.exe";
    let count = &1234;
    let text = |template: &str, args: &[&dyn std::fmt::Display]| fill(template, args).to_string();
    vec![
        text(tr.language_downloading, &[&"Português (Brasil)"]),
        text(tr.language_set, &[&"Português (Brasil)"]),
        text(tr.kill_done, &[&12, &14, &2]),
        text(tr.suspend_done, &[name]),
        text(tr.suspend_done_many, &[count]),
        text(tr.resume_done, &[name]),
        text(tr.resume_done_many, &[count]),
        text(tr.priority_done, &[&tr.priority_above_normal, name]),
        text(tr.priority_done_many, &[&tr.priority_above_normal, count]),
        text(tr.efficiency_enabled, &[name]),
        text(tr.efficiency_disabled, &[name]),
        text(tr.efficiency_enabled_many, &[count]),
        text(tr.efficiency_disabled_many, &[count]),
        text(tr.efficiency_enabled_partly, &[&12, &2]),
        text(tr.efficiency_disabled_partly, &[&12, &2]),
        text(tr.affinity_done, &[count]),
        text(tr.affinity_done_many, &[count]),
        text(tr.copied_pid, &[count]),
        text(tr.update_downloaded, &[&"0.10.10"]),
        text(tr.update_none, &[&"0.10.10"]),
        tr.owners_loading.into(),
        tr.settings_reset.into(),
        tr.header_hidden.into(),
        tr.header_restored.into(),
        tr.cpu_mode_irix.into(),
        tr.cpu_mode_solaris.into(),
    ]
}

fn problems(language: &'static Language, tr: &'static Strings) -> Vec<String> {
    let mut problems = Vec::new();
    for width in [80, 120] {
        let cut = cut_at(width, language, tr).into_iter();
        problems.extend(cut.map(|text| format!("cut at {width} columns: {text}")));
    }
    let long = messages(tr).into_iter().filter(|text| text.width() > 79);
    problems.extend(long.map(|text| format!("too long for the status line: {text:?}")));
    problems.dedup();
    problems
}

#[test]
fn no_text_is_cut_off() {
    common::each_language(|language, tr| {
        let problems = problems(language, tr);
        assert!(problems.is_empty(), "{}: {problems:#?}", language.tag);
    });
}
