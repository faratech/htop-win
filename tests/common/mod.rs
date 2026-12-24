//! Languages and dialogs for the tests that draw the UI.
#![allow(dead_code)] // no test file uses all of it

mod packs;

use htop_win::app::{App, DialogState};
use htop_win::i18n::{EN, LANGUAGES, Language, Strings, pack};
use htop_win::system::ProcessInfo;

/// Every language that comes as a pack.
pub fn packs() -> Vec<(&'static Language, &'static Strings)> {
    let packs = packs::PACKS.iter().map(|(tag, bytes)| {
        let language = Language::from_tag(tag).unwrap();
        (language, pack::parse(bytes).unwrap().strings)
    });
    packs.collect()
}

/// English and every pack.
pub fn languages() -> Vec<(&'static Language, &'static Strings)> {
    let mut languages = packs();
    languages.insert(0, (Language::english(), &EN));
    languages
}

/// Run `test` for English and every pack, side by side.
pub fn each_language(test: impl Fn(&'static Language, &'static Strings) + Sync) {
    let test = &test;
    std::thread::scope(|threads| {
        for (language, strings) in languages() {
            threads.spawn(move || test(language, strings));
        }
    });
}

pub fn language(tag: &str) -> (&'static Language, &'static Strings) {
    let mut all = languages().into_iter();
    all.find(|(language, _)| language.tag == tag).unwrap()
}

/// Every dialog, as the user would find it open.
pub fn dialogs(app: &mut App) -> Vec<(&'static str, DialogState)> {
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
                downloaded: LANGUAGES.iter().map(Language::is_built_in).collect(),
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
