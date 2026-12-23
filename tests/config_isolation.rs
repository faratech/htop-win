//! One test in a separate process so the settings folder override is isolated.
use htop_win::{app::App, config::Config};

/// Tests build an `App` and change settings all the time. That must never
/// reach the settings of whoever runs them.
#[test]
fn only_an_app_told_to_persist_writes_the_settings_file() {
    let root = std::env::temp_dir().join(format!("htop-config-test-{}", std::process::id()));
    // This integration executable contains only this test, and spawns no workers.
    unsafe {
        std::env::set_var("APPDATA", &root);
        std::env::set_var("XDG_CONFIG_HOME", &root);
    }
    let path = Config::config_path().unwrap();
    assert!(path.starts_with(&root));

    let mut app = App::new(Config::default());
    app.mark_config_dirty();
    assert!(app.save_config());
    assert!(!app.config_dirty);
    assert!(!path.exists(), "a plain App wrote {}", path.display());

    app.persist_config = true; // as `main` does
    app.config.refresh_rate_ms = 2345;
    assert!(app.save_config());
    assert_eq!(Config::load().refresh_rate_ms, 2345);
    std::fs::remove_dir_all(root).unwrap();
}
