//! Once warm, the UI draws without touching the heap, in English and in a
//! language pack alike: the main screen borrows translated text and formats
//! into strings kept from earlier frames (`ui::text_pool`), and dialogs write
//! into kept buffers (`ui::text_lines`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::{Duration, Instant};

use htop_win::app::{App, DialogState, SortColumn};
use htop_win::config::{Config, MeterMode};
use htop_win::data::SystemSnapshot;
use htop_win::i18n::{EN, LANGUAGES, Language, Strings, pack};
use htop_win::system::{
    CpuInfo, GpuInfo, ProcessArch, ProcessEnrichmentRequirements, ProcessInfo, SystemMetrics,
};
use htop_win::terminal::{Compositor, Rect};

thread_local! {
    /// Allocations by this thread since counting started, if it has.
    static COUNT: Cell<Option<u64>> = const { Cell::new(None) };
}

struct Counting;

impl Counting {
    fn count() {
        let _ = COUNT.try_with(|count| count.set(count.get().map(|n| n + 1)));
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::count();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        Self::count();
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocations(work: impl FnOnce()) -> u64 {
    COUNT.set(Some(0));
    work();
    COUNT.take().unwrap()
}

/// Values that differ from tick to tick, so every row repaints.
fn process(i: u32, tick: u32) -> ProcessInfo {
    let name = ["chrome.exe", "进程.exe", "svchost.exe"][i as usize % 3];
    let user = ["alice", "SYSTEM", "用户名"][i as usize % 3];
    let command = format!(r"C:\Program Files\App\{name}");
    let varied = u64::from(i * 7919 + tick * 104_729);
    ProcessInfo {
        pid: 0x7FF0_0000 + i * 4, // never a live PID
        parent_pid: 4,
        name: name.into(),
        exe_path: command.as_str().into(),
        command: command.as_str().into(),
        user: user.into(),
        status: b"RSDIZT?"[(i + tick) as usize % 7],
        cpu_percent: (varied % 1000) as f32 / 10.0,
        mem_percent: (varied % 300) as f32 / 10.0,
        virtual_mem: varied << 14,
        resident_mem: varied << 9,
        shared_mem: varied << 4,
        priority: [4, 6, 8, 10, 13, 24][(i + tick) as usize % 6],
        cpu_time: varied << 12,
        thread_count: 1 + (varied % 80) as u32,
        start_time: 1_700_000_000,
        create_time_100ns: 133_000_000_000_000_000 + u64::from(i),
        handle_count: (varied % 5000) as u32,
        io_read_bytes: varied << 10,
        io_write_bytes: varied << 8,
        io_read_rate: varied,
        io_write_rate: varied >> 2,
        gpu_percent: (varied % 1000) as f32 / 10.0,
        gpu_memory: varied << 6,
        npu_percent: 0.0,
        npu_memory: 0,
        name_lower: name.into(),
        command_lower: command.to_lowercase().into(),
        user_lower: user.to_lowercase().into(),
        efficiency_mode: (i + tick).is_multiple_of(4),
        is_elevated: i.is_multiple_of(3),
        arch: [ProcessArch::X64, ProcessArch::X86, ProcessArch::Native][i as usize % 3],
        exe_updated: false,
        exe_deleted: false,
    }
}

fn adapter(tick: u32) -> GpuInfo {
    GpuInfo {
        name: "Adapter".into(),
        utilization: (tick % 100) as f32,
        mem_used: u64::from(tick) << 24,
        mem_total: 8 << 30,
        dedicated_used: u64::from(tick) << 24,
        dedicated_total: 8 << 30,
        shared_used: 0,
    }
}

fn snapshot(tick: u32) -> SystemSnapshot {
    let mut metrics = SystemMetrics::default();
    metrics.cpu = CpuInfo {
        core_usage: (0..12)
            .map(|i| ((tick * 7 + i * 13) % 100) as f32)
            .collect(),
        core_breakdown: Vec::new(),
    };
    metrics.memory.total = 32 << 30;
    metrics.memory.used = u64::from(tick) << 26;
    metrics.memory.used_percent = (tick % 100) as f32;
    metrics.memory.swap_total = 8 << 30;
    metrics.memory.swap_used = u64::from(tick) << 24;
    metrics.memory.swap_percent = (tick % 100) as f32;
    metrics.gpu = Some(adapter(tick));
    metrics.npu = Some(adapter(tick + 1));
    metrics.battery_percent = Some((tick % 100) as f32);
    metrics.uptime = 900_000 + u64::from(tick);
    metrics.tasks_total = 300 + tick as usize;
    metrics.threads_total = 5000 + tick as usize;
    metrics.net_rx_rate = u64::from(tick) << 14;
    metrics.net_tx_rate = u64::from(tick) << 12;
    metrics.disk_read_rate = u64::from(tick) << 16;
    metrics.disk_write_rate = u64::from(tick) << 11;
    metrics.hostname = "host".into();
    SystemSnapshot {
        metrics,
        processes: (0..60).map(|i| process(i, tick)).collect(),
        refresh_duration: Duration::ZERO,
        enrichment: ProcessEnrichmentRequirements::visible(true),
        published_at: Instant::now(),
    }
}

fn languages() -> impl Iterator<Item = (&'static Language, &'static Strings)> {
    let chinese = pack::parse(include_bytes!("../lang/zh-Hans.json")).unwrap();
    LANGUAGES.iter().zip([&EN, chinese.strings])
}

/// Every dialog, as the user would find it open.
fn dialogs(app: &mut App) -> Vec<(&'static str, DialogState)> {
    let process = app.processes[0].clone();
    let (identity, name) = (process.identity(), process.name.to_string());
    let (buffer, original) = ("chrome 进程".to_string(), String::new());
    let users: Vec<String> = (0..40).map(|i| format!("用户 {i}")).collect();
    let names = vec!["Adapter A".to_string(), "Adapter B".to_string()];

    let kill = |app: &mut App, tagged: usize| {
        app.dialog = DialogState::None;
        app.tagged_pids = app.processes[..tagged]
            .iter()
            .map(ProcessInfo::identity)
            .collect();
        app.enter_kill_mode();
        app.tagged_pids.clear();
        std::mem::take(&mut app.dialog)
    };
    let (kill_one, kill_many) = (kill(app, 0), kill(app, 12));
    assert!(matches!(kill_one, DialogState::Kill { .. }));

    vec![
        ("help", DialogState::Help { scroll: 30 }),
        (
            "search",
            DialogState::Search {
                buffer: buffer.clone(),
                cursor: buffer.len(),
                original: original.clone(),
                original_selection: None,
            },
        ),
        (
            "filter",
            DialogState::Filter {
                cursor: buffer.len(),
                buffer,
                original,
                original_selection: None,
            },
        ),
        ("sort", DialogState::SortSelect { index: 9 }),
        ("kill one", kill_one),
        ("kill many", kill_many),
        (
            "priority",
            DialogState::Priority {
                class_index: 2,
                identity,
                name,
            },
        ),
        ("setup", DialogState::Setup { selected: 1 }),
        (
            "details",
            DialogState::ProcessInfo {
                target: Box::new(process),
                scroll: 0,
            },
        ),
        ("users", DialogState::UserSelect { index: 5, users }),
        (
            "environment",
            DialogState::Environment {
                scroll: 0,
                identity,
            },
        ),
        ("colors", DialogState::ColorScheme { index: 2 }),
        (
            "language",
            DialogState::Language {
                index: 1,
                downloaded: vec![true, false],
            },
        ),
        ("gpu", DialogState::GpuSelect { index: 1, names }),
        (
            "path",
            DialogState::CommandWrap {
                scroll: 0,
                identity,
            },
        ),
        ("columns", DialogState::ColumnConfig { index: 3 }),
        (
            "affinity",
            DialogState::Affinity {
                mask: 5,
                selected: 1,
                identity,
            },
        ),
        ("reset", DialogState::ConfirmReset),
    ]
}

#[test]
fn a_warm_dialog_never_allocates() {
    for (language, strings) in languages() {
        for area in [Rect::new(0, 0, 60, 20), Rect::new(0, 0, 160, 50)] {
            let mut app = App::new(Config::default());
            app.clock_override = Some(1_700_100_000);
            app.set_language(language, strings, false);
            drop(app.apply_snapshot(snapshot(1)));
            app.update_displayed_processes();
            let mut compositor = Compositor::new(area);

            let mut dialogs = dialogs(&mut app);
            dialogs.push(("error", DialogState::None));
            for (name, dialog) in dialogs {
                app.dialog = dialog;
                if name == "error" {
                    let error = "访问被拒绝: a message that is long enough to be wrapped";
                    app.last_error = Some((error.repeat(3), Instant::now()));
                }
                let mut worst = 0;
                for frame in 0..20 {
                    compositor.acknowledge();
                    let count = allocations(|| {
                        compositor.draw(area, |frame| htop_win::ui::draw(frame, &mut app));
                    });
                    // The first frames fill the buffers.
                    if frame >= 5 {
                        worst = worst.max(count);
                    }
                }
                assert_eq!(
                    worst, 0,
                    "allocations in one frame ({}, {name}, {area:?})",
                    language.tag
                );
            }
        }
    }
}

#[test]
fn a_steady_main_screen_never_allocates() {
    for (language, strings) in languages() {
        for mode in [MeterMode::Bar, MeterMode::Text, MeterMode::Graph] {
            // The widest shows every column.
            for area in [(80, 24), (160, 50), (300, 50)].map(|(w, h)| Rect::new(0, 0, w, h)) {
                let mut app = App::new(Config {
                    cpu_meter_mode: mode,
                    memory_meter_mode: mode,
                    gpu_meter_mode: mode,
                    npu_meter_mode: mode,
                    show_battery: true,
                    show_clock: true,
                    show_network_io: true,
                    show_disk_io: true,
                    ..Config::default()
                });
                app.clock_override = Some(1_700_100_000);
                app.set_language(language, strings, false);
                if area.width == 300 {
                    let all = SortColumn::all().iter();
                    app.screen_tabs[0].columns = all.map(|c| c.name().to_string()).collect();
                    app.update_visible_columns_cache();
                }
                let mut compositor = Compositor::new(area);
                let mut worst = 0;
                for tick in 0..150 {
                    drop(app.apply_snapshot(snapshot(tick)));
                    app.update_displayed_processes();
                    compositor.acknowledge();
                    let count = allocations(|| {
                        compositor.draw(area, |frame| htop_win::ui::draw(frame, &mut app));
                    });
                    // The first frames fill the pools.
                    if tick >= 100 {
                        worst = worst.max(count);
                    }
                }
                assert_eq!(
                    worst, 0,
                    "allocations in one frame ({}, {mode:?} meters, {area:?})",
                    language.tag
                );
            }
        }
    }
}
