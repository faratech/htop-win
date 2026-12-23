//! Application configuration with persistence

use crate::json::{self, Value};
use crate::ui::colors::ColorScheme;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Meter display mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MeterMode {
    #[default]
    Bar,
    Text,
    Graph,
    Hidden,
}

impl MeterMode {
    fn as_str(self) -> &'static str {
        match self {
            MeterMode::Bar => "Bar",
            MeterMode::Text => "Text",
            MeterMode::Graph => "Graph",
            MeterMode::Hidden => "Hidden",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "Text" => MeterMode::Text,
            "Graph" => MeterMode::Graph,
            "Hidden" => MeterMode::Hidden,
            _ => MeterMode::Bar,
        }
    }
}

impl MeterMode {
    /// Cycle to the next meter mode for interactive cycling (meter clicks,
    /// arrow keys in header focus). Deliberately skips `Hidden`: a hidden
    /// meter is not rendered, so it has no click region and could never be
    /// clicked back (issue #28). `Hidden` remains reachable through F2 Setup,
    /// which can also cycle it back out.
    pub fn next(self) -> Self {
        match self {
            MeterMode::Bar => MeterMode::Text,
            MeterMode::Text => MeterMode::Graph,
            MeterMode::Graph | MeterMode::Hidden => MeterMode::Bar,
        }
    }
}

/// Application configuration
#[derive(Debug, Clone)]
pub struct Config {
    // Display settings
    /// Refresh rate in milliseconds
    pub refresh_rate_ms: u64,
    /// Tree view enabled by default
    pub tree_view_default: bool,
    /// Color scheme
    pub color_scheme: ColorScheme,
    /// Tag of the language chosen in F2 (`en`, `zh-Hans`); None until then.
    pub language: Option<String>,

    // Process display options
    /// Show kernel/system threads
    pub show_kernel_threads: bool,
    /// Show user threads
    pub show_user_threads: bool,
    /// Show full program path
    pub show_program_path: bool,
    /// Highlight running processes
    pub highlight_running: bool,
    /// Highlight large numbers (memory > 1GB, CPU > 50%)
    pub highlight_large_numbers: bool,
    /// Highlight new processes
    pub highlight_new_processes: bool,
    /// Duration to highlight new/dying processes (ms)
    pub highlight_duration_ms: u64,
    /// Highlight program basename in command
    pub highlight_basename: bool,

    // Meter visibility
    pub show_cpu_meters: bool,
    pub show_memory_meter: bool,
    pub show_swap_meter: bool,
    pub show_tasks_meter: bool,
    pub show_uptime_meter: bool,
    pub show_load_average: bool,
    pub show_network_io: bool,
    pub show_disk_io: bool,
    pub show_clock: bool,
    pub show_hostname: bool,
    pub show_battery: bool,
    /// GPU meter (auto-hides on machines without a GPU)
    pub show_gpu_meter: bool,
    /// NPU meter (auto-hides on machines without an NPU)
    pub show_npu_meter: bool,

    // Meter modes
    pub cpu_meter_mode: MeterMode,
    pub memory_meter_mode: MeterMode,
    pub gpu_meter_mode: MeterMode,
    pub npu_meter_mode: MeterMode,

    /// Which GPU the meter/columns track by adapter name. None = auto (the
    /// adapter with the most dedicated VRAM). Lets multi-GPU machines pin a
    /// specific card.
    pub gpu_meter_adapter: Option<String>,

    // Column visibility (which columns to show in process list)
    pub visible_columns: Vec<String>,

    // Screen tabs (like htop's Main/I/O tabs)
    pub screen_tabs: Option<Vec<crate::app::ScreenTab>>,

    // Mouse settings
    pub mouse_enabled: bool,

    // Readonly mode (no process mutation operations)
    pub readonly: bool,

    // Confirmation dialogs
    /// Show confirmation dialog before killing processes
    pub confirm_kill: bool,

    // Updates
    /// Automatic background update checks and downloads
    pub auto_update: bool,

    // CPU display parity options
    /// Irix mode (true = 100% per core, up to N*100%, Linux htop default;
    /// false = Solaris mode, 0-100% total)
    pub irix_mode: bool,
    /// Number CPUs starting from 1 instead of 0 (Linux htop option)
    pub count_cpus_from_one: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            refresh_rate_ms: 1500, // htop default: 15 tenths of a second
            tree_view_default: false,
            color_scheme: ColorScheme::Default,
            language: None,

            show_kernel_threads: true,
            show_user_threads: true,
            show_program_path: false,
            highlight_running: true,
            highlight_large_numbers: true,
            highlight_new_processes: true,
            highlight_duration_ms: 3000,
            highlight_basename: false, // htop default: highlightBaseName = false

            show_cpu_meters: true,
            show_memory_meter: true,
            show_swap_meter: true,
            show_tasks_meter: true,
            show_uptime_meter: true,
            show_load_average: true,
            show_network_io: false,
            show_disk_io: false,
            show_clock: false,
            show_hostname: true,
            show_battery: false,
            // Harmless defaults: these meters only appear when the hardware exists
            show_gpu_meter: true,
            show_npu_meter: true,

            cpu_meter_mode: MeterMode::Bar,
            memory_meter_mode: MeterMode::Bar,
            gpu_meter_mode: MeterMode::Bar,
            npu_meter_mode: MeterMode::Bar,
            gpu_meter_adapter: None,

            visible_columns: vec![
                "PID".to_string(),
                "USER".to_string(),
                "PRI".to_string(),
                "CLASS".to_string(),
                "THR".to_string(),
                "VIRT".to_string(),
                "RES".to_string(),
                "SHR".to_string(),
                "S".to_string(),
                "CPU%".to_string(),
                "MEM%".to_string(),
                "TIME+".to_string(),
                "Command".to_string(),
            ],

            screen_tabs: None, // Use defaults from ScreenTab::default_main/default_io

            mouse_enabled: true,
            readonly: false,
            confirm_kill: true, // Show confirmation dialogs by default
            auto_update: true,  // Automatically check for updates in background
            irix_mode: true,    // Linux htop default: Irix mode (N * 100%)
            count_cpus_from_one: false,
        }
    }
}

/// Write a file through a sibling temp file and a rename, so an interrupted
/// write cannot leave it truncated. Creates the folder if needed.
pub(crate) fn write_file(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    );
    let tmp_path = path.with_file_name(tmp_name);
    if fs::write(&tmp_path, content).is_ok() {
        if fs::rename(&tmp_path, path).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(&tmp_path);
    }
    fs::write(path, content)
}

impl Config {
    /// The folder holding everything htop-win stores for this user.
    #[cfg(windows)]
    pub fn data_dir() -> Option<PathBuf> {
        // %APPDATA% is set system-wide for interactive sessions and is what
        // SHGetKnownFolderPath(FOLDERID_RoamingAppData) resolves to; using the
        // env var directly keeps the Shell/COM API surface out of the binary.
        let appdata = std::env::var_os("APPDATA")?;
        if appdata.is_empty() {
            return None;
        }
        Some(PathBuf::from(appdata).join("htop-win"))
    }

    /// Get the config file path
    #[cfg(windows)]
    pub fn config_path() -> Option<PathBuf> {
        Some(Self::data_dir()?.join("config").join("config.json"))
    }

    #[cfg(not(windows))]
    pub fn config_path() -> Option<PathBuf> {
        Some(Self::data_dir()?.join("config.json"))
    }

    #[cfg(not(windows))]
    pub fn data_dir() -> Option<PathBuf> {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .map(|base| base.join("htop-win"))
    }

    /// Load configuration from file, or return defaults
    pub fn load() -> Self {
        if let Some(path) = Self::config_path()
            && path.exists()
        {
            match fs::read_to_string(&path) {
                Ok(content) => {
                    if let Some(value) = json::parse(&content) {
                        return Self::from_json(&value);
                    } else {
                        // Preserve the unreadable file so a later save cannot
                        // silently destroy whatever settings it held.
                        eprintln!(
                            "Warning: Failed to parse config at {}; backing it up as config.json.bak and using defaults",
                            path.display()
                        );
                        let backup = path.with_extension("json.bak");
                        let _ = fs::remove_file(&backup);
                        let _ = fs::rename(&path, &backup);
                    }
                }
                Err(e) => {
                    eprintln!("Warning: Failed to read config: {}", e);
                }
            }
        }
        Self::default()
    }

    /// If both primary meters are invisible — mode Hidden, or their `show_*`
    /// flag false (nothing in the UI exposes those flags, so a stale `false`
    /// in config.json strands them) — reset every Hidden mode to Bar and
    /// re-enable all meter flags, returning true. Recovery path for configs
    /// stranded by older builds where click-cycling could hide meters one by
    /// one (issue #28); invoked when `#` re-shows the header, which would
    /// otherwise come back with no meters. A partially-hidden config (e.g.
    /// only CPU hidden via F2 Setup) is left alone.
    pub fn rescue_hidden_meters(&mut self) -> bool {
        let cpu_gone = self.cpu_meter_mode == MeterMode::Hidden || !self.show_cpu_meters;
        let mem_gone = self.memory_meter_mode == MeterMode::Hidden || !self.show_memory_meter;
        if !cpu_gone || !mem_gone {
            return false;
        }
        for mode in [
            &mut self.cpu_meter_mode,
            &mut self.memory_meter_mode,
            &mut self.gpu_meter_mode,
            &mut self.npu_meter_mode,
        ] {
            if *mode == MeterMode::Hidden {
                *mode = MeterMode::Bar;
            }
        }
        self.show_cpu_meters = true;
        self.show_memory_meter = true;
        self.show_swap_meter = true;
        self.show_gpu_meter = true;
        self.show_npu_meter = true;
        self.show_tasks_meter = true;
        self.show_uptime_meter = true;
        true
    }

    /// Save configuration to file
    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(path) = Self::config_path() {
            self.save_to_path(&path)?;
        }
        Ok(())
    }

    fn save_to_path(&self, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let content = json::to_string_pretty(&self.to_json());
        write_file(path, content.as_bytes())?;
        Ok(())
    }

    /// Parse config from JSON value
    fn from_json(v: &Value) -> Self {
        let defaults = Self::default();

        // Helper to get bool with default
        let get_bool = |key: &str, default: bool| -> bool {
            v.get(key).and_then(|v| v.as_bool()).unwrap_or(default)
        };

        // Helper to get u64 with default
        let get_u64 = |key: &str, default: u64| -> u64 {
            v.get(key).and_then(|v| v.as_u64()).unwrap_or(default)
        };

        // Helper to get string with default
        let get_str = |key: &str, default: &str| -> String {
            v.get(key)
                .and_then(|v| v.as_str())
                .unwrap_or(default)
                .to_string()
        };

        // Parse visible_columns array
        let mut visible_columns = v
            .get("visible_columns")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_else(|| defaults.visible_columns.clone());
        visible_columns.retain(|c| crate::app::SortColumn::from_name(c).is_some());
        if visible_columns.is_empty() {
            visible_columns = defaults.visible_columns.clone();
        }

        let screen_tabs = v
            .get("screen_tabs")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                let tabs: Vec<crate::app::ScreenTab> = arr
                    .iter()
                    .filter_map(|tab_val| {
                        let name = tab_val.get("name")?.as_str()?.to_string();
                        let columns: Vec<String> = tab_val
                            .get("columns")?
                            .as_array()?
                            .iter()
                            .filter_map(|c| c.as_str().map(String::from))
                            .filter(|c| crate::app::SortColumn::from_name(c).is_some())
                            .collect();
                        if name.is_empty() || columns.is_empty() {
                            return None;
                        }
                        let sort_key = tab_val
                            .get("sort_key")
                            .and_then(|v| v.as_str())
                            .and_then(crate::app::SortColumn::from_name)
                            .unwrap_or(crate::app::SortColumn::Cpu);
                        let sort_ascending = tab_val
                            .get("sort_ascending")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        Some(crate::app::ScreenTab {
                            name,
                            columns,
                            sort_column: sort_key,
                            sort_ascending,
                        })
                    })
                    .collect();
                if tabs.is_empty() { None } else { Some(tabs) }
            });

        Self {
            refresh_rate_ms: get_u64("refresh_rate_ms", defaults.refresh_rate_ms).max(100),
            tree_view_default: get_bool("tree_view_default", defaults.tree_view_default),
            color_scheme: ColorScheme::from_name(&get_str(
                "color_scheme",
                defaults.color_scheme.as_str(),
            )),
            language: match get_str("language", "") {
                s if s.is_empty() => None,
                s => Some(s),
            },

            show_kernel_threads: get_bool("show_kernel_threads", defaults.show_kernel_threads),
            show_user_threads: get_bool("show_user_threads", defaults.show_user_threads),
            show_program_path: get_bool("show_program_path", defaults.show_program_path),
            highlight_running: get_bool("highlight_running", defaults.highlight_running),
            highlight_large_numbers: get_bool(
                "highlight_large_numbers",
                defaults.highlight_large_numbers,
            ),
            highlight_new_processes: get_bool(
                "highlight_new_processes",
                defaults.highlight_new_processes,
            ),
            highlight_duration_ms: get_u64("highlight_duration_ms", defaults.highlight_duration_ms),
            highlight_basename: get_bool("highlight_basename", defaults.highlight_basename),

            show_cpu_meters: get_bool("show_cpu_meters", defaults.show_cpu_meters),
            show_memory_meter: get_bool("show_memory_meter", defaults.show_memory_meter),
            show_swap_meter: get_bool("show_swap_meter", defaults.show_swap_meter),
            show_tasks_meter: get_bool("show_tasks_meter", defaults.show_tasks_meter),
            show_uptime_meter: get_bool("show_uptime_meter", defaults.show_uptime_meter),
            show_load_average: get_bool("show_load_average", defaults.show_load_average),
            show_network_io: get_bool("show_network_io", defaults.show_network_io),
            show_disk_io: get_bool("show_disk_io", defaults.show_disk_io),
            show_clock: get_bool("show_clock", defaults.show_clock),
            show_hostname: get_bool("show_hostname", defaults.show_hostname),
            show_battery: get_bool("show_battery", defaults.show_battery),
            show_gpu_meter: get_bool("show_gpu_meter", defaults.show_gpu_meter),
            show_npu_meter: get_bool("show_npu_meter", defaults.show_npu_meter),

            cpu_meter_mode: MeterMode::from_str(&get_str(
                "cpu_meter_mode",
                defaults.cpu_meter_mode.as_str(),
            )),
            memory_meter_mode: MeterMode::from_str(&get_str(
                "memory_meter_mode",
                defaults.memory_meter_mode.as_str(),
            )),
            gpu_meter_mode: MeterMode::from_str(&get_str(
                "gpu_meter_mode",
                defaults.gpu_meter_mode.as_str(),
            )),
            npu_meter_mode: MeterMode::from_str(&get_str(
                "npu_meter_mode",
                defaults.npu_meter_mode.as_str(),
            )),
            gpu_meter_adapter: match get_str("gpu_meter_adapter", "") {
                s if s.is_empty() => None,
                s => Some(s),
            },

            visible_columns,

            screen_tabs,

            mouse_enabled: get_bool("mouse_enabled", defaults.mouse_enabled),
            readonly: get_bool("readonly", defaults.readonly),
            confirm_kill: get_bool("confirm_kill", defaults.confirm_kill),
            auto_update: get_bool("auto_update", defaults.auto_update),
            irix_mode: get_bool("irix_mode", defaults.irix_mode),
            count_cpus_from_one: get_bool("count_cpus_from_one", defaults.count_cpus_from_one),
        }
    }

    /// Convert config to JSON value
    fn to_json(&self) -> Value {
        let mut map = HashMap::new();

        map.insert(
            "refresh_rate_ms".to_string(),
            Value::Number(self.refresh_rate_ms.min(i64::MAX as u64) as i64),
        );
        map.insert(
            "tree_view_default".to_string(),
            Value::Bool(self.tree_view_default),
        );
        map.insert(
            "color_scheme".to_string(),
            Value::String(self.color_scheme.as_str().to_string()),
        );
        if let Some(language) = &self.language {
            map.insert("language".to_string(), Value::String(language.clone()));
        }

        map.insert(
            "show_kernel_threads".to_string(),
            Value::Bool(self.show_kernel_threads),
        );
        map.insert(
            "show_user_threads".to_string(),
            Value::Bool(self.show_user_threads),
        );
        map.insert(
            "show_program_path".to_string(),
            Value::Bool(self.show_program_path),
        );
        map.insert(
            "highlight_running".to_string(),
            Value::Bool(self.highlight_running),
        );
        map.insert(
            "highlight_large_numbers".to_string(),
            Value::Bool(self.highlight_large_numbers),
        );
        map.insert(
            "highlight_new_processes".to_string(),
            Value::Bool(self.highlight_new_processes),
        );
        map.insert(
            "highlight_duration_ms".to_string(),
            Value::Number(self.highlight_duration_ms.min(i64::MAX as u64) as i64),
        );
        map.insert(
            "highlight_basename".to_string(),
            Value::Bool(self.highlight_basename),
        );

        map.insert(
            "show_cpu_meters".to_string(),
            Value::Bool(self.show_cpu_meters),
        );
        map.insert(
            "show_memory_meter".to_string(),
            Value::Bool(self.show_memory_meter),
        );
        map.insert(
            "show_swap_meter".to_string(),
            Value::Bool(self.show_swap_meter),
        );
        map.insert(
            "show_tasks_meter".to_string(),
            Value::Bool(self.show_tasks_meter),
        );
        map.insert(
            "show_uptime_meter".to_string(),
            Value::Bool(self.show_uptime_meter),
        );
        map.insert(
            "show_load_average".to_string(),
            Value::Bool(self.show_load_average),
        );
        map.insert(
            "show_network_io".to_string(),
            Value::Bool(self.show_network_io),
        );
        map.insert("show_disk_io".to_string(), Value::Bool(self.show_disk_io));
        map.insert("show_clock".to_string(), Value::Bool(self.show_clock));
        map.insert("show_hostname".to_string(), Value::Bool(self.show_hostname));
        map.insert("show_battery".to_string(), Value::Bool(self.show_battery));
        map.insert(
            "show_gpu_meter".to_string(),
            Value::Bool(self.show_gpu_meter),
        );
        map.insert(
            "show_npu_meter".to_string(),
            Value::Bool(self.show_npu_meter),
        );

        map.insert(
            "cpu_meter_mode".to_string(),
            Value::String(self.cpu_meter_mode.as_str().to_string()),
        );
        map.insert(
            "memory_meter_mode".to_string(),
            Value::String(self.memory_meter_mode.as_str().to_string()),
        );
        map.insert(
            "gpu_meter_mode".to_string(),
            Value::String(self.gpu_meter_mode.as_str().to_string()),
        );
        map.insert(
            "npu_meter_mode".to_string(),
            Value::String(self.npu_meter_mode.as_str().to_string()),
        );
        map.insert(
            "gpu_meter_adapter".to_string(),
            Value::String(self.gpu_meter_adapter.clone().unwrap_or_default()),
        );

        map.insert(
            "visible_columns".to_string(),
            Value::Array(
                self.visible_columns
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );

        // Serialize screen_tabs if present
        if let Some(ref tabs) = self.screen_tabs {
            let tabs_json: Vec<Value> = tabs
                .iter()
                .map(|tab| {
                    let mut tab_map = HashMap::new();
                    tab_map.insert("name".to_string(), Value::String(tab.name.clone()));
                    tab_map.insert(
                        "columns".to_string(),
                        Value::Array(
                            tab.columns
                                .iter()
                                .map(|c| Value::String(c.clone()))
                                .collect(),
                        ),
                    );
                    tab_map.insert(
                        "sort_key".to_string(),
                        Value::String(tab.sort_column.name().to_string()),
                    );
                    tab_map.insert(
                        "sort_ascending".to_string(),
                        Value::Bool(tab.sort_ascending),
                    );
                    Value::Object(tab_map)
                })
                .collect();
            map.insert("screen_tabs".to_string(), Value::Array(tabs_json));
        }

        map.insert("mouse_enabled".to_string(), Value::Bool(self.mouse_enabled));
        map.insert("readonly".to_string(), Value::Bool(self.readonly));
        map.insert("irix_mode".to_string(), Value::Bool(self.irix_mode));
        map.insert(
            "count_cpus_from_one".to_string(),
            Value::Bool(self.count_cpus_from_one),
        );
        map.insert("confirm_kill".to_string(), Value::Bool(self.confirm_kill));
        map.insert("auto_update".to_string(), Value::Bool(self.auto_update));

        Value::Object(map)
    }

    /// Reset all settings to defaults
    pub fn reset_to_defaults(&mut self) {
        *self = Self::default();
    }

    /// Get the theme for the current color scheme
    pub fn theme(&self) -> crate::ui::colors::Theme {
        self.color_scheme.theme()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_default_config() {
        let config = Config::default();
        assert_eq!(config.refresh_rate_ms, 1500);
        assert!(!config.tree_view_default);
        assert!(config.show_cpu_meters);
        assert!(config.auto_update);
    }

    #[test]
    fn test_serialization() {
        let config = Config {
            auto_update: false,
            ..Config::default()
        };
        let json_value = config.to_json();
        let json_str = json::to_string_pretty(&json_value);
        let parsed = json::parse(&json_str).unwrap();
        let loaded = Config::from_json(&parsed);
        assert_eq!(loaded.refresh_rate_ms, config.refresh_rate_ms);
        assert_eq!(loaded.tree_view_default, config.tree_view_default);
        assert_eq!(loaded.visible_columns, config.visible_columns);
        assert_eq!(loaded.show_gpu_meter, config.show_gpu_meter);
        assert_eq!(loaded.gpu_meter_mode, config.gpu_meter_mode);
        assert_eq!(loaded.show_npu_meter, config.show_npu_meter);
        assert_eq!(loaded.npu_meter_mode, config.npu_meter_mode);
        assert!(!loaded.auto_update);
    }

    #[test]
    fn injected_save_path_reports_write_failure() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("htop-win-config-test-{unique}"));
        fs::create_dir_all(&directory).unwrap();

        // A directory cannot be replaced by a regular file, giving a
        // deterministic failure even when tests run with elevated privileges.
        assert!(Config::default().save_to_path(&directory).is_err());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn interactive_meter_cycle_skips_hidden() {
        // Clicking must never make a meter vanish (issue #28): the meter's
        // click region disappears with it, so it could never be clicked back.
        assert_eq!(MeterMode::Bar.next(), MeterMode::Text);
        assert_eq!(MeterMode::Text.next(), MeterMode::Graph);
        assert_eq!(MeterMode::Graph.next(), MeterMode::Bar);
        // A meter hidden via F2 Setup (or an old config) cycles back to Bar.
        assert_eq!(MeterMode::Hidden.next(), MeterMode::Bar);
    }

    #[test]
    fn rescue_restores_meters_only_when_all_primaries_hidden() {
        // Partially hidden (deliberate Setup choice): left alone.
        let mut config = Config {
            cpu_meter_mode: MeterMode::Hidden,
            ..Config::default()
        };
        assert!(!config.rescue_hidden_meters());
        assert_eq!(config.cpu_meter_mode, MeterMode::Hidden);

        // Both primaries hidden (stranded state): every Hidden mode resets
        // to Bar, but non-hidden modes keep their configured value.
        let mut config = Config {
            cpu_meter_mode: MeterMode::Hidden,
            memory_meter_mode: MeterMode::Hidden,
            npu_meter_mode: MeterMode::Hidden,
            gpu_meter_mode: MeterMode::Graph,
            ..Config::default()
        };
        assert!(config.rescue_hidden_meters());
        assert_eq!(config.cpu_meter_mode, MeterMode::Bar);
        assert_eq!(config.memory_meter_mode, MeterMode::Bar);
        assert_eq!(config.npu_meter_mode, MeterMode::Bar);
        assert_eq!(config.gpu_meter_mode, MeterMode::Graph);

        // Primaries can also be stranded by show_* flags alone (nothing in
        // the UI exposes them; a stale false in config.json hides the meter
        // regardless of mode). The rescue re-enables them too.
        let mut config = Config {
            show_cpu_meters: false,
            show_memory_meter: false,
            ..Config::default()
        };
        assert!(config.rescue_hidden_meters());
        assert!(config.show_cpu_meters);
        assert!(config.show_memory_meter);
        assert!(config.show_swap_meter);
    }
}
