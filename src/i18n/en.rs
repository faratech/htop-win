//! The English UI text, and the list of every string a language pack can set.
//!
//! This is the only language compiled in. Other languages are JSON files in
//! `lang/` keyed by the names below and downloaded on demand (see `pack.rs`);
//! anything a pack leaves out shows the English from here.
//!
//! Rules for new text: whole sentences only (never glue translated fragments
//! together), values go in `{0}`, `{1}`, … so a translation can reorder them,
//! and no leading or trailing spaces (the drawing code adds spacing).

macro_rules! strings {
    ($($key:ident = $en:literal,)*) => {
        /// Every translatable UI string. `Copy`, so that duplicating the table
        /// is one memcpy; a derived `Clone` alone copies field by field, which
        /// added 40 KB to the exe.
        #[derive(Clone, Copy)]
        #[repr(C)]
        pub struct Strings {
            $(pub $key: &'static str,)*
        }

        /// The built-in English table.
        pub static EN: Strings = Strings { $($key: $en,)* };

        /// Field names in declaration order: the keys of a pack's `strings`.
        pub(super) static KEYS: &[&str] = &[$(stringify!($key),)*];
    };
}

const _: () = assert!(
    std::mem::size_of::<Strings>() == std::mem::size_of_val(KEYS),
    "Strings must hold nothing but string slices"
);

impl Strings {
    /// The strings in `KEYS` order.
    pub(super) fn values(&self) -> &[&'static str] {
        // SAFETY: `Strings` is `repr(C)` and, per the assertion above, exactly
        // `KEYS.len()` consecutive `&'static str` fields.
        unsafe { std::slice::from_raw_parts((self as *const Self).cast(), KEYS.len()) }
    }

    /// Every string's name, English and text here.
    pub fn entries(&self) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
        let values = EN.values().iter().zip(self.values());
        (KEYS.iter().zip(values)).map(|(key, (english, value))| (*key, *english, *value))
    }

    /// Mutable form of [`Self::values`].
    pub(super) fn values_mut(&mut self) -> &mut [&'static str] {
        // SAFETY: as in `values`; `&mut self` makes the borrow unique.
        unsafe { std::slice::from_raw_parts_mut((self as *mut Self).cast(), KEYS.len()) }
    }
}

strings! {
    // Function key bar. Main-screen labels are best kept to 6 cells.
    key_help = "Help",
    key_setup = "Setup",
    key_search = "Search",
    key_filter = "Filter",
    key_tree = "Tree",
    key_sort = "SortBy",
    // F7. "Nice -" RAISES priority; translate the effect, not the sign.
    key_raise_priority = "Nice -",
    // F8. "Nice +" LOWERS priority.
    key_lower_priority = "Nice +",
    key_kill = "Kill",
    key_quit = "Quit",
    key_done = "Done",
    key_cancel = "Cancel",
    key_next = "Next",
    key_select = "Select",
    key_suspend = "Suspend",
    key_resume = "Resume",
    key_reset = "Reset",
    // Applies the chosen priority.
    key_set = "Set",
    key_close = "Close",
    key_scroll = "Scroll",
    key_back = "Back",
    key_toggle = "Toggle",
    // Moves a column left or right in the table; nothing to do with sorting.
    key_order = "Order",
    key_all = "All",
    key_none = "None",
    key_apply = "Apply",
    key_adjust = "Adjust",

    // Status line
    status_error = "ERROR: {0}",
    status_update_ready = "[Update v{0} ready - restart to apply]",
    status_focus_header = "[Focus:Header]",
    status_focus_footer = "[Focus:Footer]",
    status_paused = "[PAUSED]",
    status_follow = "[Follow:{0}]",
    status_user = "User: {0}",
    status_tree = "[Tree]",
    status_tagged = "[{0} tagged]",
    status_sort = "Sort: {0}",
    label_filter = "Filter:",
    label_search = "Search:",

    // Header
    // Number of processes, then of threads.
    meter_tasks = "Tasks:",
    meter_threads = "thr",
    meter_running = "{0} running",
    meter_uptime = "Uptime:",
    meter_uptime_day = "{0} day, {1}",
    meter_uptime_days = "{0} days, {1}",
    meter_host = "Host:",
    // Tags in front of a meter's bar or value: the shorter, the longer the bar.
    meter_cpu = "CPU",
    meter_memory = "Mem",
    meter_swap = "Swp",
    meter_gpu = "GPU",
    meter_npu = "NPU",
    meter_network = "Net",
    meter_disk = "Dsk",
    meter_battery = "Bat",
    // Disk bytes per second, read and written.
    meter_disk_read = "R:",
    meter_disk_write = "W:",

    // Names of the two built-in screen tabs
    tab_main = "Main",
    tab_io = "I/O",

    // Process table headings, at most 9 cells. A heading wider than the values
    // widens its column, at the cost of the command column.
    col_pid = "PID",
    col_ppid = "PPID",
    col_user = "USER",
    col_priority = "PRI",
    col_class = "CLASS",
    col_threads = "THR",
    col_virtual = "VIRT",
    // Physical memory in use: Windows' "working set".
    col_resident = "RES",
    col_shared = "SHR",
    col_status = "S",
    col_cpu = "CPU%",
    col_memory = "MEM%",
    // CPU time used so far.
    col_time = "TIME+",
    // When the process started.
    col_start = "START",
    col_command = "Command",
    // Runs with administrator rights.
    col_elevated = "ELEV",
    // Processor architecture.
    col_arch = "ARCH",
    // Windows efficiency mode.
    col_efficiency = "ECO",
    col_handles = "HNDL",
    // Bytes read and written: both per second, then each per second, then in total.
    col_io_rate = "IO_RATE",
    col_io_read_rate = "IO_R/s",
    col_io_write_rate = "IO_W/s",
    col_io_read = "IO_RD",
    col_io_write = "IO_WR",
    col_gpu = "GPU%",
    col_gpu_memory = "GPU-MEM",
    col_npu = "NPU%",
    col_npu_memory = "NPU-MEM",

    // Priority classes in the process table, at most 6 cells
    class_idle = "Idle",
    class_below_normal = "BelowN",
    class_normal = "Normal",
    class_above_normal = "AboveN",
    class_high = "High",
    class_realtime = "Rltm",

    // Process states in the process table, at most 4 cells. English uses the
    // letters of Unix `top`; the state_ strings below spell them out.
    cell_running = "R",
    cell_sleeping = "S",
    cell_disk_wait = "D",
    cell_idle = "I",
    cell_zombie = "Z",
    cell_stopped = "T",
    cell_unknown = "?",

    // Dialog titles
    title_help = "Help",
    title_search = "Search",
    title_filter = "Filter",
    title_sort = "Sort by",
    title_kill = "Force Terminate Process",
    title_reset = "Reset Settings",
    title_priority = "Set Priority: PID: {0} - {1}",
    title_setup = "Setup (Enter to toggle, Esc to close)",
    title_error = "Error",
    title_users = "Filter by User",
    title_environment = "Environment",
    title_colors = "Color Scheme",
    title_gpu = "GPU Meter Adapter",
    title_path = "Executable Path (w to close)",
    title_columns = "Columns (Space to toggle)",
    title_affinity = "CPU Affinity",
    title_language = "Language",

    // Force-terminate dialog
    kill_ask_one = "Force terminate this process?",
    kill_ask_many = "Force terminate {0} tagged processes?",
    kill_more = "... and {0} more",
    kill_pid = "PID:",
    kill_name = "Name:",
    kill_command = "Cmd:",
    kill_unavailable = "(unavailable)",
    action_kill = "Kill",
    action_suspend = "Suspend",
    action_resume = "Resume",
    action_cancel = "Cancel",

    // Reset dialog
    reset_ask = "Reset all settings to default values?",
    reset_note = "This will restore default colors, columns, and meters.",
    action_reset = "Yes, reset",

    // Priority dialog
    priority_idle = "Idle",
    priority_below_normal = "Below Normal",
    priority_normal = "Normal",
    priority_above_normal = "Above Normal",
    priority_high = "High",
    priority_realtime = "Realtime",
    priority_base = "(base priority: {0})",
    priority_efficiency = "[E] Efficiency Mode:",
    priority_efficiency_on = "ON",
    priority_efficiency_off = "OFF",
    priority_efficiency_unknown = "Unknown (read unsupported on this OS)",
    priority_hint = "↑↓ select, E efficiency, Enter apply, Esc cancel",

    // Setup
    section_general = "General",
    section_processes = "Process Display",
    section_meters = "Meters & Hardware",
    section_safety = "Safety & Maintenance",
    setup_refresh_rate = "Refresh rate",
    setup_auto_update = "Automatic updates",
    setup_mouse = "Mouse support",
    setup_language = "Language",
    setup_color_scheme = "Color scheme",
    setup_tree_view = "Tree view",
    setup_program_path = "Show program path",
    setup_highlight_basename = "Highlight program basename",
    setup_user_threads = "Show user threads",
    setup_kernel_threads = "Show kernel threads",
    setup_highlight_new = "Highlight new processes",
    setup_highlight_large = "Highlight large numbers",
    setup_irix_mode = "Irix CPU% mode (N×100%)",
    setup_count_from_one = "Count CPUs from 1",
    setup_columns = "Configure columns",
    setup_cpu_meter = "CPU meter mode",
    setup_memory_meter = "Memory meter mode",
    setup_gpu_meter = "GPU meter mode",
    setup_gpu_adapter = "GPU meter adapter",
    setup_npu_meter = "NPU meter mode",
    setup_confirm_kill = "Confirm force terminate",
    setup_reset = "Reset all settings",
    yes = "Yes",
    no = "No",
    mode_bar = "Bar",
    mode_text = "Text",
    mode_graph = "Graph",
    mode_hidden = "Hidden",
    scheme_default = "Default",
    scheme_monochrome = "Monochrome",
    scheme_black_on_white = "Black on White",
    scheme_light_terminal = "Light Terminal",
    scheme_midnight = "Midnight",
    scheme_blacknight = "Blacknight",
    // For terminals that show gray wrongly.
    scheme_broken_gray = "Broken Gray",
    scheme_nord = "Nord",
    gpu_auto = "Auto",
    gpu_auto_long = "Auto (most VRAM)",
    columns_hint = "Shift+↑↓ to reorder",
    users_all = "[All users]",

    // Process details
    info_process = "PROCESS",
    info_scheduling = "SCHEDULING",
    info_resources = "RESOURCES",
    info_disk = "DISK I/O",
    info_accelerators = "GPU & ACCELERATORS",
    info_paths = "PATHS",
    info_pid = "PID",
    info_parent_pid = "Parent PID",
    info_name = "Name",
    info_user = "User",
    info_status = "Status",
    info_architecture = "Architecture",
    info_base_priority = "Base Priority",
    info_priority_class = "Priority Class",
    info_elevated = "Elevated",
    info_efficiency = "Efficiency Mode",
    info_threads = "Threads",
    info_handles = "Handles",
    info_cpu_usage = "CPU Usage",
    info_memory_usage = "Memory Usage",
    info_virtual_memory = "Virtual Memory",
    info_resident_memory = "Resident Memory",
    info_shared_memory = "Shared Memory",
    info_cpu_time = "CPU Time",
    info_read_rate = "Read Rate",
    info_write_rate = "Write Rate",
    info_read_total = "Read (total)",
    info_write_total = "Write (total)",
    info_gpu_usage = "GPU Usage",
    info_gpu_memory = "GPU Memory",
    info_npu_usage = "NPU Usage",
    info_npu_memory = "NPU Memory",
    info_executable = "Executable",
    info_access_denied = "(access denied)",
    info_native = "Native",
    info_efficiency_unknown = "Unknown (unsupported on this OS)",
    info_hint = "Esc/q close   ↑/↓ PgUp/PgDn scroll",
    state_running = "Running",
    state_sleeping = "Sleeping",
    // Waiting for Windows to read memory back from disk.
    state_disk_wait = "Waiting for disk",
    state_idle = "Idle",
    state_zombie = "Zombie",
    state_stopped = "Stopped",
    state_not_exposed = "Unknown (not exposed by Windows native process query)",
    unknown = "Unknown",

    // Error, environment and path dialogs
    error_hint = "↑/↓ PgUp/PgDn scroll; other keys dismiss",
    error_hint_short = "↑/↓ scroll; Esc close",
    environment_unavailable = "Environment inspection is not implemented.",
    environment_close = "Press Esc to close",
    process_gone = "Process is no longer available.",
    path_process = "Process: {0} (PID: {1})",
    path_label = "Executable path (or process name):",
    path_no_process = "No process selected",

    // Language picker
    language_download = "(download)",
    language_downloading = "Downloading {0}...",
    language_set = "Language set to {0}",
    language_failed = "Could not download {0}: {1}",

    // Messages
    readonly_kill = "Readonly mode: cannot kill processes",
    readonly_suspend = "Readonly mode: cannot suspend processes",
    readonly_resume = "Readonly mode: cannot resume processes",
    readonly_priority = "Readonly mode: cannot change process priority",
    readonly_efficiency = "Readonly mode: cannot change process efficiency mode",
    readonly_affinity = "Readonly mode: cannot change CPU affinity",
    kill_failed = "Failed to terminate {0} ({1}): {2}",
    kill_done = "Force terminated {0}/{1} processes ({2} failed)",
    suspend_failed = "Failed to suspend {0} ({1}): {2}",
    suspend_done = "Suspended {0}",
    suspend_done_many = "Suspended {0} processes",
    resume_failed = "Failed to resume {0} ({1}): {2}",
    resume_done = "Resumed {0}",
    resume_done_many = "Resumed {0} processes",
    // {0} is a process ID here.
    priority_failed = "Failed to set priority for {0}: {1}",
    priority_done = "Priority set to {0} for {1}",
    priority_done_many = "Priority set to {0} for {1} processes",
    efficiency_failed = "Failed to set efficiency mode: {0}",
    efficiency_enabled = "Efficiency mode enabled for {0}",
    efficiency_disabled = "Efficiency mode disabled for {0}",
    efficiency_enabled_many = "Efficiency mode enabled for {0} processes",
    efficiency_disabled_many = "Efficiency mode disabled for {0} processes",
    efficiency_enabled_partly = "Efficiency mode enabled: {0} succeeded, {1} failed",
    efficiency_disabled_partly = "Efficiency mode disabled: {0} succeeded, {1} failed",
    affinity_failed = "Failed to set affinity: {0}",
    affinity_done = "CPU affinity updated for PID {0}",
    affinity_done_many = "CPU affinity updated for {0} processes",
    affinity_empty = "Cannot set empty affinity mask",
    affinity_too_many_cpus = "CPU affinity editing is not supported on systems with more than 64 logical CPUs",
    owners_loading = "Loading process owners...",
    last_column = "At least one process column must remain visible",
    save_failed = "Failed to save config: {0}",
    settings_reset = "Settings reset to defaults",
    header_hidden = "Header hidden - press # to restore",
    header_restored = "Hidden header meters restored",
    cpu_mode_irix = "CPU%: Irix mode (100% per core)",
    cpu_mode_solaris = "CPU%: Solaris mode (100% total)",
    location_unavailable = "Cannot open location for '{0}': path unavailable (access denied or system process)",
    // Stands in for the name in the message above.
    location_no_process = "process",
    location_missing = "Path not found on disk: {0}",
    location_not_local = "Not opening {0}: not a plain path on a local disk (y copies the path)",
    location_opened = "Opened in Explorer: {0}",
    location_failed = "Failed to launch Explorer: {0}",
    copied_path = "Copied path to clipboard: {0}",
    copied_pid = "Copied PID {0} to clipboard",
    clip_not_started = "Failed to run clip: {0}",
    clip_not_finished = "Failed waiting for clip: {0}",
    clip_failed = "clip command failed",
    update_downloaded = "Update v{0} downloaded. Restart to apply.",
    update_none = "v{0} Up-to-date!",
    update_failed = "Update check failed: {0}",

    // Help screen. Lines after a `\n` in the notes are indented further.
    help_intro = "htop-win - Interactive Process Viewer for Windows",
    help_scroll = "Use Up/Down or PgUp/PgDown to scroll this help.",
    help_close = "Press Esc or q to close.",

    help_navigation = "NAVIGATION",
    help_next_tab = "Switch to next screen tab (Main / I/O)",
    help_previous_tab = "Switch to previous screen tab",
    // Selects another process; the processes themselves stay where they are.
    help_move = "Move selection up/down",
    help_focus = "Navigate within focused region",
    help_activate = "Activate focused element",
    help_page = "Page up/down",
    help_first_last = "Go to first/last process",
    help_pid_digits = "Incremental PID search",

    help_function_keys = "FUNCTION KEYS",
    help_f1 = "Show this help",
    help_f2 = "Setup menu (settings, color schemes)",
    help_f3 = "Search processes (live search)",
    help_f4 = "Filter processes (hide non-matching)",
    help_f5 = "Toggle tree view",
    help_f6 = "Select sort column",
    help_f7 = "Raise priority (dialog, Enter to apply)",
    help_f8 = "Lower priority (dialog, Enter to apply)",
    help_f9 = "Force terminate selected/tagged process(es)",
    help_quit = "Quit",

    help_tagging = "TAGGING & SELECTION",
    help_tag = "Tag/untag process and move down",
    help_tag_children = "Tag process with all its children",
    help_tag_name = "Tag all processes with same name",
    help_tag_visible = "Toggle tag on all visible processes",
    help_untag = "Untag all processes",
    help_user_filter = "Filter by user (show user list)",
    help_follow = "Toggle follow mode (track selected PID)",
    help_tag_note = "Note: Tagged processes show a yellow ● indicator and are\nforce terminated together with F9. Count in status bar.",

    help_tree = "TREE VIEW (when enabled with F5)",
    help_expand = "Expand selected tree node",
    help_collapse = "Collapse selected tree node",
    help_expand_all = "Toggle expand/collapse all nodes",
    help_collapse_parent = "Collapse to parent",
    help_tag_branch = "Toggle tag for entire branch (parent + children)",

    help_search_sort = "SEARCH & SORT",
    help_find_next = "Find next search match",
    help_find_previous = "Find previous search match",
    help_clear_search = "Clear search highlight",
    help_sort_pid = "Sort by PID",
    help_sort_cpu = "Sort by CPU%",
    help_sort_memory = "Sort by Memory%",
    help_sort_time = "Sort by Time",
    help_sort_reverse = "Reverse sort order",

    help_actions = "PROCESS ACTIONS",
    help_details = "Show details (or toggle expand/collapse in tree)",
    help_scroll_command = "Scroll wide command lines horizontally",
    help_environment = "Show process environment variables",
    help_efficiency = "Toggle Windows Efficiency Mode (EcoQoS)",
    help_kill_suspend = "Kill / Suspend / Resume selected or tagged",
    help_open_location = "Open file location in Windows Explorer",
    help_copy_path = "Copy executable path to clipboard",
    help_copy_pid = "Copy PID to clipboard",
    help_wrap_path = "Wrap executable path",
    help_affinity = "Set CPU affinity",
    help_irix = "Toggle Irix / Solaris CPU% mode",
    help_show_help = "Show this help screen",
    help_pause = "Pause/resume process list updates",

    help_display = "DISPLAY OPTIONS",
    help_toggle_header = "Toggle header meters visibility",
    help_toggle_path = "Toggle program path display",
    help_kernel_threads = "Toggle kernel threads visibility",
    help_user_threads = "Toggle user threads visibility",
    help_redraw = "Redraw/refresh screen",
    help_gpu_note = "Note: On machines with a GPU or NPU, GPU and NPU meters appear\nin the header; GPU% / GPU-MEM and NPU% / NPU-MEM process\ncolumns can be enabled via F2 > Configure columns.",

    help_mouse = "MOUSE",
    mouse_click_process = "Click process",
    help_click_process = "Select process",
    mouse_double_click = "Double-click",
    help_double_click = "Open process details (or tag branch in tree mode)",
    mouse_right_click = "Right-click",
    help_right_click = "Tag/untag process (for batch termination)",
    mouse_middle_click = "Middle-click",
    help_middle_click = "Open force-terminate dialog for process",
    mouse_click_header = "Click header",
    help_click_header = "Sort by column",
    mouse_click_meter = "Click meter",
    help_click_meter = "Cycle meter mode (Bar/Text/Graph)",
    mouse_click_key = "Click F-key",
    help_click_key = "Trigger function key action",
    mouse_scroll = "Scroll",
    help_mouse_scroll = "Scroll process list (or dialog content)",
    mouse_click_row = "Click dialog row",
    help_click_row = "Select item (double-click to activate)",
    mouse_click_outside = "Click outside",
    help_click_outside = "Close dialog",

    help_command_line = "COMMAND LINE OPTIONS",
    help_opt_delay = "Refresh rate in milliseconds",
    help_opt_user = "Filter by user",
    help_opt_tree = "Start in tree view",
    help_opt_sort = "Initial sort column",
    help_opt_pid = "Show only specific PIDs",
    help_opt_filter = "Initial filter string",
    help_opt_iterations = "Exit after N updates",
    help_opt_no_mouse = "Disable mouse support",
    help_opt_no_color = "Monochrome mode",
    help_opt_no_meters = "Hide header meters",
    help_opt_readonly = "Disable process mutation operations",

    help_general = "GENERAL",
    help_escape = "Close dialog / cancel operation",

    // `--help`. A line after a `\n` continues below the first.
    cli_about = "Interactive process viewer for Windows",
    cli_usage = "USAGE: htop-win [OPTIONS]",
    cli_options = "OPTIONS:",
    cli_delay = "Refresh rate in milliseconds (default: 1500)",
    cli_user = "Show only processes owned by USER",
    cli_tree = "Start in tree view mode",
    cli_sort = "Sort by any column (alias: --sort-key; use -s help)",
    cli_no_mouse = "Disable mouse support",
    cli_no_color = "Use monochrome mode",
    cli_pid = "Show only specific PIDs (comma-separated)",
    cli_filter = "Initial filter pattern (supports regex)",
    cli_iterations = "Exit after N updates (alias: --iterations)",
    cli_no_meters = "Hide header meters",
    cli_benchmark = "Run N iterations (default 20) and print timing stats\n(refresh 10 ms unless -d is given)",
    cli_benchmark_alias = "Alias with a separate iteration value",
    cli_readonly = "Disable process mutation operations",
    cli_lang = "UI language for this run (use --lang help to list;\na .json file tests a language pack)",
    cli_inefficient = "Disable Efficiency Mode (run at normal priority)",
    cli_highlight = "Highlight process changes (seconds; alias: --highlight)",
    cli_install = "Install for the current user and add it to PATH",
    cli_update = "Check for updates and install if available",
    cli_no_auto_update = "Disable automatic background updates",
    cli_force = "Force install/update even if same version",
    cli_gpu_debug = "Print GPU/NPU adapter diagnostics and exit",
    cli_cpu_debug = "Print CPU / processor-group diagnostics and exit",
    cli_help = "Print help",
    cli_version = "Print version",
}
