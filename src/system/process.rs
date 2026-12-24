#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(not(windows))]
use std::time::Duration;

#[cfg(windows)]
use super::native::{SystemProcess, filetime_to_unix};

#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, GetLastError, HANDLE, SetLastError,
    WIN32_ERROR,
};
#[cfg(windows)]
use windows::Win32::Security::{
    AdjustTokenPrivileges, GetTokenInformation, LUID_AND_ATTRIBUTES, LookupAccountSidW,
    LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SID_NAME_USE, TOKEN_ADJUST_PRIVILEGES,
    TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
#[cfg(windows)]
use windows::Win32::System::SystemInformation::{
    IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386,
};
#[cfg(windows)]
use windows::Win32::System::Threading::IO_COUNTERS;
#[cfg(windows)]
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess,
    GetProcessInformation, GetProcessIoCounters, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, IsWow64Process2, NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken,
    PROCESS_ACCESS_RIGHTS, PROCESS_MACHINE_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_TERMINATE, ProcessMachineTypeInfo, ProcessPowerThrottling, QueryFullProcessImageNameW,
    REALTIME_PRIORITY_CLASS, SetPriorityClass, TerminateProcess,
};
#[cfg(windows)]
use windows::core::PWSTR;

/// Enable SeDebugPrivilege to access process information for service accounts
/// This allows reading tokens for NETWORK SERVICE, LOCAL SERVICE, etc.
/// Only succeeds if running as Administrator
#[cfg(windows)]
pub fn enable_debug_privilege() -> bool {
    use windows::core::w;
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return false;
        }

        let mut luid = windows::Win32::Foundation::LUID::default();
        // SE_DEBUG_NAME = "SeDebugPrivilege"
        if LookupPrivilegeValueW(None, w!("SeDebugPrivilege"), &mut luid).is_err() {
            let _ = CloseHandle(token);
            return false;
        }

        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };

        SetLastError(WIN32_ERROR(0));
        let result = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None).is_ok()
            && GetLastError().0 != 1300; // ERROR_NOT_ALL_ASSIGNED
        let _ = CloseHandle(token);
        result
    }
}

#[cfg(not(windows))]
pub fn enable_debug_privilege() -> bool {
    false
}

/// Check if an executable has been modified or deleted since a process started.
/// Returns (exe_updated, exe_deleted) like htop's red basename highlighting.
/// Delegates to unified cache module.
#[cfg(windows)]
#[inline]
fn check_exe_status(exe_path: &str, start_time_100ns: u64) -> (bool, bool) {
    // Staggered: jittered deadlines + per-tick stat budget (see cache.rs).
    super::cache::CACHE.check_exe_status_staggered(exe_path, start_time_100ns)
}

#[cfg(not(windows))]
fn check_exe_status(_exe_path: &str, _start_time_100ns: u64) -> (bool, bool) {
    (false, false)
}

// Common usernames as UTF-16 for fast comparison (avoids UTF-16 to UTF-8 conversion)
#[cfg(windows)]
const SYSTEM_UTF16: [u16; 6] = [0x53, 0x59, 0x53, 0x54, 0x45, 0x4D]; // "SYSTEM"
#[cfg(windows)]
const LOCAL_SERVICE_UTF16: [u16; 13] = [
    0x4C, 0x4F, 0x43, 0x41, 0x4C, 0x20, 0x53, 0x45, 0x52, 0x56, 0x49, 0x43, 0x45,
]; // "LOCAL SERVICE"
#[cfg(windows)]
const NETWORK_SERVICE_UTF16: [u16; 15] = [
    0x4E, 0x45, 0x54, 0x57, 0x4F, 0x52, 0x4B, 0x20, 0x53, 0x45, 0x52, 0x56, 0x49, 0x43, 0x45,
]; // "NETWORK SERVICE"

// Pre-allocated shared Arc<str> instances for common usernames so every
// process owned by SYSTEM / LOCAL SERVICE / NETWORK SERVICE bumps a refcount
// instead of allocating a new heap Arc<str> on every refresh.
#[cfg(windows)]
static SYSTEM_ARC: std::sync::LazyLock<Arc<str>> = std::sync::LazyLock::new(|| Arc::from("SYSTEM"));
#[cfg(windows)]
static LOCAL_SERVICE_ARC: std::sync::LazyLock<Arc<str>> =
    std::sync::LazyLock::new(|| Arc::from("LOCAL SERVICE"));
#[cfg(windows)]
static NETWORK_SERVICE_ARC: std::sync::LazyLock<Arc<str>> =
    std::sync::LazyLock::new(|| Arc::from("NETWORK SERVICE"));
#[cfg(windows)]
static DASH_ARC: std::sync::LazyLock<Arc<str>> = std::sync::LazyLock::new(|| Arc::from("-"));
#[cfg(windows)]
static EMPTY_ARC: std::sync::LazyLock<Arc<str>> = std::sync::LazyLock::new(|| Arc::from(""));

/// Intern a username from UTF-16, avoiding conversion and allocation for common names
#[cfg(windows)]
#[inline]
fn intern_username_utf16(name: &[u16]) -> Arc<str> {
    if name == SYSTEM_UTF16 {
        return Arc::clone(&SYSTEM_ARC);
    }
    if name == LOCAL_SERVICE_UTF16 {
        return Arc::clone(&LOCAL_SERVICE_ARC);
    }
    if name == NETWORK_SERVICE_UTF16 {
        return Arc::clone(&NETWORK_SERVICE_ARC);
    }
    Arc::from(String::from_utf16_lossy(name))
}

/// Clean up caches by removing entries for PIDs that no longer exist
/// Delegates to unified cache module
#[cfg(windows)]
pub fn cleanup_stale_caches(current_pids: &std::collections::HashSet<u32>) {
    super::cache::CACHE.cleanup(current_pids);
}

/// Process architecture
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProcessArch {
    #[default]
    Native, // Native architecture (matches OS)
    X86,   // 32-bit x86 (WoW64 on x64/ARM64)
    X64,   // x64 running on ARM64 via emulation
    ARM64, // Native ARM64
}

impl ProcessArch {
    /// Sort rank matching the byte order of [`ProcessArch::as_str`]
    /// (`""` < `"ARM"` < `"x64"` < `"x86"`), so sorting compares one byte
    /// instead of two display strings. NOT the declaration order.
    pub fn sort_rank(&self) -> u8 {
        match self {
            ProcessArch::Native => 0,
            ProcessArch::ARM64 => 1,
            ProcessArch::X64 => 2,
            ProcessArch::X86 => 3,
        }
    }

    /// Short display string for the architecture
    pub fn as_str(&self) -> &'static str {
        match self {
            ProcessArch::Native => "",
            ProcessArch::X86 => "x86",
            ProcessArch::X64 => "x64",
            ProcessArch::ARM64 => "ARM",
        }
    }
}

/// Stable identity for a Windows process. PIDs are reusable, so process actions
/// must pair them with the creation timestamp captured from the same snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub create_time_100ns: u64,
}

/// Metadata fields an enrichment pass is allowed to query. Canonical
/// all-process passes use only their active filter/sort dependencies; visible
/// rows request the full set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessEnrichmentRequirements {
    pub user: bool,
    pub elevation: bool,
    pub arch: bool,
    pub efficiency: bool,
    pub exe_path: bool,
}

impl ProcessEnrichmentRequirements {
    const USER: u8 = 1 << 0;
    const ELEVATION: u8 = 1 << 1;
    const ARCH: u8 = 1 << 2;
    const EFFICIENCY: u8 = 1 << 3;
    const EXE_PATH: u8 = 1 << 4;

    pub fn visible(fetch_exe_path: bool) -> Self {
        Self {
            user: true,
            elevation: true,
            arch: true,
            efficiency: true,
            exe_path: fetch_exe_path,
        }
    }

    pub fn any(self) -> bool {
        self.user || self.elevation || self.arch || self.efficiency || self.exe_path
    }

    pub fn bits(self) -> u8 {
        (u8::from(self.user) * Self::USER)
            | (u8::from(self.elevation) * Self::ELEVATION)
            | (u8::from(self.arch) * Self::ARCH)
            | (u8::from(self.efficiency) * Self::EFFICIENCY)
            | (u8::from(self.exe_path) * Self::EXE_PATH)
    }

    pub fn from_bits(bits: u8) -> Self {
        Self {
            user: bits & Self::USER != 0,
            elevation: bits & Self::ELEVATION != 0,
            arch: bits & Self::ARCH != 0,
            efficiency: bits & Self::EFFICIENCY != 0,
            exe_path: bits & Self::EXE_PATH != 0,
        }
    }

    pub fn contains(self, required: Self) -> bool {
        self.bits() & required.bits() == required.bits()
    }
}

#[cfg(windows)]
#[inline]
fn filetime_value(value: FILETIME) -> u64 {
    ((value.dwHighDateTime as u64) << 32) | value.dwLowDateTime as u64
}

#[cfg(windows)]
fn process_creation_time(handle: HANDLE) -> windows::core::Result<u64> {
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe {
        GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user)?;
    }
    Ok(filetime_value(creation))
}

/// Open the process once, verify its creation time, and return that same handle
/// for the requested operation. This closes the PID-reuse TOCTOU window that
/// would remain if verification and mutation opened separate handles.
#[cfg(windows)]
fn open_verified_process(
    identity: ProcessIdentity,
    access: PROCESS_ACCESS_RIGHTS,
) -> Result<HANDLE, String> {
    if identity.create_time_100ns == 0 {
        return Err(format!(
            "Cannot verify process {} because its creation time is unavailable",
            identity.pid
        ));
    }

    unsafe {
        let handle = OpenProcess(
            access | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            identity.pid,
        )
        .map_err(|e| format!("Cannot open process: {e}"))?;
        if handle.is_invalid() {
            return Err(format!(
                "Cannot open process {} (access denied or not found)",
                identity.pid
            ));
        }

        let creation = match process_creation_time(handle) {
            Ok(creation) => creation,
            Err(error) => {
                let _ = CloseHandle(handle);
                return Err(format!("Cannot verify process identity: {error}"));
            }
        };
        if creation != identity.create_time_100ns {
            let _ = CloseHandle(handle);
            return Err(format!(
                "Process {} exited and its PID was reused",
                identity.pid
            ));
        }
        Ok(handle)
    }
}

// ============================================================================
// Helper functions to reduce code duplication
// ============================================================================

/// Open a process handle preferring PROCESS_QUERY_LIMITED_INFORMATION first
/// (succeeds for far more processes in a single syscall; every metadata query
/// we run works with limited query access on Vista+).
#[cfg(windows)]
#[inline]
fn open_process_query(pid: u32) -> Option<HANDLE> {
    unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) if !h.is_invalid() => Some(h),
            _ => match OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) {
                Ok(h) if !h.is_invalid() => Some(h),
                _ => None,
            },
        }
    }
}

/// Open a query handle with the existing access fallback, then verify that
/// same handle before collecting data for a snapshot identity. This hot-path
/// variant needs no formatted errors or allocations.
#[cfg(windows)]
pub(crate) fn open_verified_process_query(identity: ProcessIdentity) -> Option<HANDLE> {
    if identity.create_time_100ns == 0 {
        return None;
    }
    let handle = open_process_query(identity.pid)?;
    if process_creation_time(handle).ok() == Some(identity.create_time_100ns) {
        Some(handle)
    } else {
        unsafe {
            let _ = CloseHandle(handle);
        }
        None
    }
}

/// Query the full executable path from a process handle
#[cfg(windows)]
#[inline]
fn query_exe_path(handle: HANDLE) -> String {
    query_exe_path_with(|buffer, size| unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), size)
    })
}

/// Keep the buffer policy separate from the syscall so failures can be tested
/// without creating an executable at a very long Windows path.
#[cfg(windows)]
fn query_exe_path_with(
    mut query: impl FnMut(&mut [u16], &mut u32) -> windows::core::Result<()>,
) -> String {
    const MAX_CAPACITY: usize = 32768;
    let mut capacity = 1024usize;
    loop {
        let mut buffer = vec![0u16; capacity];
        let mut size = buffer.len() as u32;
        match query(&mut buffer, &mut size) {
            Ok(()) => return String::from_utf16_lossy(&buffer[..size as usize]),
            Err(err) => {
                // QueryFullProcessImageNameW only defines the output length on
                // success. An undersized buffer can leave `size` unchanged, so
                // grow geometrically instead of treating it as a required size.
                if err.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() || capacity == MAX_CAPACITY
                {
                    return String::new();
                }
                capacity = (capacity * 2).min(MAX_CAPACITY);
            }
        }
    }
}

/// Query the full process command line (executable + arguments) using
/// `NtQueryInformationProcess(ProcessCommandLineInformation = 60)`, which
/// succeeds on Windows 8.1+ with only `PROCESS_QUERY_LIMITED_INFORMATION`.
#[cfg(windows)]
fn query_command_line(handle: HANDLE) -> Option<Arc<str>> {
    use windows::Win32::Foundation::UNICODE_STRING;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process_handle: HANDLE,
            process_information_class: u32,
            process_information: *mut std::ffi::c_void,
            process_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
    const MAX_CMDLINE_BYTES: usize = 65_536;

    let mut buf: Vec<u64> = vec![0u64; 512 / 8];
    for _ in 0..2 {
        let mut ret_len = 0u32;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr().cast(),
                (buf.len() * std::mem::size_of::<u64>()) as u32,
                &mut ret_len,
            )
        };
        if status >= 0 {
            if (buf.len() * std::mem::size_of::<u64>()) < std::mem::size_of::<UNICODE_STRING>() {
                return None;
            }
            let us = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
            if us.Length == 0 || us.Buffer.is_null() {
                return None;
            }
            let units = (us.Length / 2) as usize;
            let slice = unsafe { std::slice::from_raw_parts(us.Buffer.0, units) };
            let cmd = String::from_utf16_lossy(slice);
            let trimmed = cmd.trim();
            return (!trimmed.is_empty()).then(|| Arc::from(trimmed));
        }
        // STATUS_INFO_LENGTH_MISMATCH (0xC0000004) or STATUS_BUFFER_TOO_SMALL (0xC0000023)
        let code = status as u32;
        if (code == 0xC000_0004 || code == 0xC000_0023)
            && ret_len > 0
            && (ret_len as usize) <= MAX_CMDLINE_BYTES
        {
            buf.resize((ret_len as usize).div_ceil(8), 0);
            continue;
        }
        return None;
    }
    None
}

/// Next `(name_capacity, domain_capacity)` in TCHARs for a retried
/// `LookupAccountSidW` call after it reported `ERROR_INSUFFICIENT_BUFFER`.
///
/// On that error the API stores the required length (in TCHARs, including the
/// terminating null) in each size argument, but a side whose buffer was already
/// large enough may be left at its input value, so each capacity takes the
/// maximum of the old and reported size. Returns `None` when the report cannot
/// be trusted - nothing reported, no growth over what we already had, or an
/// implausibly huge value - so callers bail out instead of looping forever or
/// over-allocating.
fn lookup_account_retry_sizes(
    old_name_cap: u32,
    old_domain_cap: u32,
    name_needed: u32,
    domain_needed: u32,
) -> Option<(u32, u32)> {
    // Real account and domain names are far below this; treat anything larger
    // as garbage rather than trusting it for an allocation.
    const MAX_CHARS: u32 = 32768;
    if name_needed > MAX_CHARS || domain_needed > MAX_CHARS {
        return None;
    }
    let new_name_cap = name_needed.max(old_name_cap);
    let new_domain_cap = domain_needed.max(old_domain_cap);
    if new_name_cap <= old_name_cap && new_domain_cap <= old_domain_cap {
        return None; // No growth: retrying with these sizes would fail the same way.
    }
    // Room for the terminating null whether or not the reported size included it.
    Some((new_name_cap + 1, new_domain_cap + 1))
}

/// Extract username from an already-opened token handle (avoids duplicate OpenProcess)
#[cfg(windows)]
fn get_user_from_token(token_handle: HANDLE) -> Option<Arc<str>> {
    unsafe {
        // Get token user info - first call to get required size
        let mut token_info_len: u32 = 0;
        let _ = GetTokenInformation(token_handle, TokenUser, None, 0, &mut token_info_len);

        if (token_info_len as usize) < std::mem::size_of::<TOKEN_USER>() {
            return None;
        }

        // Allocate buffer and get token info
        let mut token_info: Vec<usize> =
            vec![0; (token_info_len as usize).div_ceil(std::mem::size_of::<usize>())];
        if GetTokenInformation(
            token_handle,
            TokenUser,
            Some(token_info.as_mut_ptr() as *mut _),
            token_info_len,
            &mut token_info_len,
        )
        .is_err()
            || (token_info_len as usize) < std::mem::size_of::<TOKEN_USER>()
        {
            return None;
        }

        let token_user = &*(token_info.as_ptr() as *const TOKEN_USER);

        // Look up the account name from the SID. Both the name and the domain
        // buffers have to fit in a single call, so start from a generous guess
        // and on ERROR_INSUFFICIENT_BUFFER retry once with the sizes the API
        // reported instead of losing the owner name for long account/domain
        // names. Any other error (access denied, unknown SID, ...) is permanent.
        let mut name_cap: u32 = 256;
        let mut domain_cap: u32 = 256;
        let mut sid_type = SID_NAME_USE::default();

        loop {
            let mut name: Vec<u16> = vec![0; name_cap as usize];
            let mut domain: Vec<u16> = vec![0; domain_cap as usize];
            let mut name_len = name_cap;
            let mut domain_len = domain_cap;

            match LookupAccountSidW(
                None,
                token_user.User.Sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_len,
                &mut sid_type,
            ) {
                Ok(()) => {
                    // Use interning to avoid UTF-16 conversion for common usernames
                    return Some(intern_username_utf16(&name[..name_len as usize]));
                }
                Err(err) => {
                    if err.code() != ERROR_INSUFFICIENT_BUFFER.to_hresult() {
                        return None;
                    }
                    // Capacities only ever grow here and are clamped by
                    // `lookup_account_retry_sizes`, which returns `None` when
                    // the API reports nothing new, so this loop terminates.
                    match lookup_account_retry_sizes(name_cap, domain_cap, name_len, domain_len) {
                        Some((next_name_cap, next_domain_cap)) => {
                            name_cap = next_name_cap;
                            domain_cap = next_domain_cap;
                        }
                        None => return None,
                    }
                }
            }
        }
    }
}

/// Get I/O counters for a specific process (on-demand, for ProcessInfo dialog).
/// The handle is verified before it is queried so a reused PID cannot display
/// data belonging to a different process.
#[cfg(windows)]
pub fn get_process_io_counters(identity: ProcessIdentity) -> (u64, u64) {
    let handle = match open_verified_process(identity, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(h) => h,
        Err(_) => return (0, 0),
    };
    unsafe {
        let mut io = IO_COUNTERS::default();
        let result = if GetProcessIoCounters(handle, &mut io).is_ok() {
            (io.ReadTransferCount, io.WriteTransferCount)
        } else {
            (0, 0)
        };
        let _ = CloseHandle(handle);
        result
    }
}

#[cfg(not(windows))]
pub fn get_process_io_counters(_identity: ProcessIdentity) -> (u64, u64) {
    (0, 0)
}

/// Get executable path for a specific process (on-demand, for ProcessInfo dialog).
#[cfg(windows)]
pub fn get_process_exe_path(identity: ProcessIdentity) -> String {
    let handle = match open_verified_process(identity, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(h) => h,
        Err(_) => return String::new(),
    };
    let result = query_exe_path(handle);
    unsafe {
        let _ = CloseHandle(handle);
    }
    result
}

#[cfg(not(windows))]
pub fn get_process_exe_path(_identity: ProcessIdentity) -> String {
    String::new()
}

/// Enriched data from Windows API for visible processes
#[cfg(windows)]
struct EnrichedProcessData {
    identity: ProcessIdentity,
    shared_mem: u64,
    efficiency_mode: bool,
    /// True only when efficiency_mode was freshly queried this pass (handle opened
    /// and GetProcessInformation ran). When false the value came from cache, so the
    /// cache's TTL timestamp must NOT be bumped — otherwise it never expires and the
    /// indicator freezes at its first-seen value for any continuously-visible process.
    efficiency_fresh: bool,
    /// True only when architecture was actually queried or is a known synthetic
    /// system-process value.
    arch_fresh: bool,
    /// True only when a non-empty executable path was actually queried or is a
    /// known synthetic system-process value.
    exe_path_fresh: bool,
    /// True only when TokenElevation returned an authoritative elevation result.
    elevation_fresh: bool,
    /// True when this pass needed a fact and could not obtain it (OpenProcess
    /// denied, or a per-fact query failed). Drives the negative-cache timestamp
    /// so the next QUERY_FAILURE_TTL_MS of refreshes skip the doomed retries.
    query_failed: bool,
    /// Distinguishes a real retry from a suppressed/cache-only pass.
    query_attempted: bool,
    is_elevated: bool,
    arch: ProcessArch,
    user: Option<Arc<str>>,
    exe_path: String,
    command_line: Option<Arc<str>>,
}

/// Enrich processes with data not available from NtQuerySystemInformation
/// (shared_mem, efficiency_mode, is_elevated, arch, user, exe_path)
/// Note: cpu_time and start_time come from NtQuerySystemInformation (in from_native) for ALL processes,
/// so we don't query them here to maintain consistency between visible and non-visible processes.
/// Call this for visible processes only to minimize Windows API calls.
/// Set `fetch_exe_path=true` only when show_program_path is enabled.
#[cfg(windows)]
pub fn enrich_processes(processes: &mut [ProcessInfo], fetch_exe_path: bool) {
    enrich_processes_for(
        processes,
        ProcessEnrichmentRequirements::visible(fetch_exe_path),
    );
}

/// Set once `GetProcessInformation(ProcessPowerThrottling)` returns
/// `ERROR_INVALID_PARAMETER` (0x80070057), which occurs on Windows 10 and
/// Windows Server 2019/2022 (builds < 22000) where reading EcoQoS state is
/// unsupported even though setting it may succeed.
#[cfg(windows)]
static EFFICIENCY_READ_UNSUPPORTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Whether the running OS supports reading Efficiency Mode (EcoQoS) state via
/// `GetProcessInformation(ProcessPowerThrottling)`.
pub fn efficiency_read_supported() -> bool {
    #[cfg(windows)]
    {
        !EFFICIENCY_READ_UNSUPPORTED.load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Whether a cached efficiency-mode reading is still within its TTL.
#[cfg(windows)]
fn cached_efficiency_fresh(
    entry: Option<&super::cache::ProcessCacheEntry>,
    now: std::time::Instant,
) -> bool {
    entry
        .and_then(|e| e.efficiency_updated)
        .is_some_and(|updated| {
            now.saturating_duration_since(updated).as_millis()
                < super::cache::config::EFFICIENCY_TTL_MS
        })
}

/// Whether a recent failed query still suppresses retries for this process.
#[cfg(windows)]
fn cached_query_suppressed(
    entry: Option<&super::cache::ProcessCacheEntry>,
    now: std::time::Instant,
) -> bool {
    entry.and_then(|e| e.query_failed_at).is_some_and(|at| {
        now.saturating_duration_since(at).as_millis() < super::cache::config::QUERY_FAILURE_TTL_MS
    })
}

/// Facts a metadata pass must query for one process: all false when the
/// cache already answers what `requirements` ask for, or a recent failure
/// suppresses retries.
#[cfg(windows)]
#[derive(Clone, Copy, Default)]
struct QueryNeeds {
    arch: bool,
    elevation: bool,
    user: bool,
    efficiency: bool,
    exe_path: bool,
}

#[cfg(windows)]
impl QueryNeeds {
    fn of(
        entry: Option<&super::cache::ProcessCacheEntry>,
        requirements: ProcessEnrichmentRequirements,
        now: std::time::Instant,
    ) -> Self {
        if cached_query_suppressed(entry, now) {
            return Self::default();
        }
        Self {
            arch: requirements.arch && entry.and_then(|e| e.arch).is_none(),
            elevation: requirements.elevation && entry.and_then(|e| e.is_elevated).is_none(),
            user: requirements.user && entry.is_none_or(|e| e.user.is_none()),
            efficiency: requirements.efficiency
                && efficiency_read_supported()
                && !cached_efficiency_fresh(entry, now),
            exe_path: requirements.exe_path
                && entry
                    .and_then(|e| e.exe_path.as_deref())
                    .is_none_or(str::is_empty),
        }
    }

    fn any(self) -> bool {
        self.arch || self.elevation || self.user || self.efficiency || self.exe_path
    }
}

/// Which of `rows` (indices into `processes`) a metadata pass still has to
/// query. The System Idle and System pseudo-processes never do: the process
/// scan gives them their fixed facts (see `ProcessInfo::from_raw`).
#[cfg(windows)]
fn rows_needing_query(
    processes: &[ProcessInfo],
    rows: impl Iterator<Item = usize>,
    requirements: ProcessEnrichmentRequirements,
) -> Vec<usize> {
    let now = std::time::Instant::now();
    super::cache::CACHE.with_read(|cache| {
        rows.filter_map(|index| {
            let process = processes.get(index)?;
            if process.pid == 0 || process.pid == 4 {
                return None;
            }
            let entry = cache
                .get(&process.pid)
                .filter(|entry| entry.create_time == process.create_time_100ns);
            QueryNeeds::of(entry, requirements, now)
                .any()
                .then_some(index)
        })
        .collect()
    })
}

/// The cheap half of [`enrich_processes_at`]: apply cached facts to `rows`
/// (indices into `processes`) and report whether any of them still needs a
/// Windows query — all under a single `CACHE.with_read` lock with zero
/// intermediate `Vec` allocations.
#[cfg(windows)]
pub fn apply_cached_metadata(
    processes: &mut [ProcessInfo],
    rows: &[usize],
    requirements: ProcessEnrichmentRequirements,
) -> bool {
    let now = std::time::Instant::now();
    super::cache::CACHE.with_read(|cache| {
        let mut any_needs_query = false;
        for &index in rows {
            if let Some(process) = processes.get_mut(index) {
                hydrate_one(cache, process, now);
                if !any_needs_query && process.pid != 0 && process.pid != 4 {
                    let entry = cache
                        .get(&process.pid)
                        .filter(|entry| entry.create_time == process.create_time_100ns);
                    if QueryNeeds::of(entry, requirements, now).any() {
                        any_needs_query = true;
                    }
                }
            }
        }
        any_needs_query
    })
}

/// [`enrich_processes_for`] over `rows` (indices into `processes`): apply
/// cached facts and collect indices needing a Windows query under a single
/// `CACHE.with_read` pass, then run one batched query pass if needed.
#[cfg(windows)]
pub fn enrich_processes_at(
    processes: &mut [ProcessInfo],
    rows: &[usize],
    requirements: ProcessEnrichmentRequirements,
) {
    let now = std::time::Instant::now();
    let needing: Vec<usize> = super::cache::CACHE.with_read(|cache| {
        let mut out = Vec::new();
        for &index in rows {
            if let Some(process) = processes.get_mut(index) {
                hydrate_one(cache, process, now);
                if process.pid != 0 && process.pid != 4 {
                    let entry = cache
                        .get(&process.pid)
                        .filter(|entry| entry.create_time == process.create_time_100ns);
                    if QueryNeeds::of(entry, requirements, now).any() {
                        out.push(index);
                    }
                }
            }
        }
        out
    });
    if !needing.is_empty() {
        query_process_metadata_indices(processes, &needing, requirements);
    }
}

/// Enrich only metadata explicitly required by a canonical filter or sort.
///
/// Almost every call finds every needed fact cached already: the collector
/// hydrates each snapshot, and earlier passes cached what they queried. So
/// the cache is applied to all rows (a read-locked lookup each) and the
/// query pass runs once in a single batched pass for only the rows that still
/// need a Windows query.
#[cfg(windows)]
pub fn enrich_processes_for(
    processes: &mut [ProcessInfo],
    requirements: ProcessEnrichmentRequirements,
) {
    hydrate_processes_from_cache(processes);
    let needing = rows_needing_query(processes, 0..processes.len(), requirements);
    if !needing.is_empty() {
        query_process_metadata_indices(processes, &needing, requirements);
    }
}

/// The batched query pass behind [`enrich_processes_at`] and
/// [`enrich_processes_for`]: opens each indexed process that needs a fact the
/// cache lacks, queries it, and updates the cache in a single write lock.
#[cfg(windows)]
fn query_process_metadata_indices(
    processes: &mut [ProcessInfo],
    indices: &[usize],
    requirements: ProcessEnrichmentRequirements,
) {
    use super::cache::CACHE;
    use windows::Win32::System::SystemInformation::IMAGE_FILE_MACHINE;

    // Extract only the cached facts the pass reads, under a short read lock,
    // instead of cloning whole `ProcessCacheEntry` values (each clone copies
    // its exe_path String). The lock is released before the per-process
    // syscalls below — those must NOT run while holding it, or they would
    // stall the collector thread's cache write lock.
    struct CachedFacts {
        elevation: Option<bool>,
        arch: Option<ProcessArch>,
        exe_path: Option<String>,
        command_line: Option<Arc<str>>,
        user: Option<Arc<str>>,
        efficiency_mode: Option<bool>,
        efficiency_valid: bool,
        needs: QueryNeeds,
    }
    let now = std::time::Instant::now();
    let cache_facts: Vec<CachedFacts> = CACHE.with_read(|cache| {
        indices
            .iter()
            .map(|&idx| {
                let process = &processes[idx];
                let entry = cache
                    .get(&process.pid)
                    .filter(|entry| entry.create_time == process.create_time_100ns);
                let efficiency_valid = cached_efficiency_fresh(entry, now);
                CachedFacts {
                    elevation: entry.and_then(|e| e.is_elevated),
                    arch: entry.and_then(|e| e.arch),
                    exe_path: entry.and_then(|e| e.exe_path.clone()),
                    command_line: entry.and_then(|e| e.command_line.clone()),
                    user: entry.and_then(|e| e.user.clone()),
                    efficiency_mode: if efficiency_valid {
                        entry.and_then(|e| e.efficiency_mode)
                    } else {
                        None
                    },
                    efficiency_valid,
                    needs: QueryNeeds::of(entry, requirements, now),
                }
            })
            .collect()
    });

    // Query data sequentially - parallel overhead exceeds benefit for this workload
    let enriched_data: Vec<EnrichedProcessData> = indices
        .iter()
        .enumerate()
        .map(|(row_idx, &proc_idx)| {
            let p = &processes[proc_idx];
            let identity = p.identity();
            let pid = identity.pid;
            if pid == 0 || pid == 4 {
                return EnrichedProcessData {
                    identity,
                    shared_mem: 0,
                    efficiency_mode: false,
                    efficiency_fresh: false,
                    arch_fresh: true,
                    exe_path_fresh: true,
                    elevation_fresh: true,
                    query_failed: false,
                    query_attempted: false,
                    is_elevated: pid == 4, // System process is elevated
                    arch: ProcessArch::Native,
                    user: Some(Arc::clone(&SYSTEM_ARC)),
                    exe_path: String::new(),
                    command_line: None,
                };
            }

            // Facts extracted under this pass's read lock (see cache_facts).
            // Each field is independent: a failed query for one field must
            // not cause unrelated cached facts to be ignored or overwritten
            // with fabricated defaults.
            let facts = &cache_facts[row_idx];
            let cached_elevation = facts.elevation;
            let cached_arch = facts.arch;
            let cached_exe_path = facts.exe_path.clone();
            let cached_command_line = facts.command_line.clone();
            let cached_user = facts.user.clone();
            let efficiency_valid = facts.efficiency_valid;
            let cached_efficiency_mode = if efficiency_valid {
                facts.efficiency_mode
            } else {
                None
            };
            // Determine what we need to query (shared with rows_needing_query)
            let QueryNeeds {
                arch: need_arch,
                elevation: need_elevation,
                user: need_user,
                efficiency: need_efficiency,
                exe_path: need_exe_path,
            } = facts.needs;

            // Skip OpenProcess entirely if we have all cached data and don't need times
            let need_handle = facts.needs.any();

            let handle = if need_handle {
                open_verified_process_query(identity)
            } else {
                None
            };

            // If we couldn't get a handle but need one, use cached data if available
            if need_handle && handle.is_none() {
                let user = cached_user;
                let efficiency_mode = cached_efficiency_mode.unwrap_or(p.efficiency_mode);

                return EnrichedProcessData {
                    identity,
                    shared_mem: 0,
                    efficiency_mode,
                    efficiency_fresh: false, // served from cache (no handle)
                    arch_fresh: false,
                    exe_path_fresh: false,
                    elevation_fresh: false,
                    query_failed: need_handle,
                    query_attempted: true,
                    is_elevated: cached_elevation.unwrap_or(p.is_elevated),
                    arch: cached_arch.unwrap_or(p.arch),
                    user,
                    exe_path: cached_exe_path.unwrap_or_default(),
                    command_line: cached_command_line,
                };
            }

            // Shared memory comes from the native private working-set field.
            // PROCESS_MEMORY_COUNTERS_EX::PrivateUsage is private commit, not
            // private resident working set, so handle-based fallback would be
            // semantically wrong.
            let shared_mem = p.shared_mem;

            // Use cached exe_path/command_line or query if needed.
            let mut exe_path_fresh = false;
            let (exe_path, command_line) = if requirements.exe_path {
                let path = if let Some(path) = cached_exe_path.as_ref().filter(|p| !p.is_empty()) {
                    path.clone()
                } else if let Some(h) = handle {
                    let path = query_exe_path(h);
                    exe_path_fresh = !path.is_empty();
                    path
                } else {
                    String::new()
                };
                let cmdline = if cached_command_line.is_some() {
                    cached_command_line
                } else if let Some(h) = handle {
                    query_command_line(h)
                } else {
                    None
                };
                (path, cmdline)
            } else {
                (String::new(), cached_command_line)
            };

            // Use cached efficiency mode or query if stale (and OS supports reading it)
            let (efficiency_mode, efficiency_fresh) = if let Some(mode) = cached_efficiency_mode {
                (mode, false)
            } else if !requirements.efficiency || !efficiency_read_supported() {
                (p.efficiency_mode, false)
            } else if let Some(h) = handle {
                unsafe {
                    let mut throttle_state = PROCESS_POWER_THROTTLING_STATE {
                        Version: 1,
                        ..Default::default()
                    };
                    let result = GetProcessInformation(
                        h,
                        ProcessPowerThrottling,
                        &mut throttle_state as *mut _ as *mut _,
                        std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                    );
                    match result {
                        Ok(()) => (
                            (throttle_state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
                                != 0
                                && (throttle_state.ControlMask
                                    & PROCESS_POWER_THROTTLING_EXECUTION_SPEED)
                                    != 0,
                            true,
                        ),
                        Err(err) => {
                            // ERROR_INVALID_PARAMETER (0x80070057) indicates the OS does
                            // not implement ProcessPowerThrottling queries (Windows 10 /
                            // Server 2019-2022, builds < 22000). Record the capability
                            // once so we stop retrying on every tick.
                            if err.code().0 as u32 == 0x8007_0057 {
                                EFFICIENCY_READ_UNSUPPORTED
                                    .store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            (p.efficiency_mode, false)
                        }
                    }
                }
            } else {
                (p.efficiency_mode, false)
            };

            // Use cached architecture if available, otherwise query it. Query
            // failures preserve the row's last known value and are not cached.
            let (arch, arch_fresh) = if let Some(arch) = cached_arch {
                (arch, false)
            } else if !requirements.arch {
                (p.arch, false)
            } else if let Some(h) = handle {
                unsafe {
                    let mut process_machine = IMAGE_FILE_MACHINE::default();
                    let mut native_machine = IMAGE_FILE_MACHINE::default();
                    if IsWow64Process2(h, &mut process_machine, Some(&mut native_machine)).is_ok() {
                        if process_machine == IMAGE_FILE_MACHINE_I386 {
                            (ProcessArch::X86, true)
                        } else if process_machine == IMAGE_FILE_MACHINE_AMD64 {
                            (ProcessArch::X64, true)
                        } else if process_machine == IMAGE_FILE_MACHINE_ARM64 {
                            (ProcessArch::ARM64, true)
                        } else if process_machine.0 == 0 {
                            if native_machine == IMAGE_FILE_MACHINE_ARM64 {
                                let mut machine_info = PROCESS_MACHINE_INFORMATION::default();
                                if GetProcessInformation(
                                    h,
                                    ProcessMachineTypeInfo,
                                    &mut machine_info as *mut _ as *mut _,
                                    std::mem::size_of::<PROCESS_MACHINE_INFORMATION>() as u32,
                                )
                                .is_ok()
                                {
                                    if machine_info.ProcessMachine == IMAGE_FILE_MACHINE_AMD64 {
                                        (ProcessArch::X64, true)
                                    } else {
                                        (ProcessArch::Native, true)
                                    }
                                } else {
                                    (p.arch, false)
                                }
                            } else {
                                (ProcessArch::Native, true)
                            }
                        } else {
                            (ProcessArch::Native, true)
                        }
                    } else {
                        (p.arch, false)
                    }
                }
            } else {
                (p.arch, false)
            };

            // Open a token only if the active dependency requires a missing
            // elevation or user value. A handle opened for path/architecture
            // must not trigger unrelated token queries.
            let token_needed = need_elevation || need_user;
            let (is_elevated, user, elevation_fresh) = if !token_needed {
                (
                    cached_elevation.unwrap_or(p.is_elevated),
                    cached_user.clone(),
                    false,
                )
            } else if let Some(h) = handle {
                unsafe {
                    let mut token_handle = HANDLE::default();
                    if OpenProcessToken(h, TOKEN_QUERY, &mut token_handle).is_ok() {
                        let (elevated, elevation_fresh) = if let Some(elevated) = cached_elevation {
                            (elevated, false)
                        } else if need_elevation {
                            let mut elevation = TOKEN_ELEVATION::default();
                            let mut return_length: u32 = 0;
                            let elev_result = GetTokenInformation(
                                token_handle,
                                TokenElevation,
                                Some(&mut elevation as *mut _ as *mut _),
                                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                                &mut return_length,
                            )
                            .is_ok();
                            (
                                if elev_result {
                                    elevation.TokenIsElevated != 0
                                } else {
                                    p.is_elevated
                                },
                                elev_result,
                            )
                        } else {
                            (p.is_elevated, false)
                        };

                        let user = if cached_user.is_some() {
                            cached_user.clone()
                        } else if need_user {
                            get_user_from_token(token_handle)
                        } else {
                            None
                        };

                        let _ = CloseHandle(token_handle);
                        (elevated, user, elevation_fresh)
                    } else {
                        (
                            cached_elevation.unwrap_or(p.is_elevated),
                            cached_user.clone(),
                            false,
                        )
                    }
                }
            } else {
                (
                    cached_elevation.unwrap_or(p.is_elevated),
                    cached_user.clone(),
                    false,
                )
            };

            if let Some(h) = handle {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }

            // A needed fact that did not resolve this pass means its query
            // failed (each *_fresh flag is set only on authoritative results),
            // so arm the negative cache for this PID.
            let query_failed = (need_exe_path && !exe_path_fresh)
                || (need_arch && !arch_fresh)
                || (need_elevation && !elevation_fresh)
                || (need_user && user.is_none())
                || (need_efficiency && !efficiency_fresh && efficiency_read_supported());

            EnrichedProcessData {
                identity,
                shared_mem,
                efficiency_mode,
                efficiency_fresh,
                arch_fresh,
                exe_path_fresh,
                elevation_fresh,
                query_failed,
                query_attempted: need_handle,
                is_elevated,
                arch,
                user,
                exe_path,
                command_line,
            }
        })
        .collect();

    // Build lookup map once (used for both the cache update and the struct update
    // below). Previously the cache-update closure did a linear `find` per PID,
    // which was O(n^2) over the visible slice.
    let data_map: HashMap<u32, &EnrichedProcessData> = enriched_data
        .iter()
        .map(|data| (data.identity.pid, data))
        .collect();

    // Update unified cache with newly queried data (single lock acquisition)
    {
        let pids: Vec<u32> = enriched_data.iter().map(|data| data.identity.pid).collect();
        CACHE.update_batch(&pids, |pid, entry| {
            if let Some(data) = data_map.get(&pid) {
                if entry.create_time != data.identity.create_time_100ns {
                    return;
                }
                if data.arch_fresh {
                    entry.arch = Some(data.arch);
                }
                if data.exe_path_fresh {
                    entry.exe_path = Some(data.exe_path.clone());
                }
                if let Some(ref cmdline) = data.command_line {
                    entry.command_line = Some(cmdline.clone());
                }
                if data.elevation_fresh {
                    entry.is_elevated = Some(data.is_elevated);
                }
                if let Some(user) = data.user.as_ref() {
                    entry.user = Some(user.clone());
                }
                // Only refresh the efficiency TTL when it was actually re-queried;
                // bumping it on cache-served values would keep the 30s TTL from ever
                // expiring, freezing the indicator for continuously-visible rows.
                if data.efficiency_fresh {
                    entry.efficiency_mode = Some(data.efficiency_mode);
                    entry.efficiency_updated = Some(std::time::Instant::now());
                }
                // A suppressed/cache-only pass is not a successful retry.
                if data.query_attempted {
                    entry.query_failed_at = data.query_failed.then(std::time::Instant::now);
                }
            }
        });
    }

    // Update process structs
    // IMPORTANT: cpu_time and start_time are already populated from NtQuerySystemInformation in from_native.
    // Do NOT overwrite them here - NtQuerySystemInformation provides authoritative data for ALL processes,
    // while enrich_processes only runs on VISIBLE processes. Overwriting would create inconsistency
    // where visible processes have different (GetProcessTimes) values than non-visible ones (NtQuerySystemInformation).
    // This caused a bug where rows appeared to "stop updating" when sorting changed which processes were visible.
    for &idx in indices {
        let proc = &mut processes[idx];
        if let Some(data) = data_map.get(&proc.pid) {
            if data.identity != proc.identity() {
                continue;
            }
            // Only update shared_mem if we got valid data. The raw process pass
            // already computes this from private working set; this fallback is
            // for entries that still have zero because the kernel value was not
            // available.
            if data.shared_mem != 0 {
                proc.shared_mem = data.shared_mem;
            }
            proc.efficiency_mode = data.efficiency_mode;
            proc.is_elevated = data.is_elevated;
            proc.arch = data.arch;
            if let Some(ref user) = data.user
                && *user != proc.user
            {
                proc.user = user.clone();
                proc.user_lower = user.to_lowercase().into();
            }
            // Update exe_path and command (preferring full command_line when available)
            if !data.exe_path.is_empty() && data.exe_path != *proc.exe_path {
                let path: Arc<str> = Arc::from(data.exe_path.clone());
                proc.exe_path = path.clone();
                if data.command_line.is_none() {
                    proc.command = path;
                    proc.command_lower = data.exe_path.to_lowercase().into();
                }
            }
            if let Some(ref cmdline) = data.command_line
                && *cmdline != proc.command
            {
                proc.command = cmdline.clone();
                proc.command_lower = cmdline.to_lowercase().into();
            }
        }
    }
}

/// Apply already-cached static metadata to a complete process snapshot.
///
/// This pass performs no process opens or other Windows syscalls. It gives
/// filters and sorts a canonical view before the UI selects the smaller slice
/// that warrants active enrichment.
#[cfg(windows)]
pub fn hydrate_processes_from_cache(processes: &mut [ProcessInfo]) {
    let now = std::time::Instant::now();
    super::cache::CACHE.with_read(|cache| {
        for process in processes {
            hydrate_one(cache, process, now);
        }
    });
}

/// Apply one process's cached facts (see [`hydrate_processes_from_cache`]).
/// Inlined: the collector runs it for every process on every tick.
#[cfg(windows)]
#[inline(always)]
fn hydrate_one(
    cache: &HashMap<u32, super::cache::ProcessCacheEntry>,
    process: &mut ProcessInfo,
    now: std::time::Instant,
) {
    let Some(entry) = cache.get(&process.pid) else {
        return;
    };
    if entry.create_time == 0 || entry.create_time != process.create_time_100ns {
        return;
    }

    if let Some(user) = entry.user.as_ref()
        && *user != process.user
    {
        process.user = user.clone();
        process.user_lower = user.to_lowercase().into();
    }
    if let Some(is_elevated) = entry.is_elevated {
        process.is_elevated = is_elevated;
    }
    if let Some(arch) = entry.arch {
        process.arch = arch;
    }
    if let (Some(mode), Some(updated)) = (entry.efficiency_mode, entry.efficiency_updated)
        && (!efficiency_read_supported()
            || now.saturating_duration_since(updated).as_millis()
                < super::cache::config::EFFICIENCY_TTL_MS)
    {
        process.efficiency_mode = mode;
    }
    if let Some(path) = entry.exe_path.as_deref().filter(|path| !path.is_empty())
        && path != &*process.exe_path
    {
        let path: Arc<str> = Arc::from(path);
        process.exe_path = path.clone();
        if entry.command_line.is_none() {
            process.command_lower = path.to_lowercase().into();
            process.command = path;
        }
    }
    if let Some(cmdline) = entry.command_line.as_ref()
        && *cmdline != process.command
    {
        process.command = cmdline.clone();
        process.command_lower = cmdline.to_lowercase().into();
    }
}

#[cfg(not(windows))]
pub fn hydrate_processes_from_cache(_processes: &mut [ProcessInfo]) {}

#[cfg(not(windows))]
pub fn apply_cached_metadata(
    _processes: &mut [ProcessInfo],
    _rows: &[usize],
    _requirements: ProcessEnrichmentRequirements,
) -> bool {
    false
}

#[cfg(not(windows))]
pub fn enrich_processes_at(
    _processes: &mut [ProcessInfo],
    _rows: &[usize],
    _requirements: ProcessEnrichmentRequirements,
) {
}

#[cfg(not(windows))]
pub fn enrich_processes(_processes: &mut [ProcessInfo], _fetch_exe_path: bool) {
    // No-op on non-Windows
}

#[cfg(not(windows))]
pub fn enrich_processes_for(
    _processes: &mut [ProcessInfo],
    _requirements: ProcessEnrichmentRequirements,
) {
}

#[cfg(not(windows))]
struct WinProcessInfo {
    priority: i32,
    cpu_time: Duration,
    start_time: u64,
    handle_count: u32,
    io_read_bytes: u64,
    io_write_bytes: u64,
    shared_mem: u64,
    efficiency_mode: bool,
    is_elevated: bool,
    arch: ProcessArch,
    user: Option<String>,
}

#[cfg(not(windows))]
fn get_win_process_info(_pid: u32) -> WinProcessInfo {
    WinProcessInfo {
        priority: 20,
        cpu_time: Duration::ZERO,
        start_time: 0,
        handle_count: 0,
        io_read_bytes: 0,
        io_write_bytes: 0,
        shared_mem: 0,
        efficiency_mode: false,
        is_elevated: false,
        arch: ProcessArch::Native,
        user: None,
    }
}

/// Process information
#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: Arc<str>,
    pub exe_path: Arc<str>, // Full executable path
    pub command: Arc<str>,  // Executable path or name; arguments are not collected
    pub user: Arc<str>,
    pub status: u8, // ASCII code of the status letter ('S', 'R', …); see status_char()
    pub cpu_percent: f32,
    pub mem_percent: f32,
    pub virtual_mem: u64,
    pub resident_mem: u64,
    pub shared_mem: u64,
    pub priority: i32,
    /// Cumulative CPU time in 100 ns ticks (was a 16 B `Duration`; the ticks
    /// are the native unit the collector already hands us).
    pub cpu_time: u64,
    // New fields for extended features
    pub thread_count: u32,      // Number of threads
    pub start_time: u32,        // Process start time (Unix timestamp; good to 2106)
    pub create_time_100ns: u64, // Raw Windows FILETIME process creation timestamp
    pub handle_count: u32,      // Number of handles (Windows)
    pub io_read_bytes: u64,     // I/O bytes read (cumulative)
    pub io_write_bytes: u64,    // I/O bytes written (cumulative)
    pub io_read_rate: u64,      // I/O read bytes per second
    pub io_write_rate: u64,     // I/O write bytes per second
    pub gpu_percent: f32,       // GPU utilization (max across all GPU engine nodes)
    pub gpu_memory: u64,        // GPU committed bytes across all GPU adapters
    pub npu_percent: f32,       // NPU utilization (max across NPU engine nodes)
    pub npu_memory: u64,        // NPU dedicated + shared committed bytes
    // Pre-computed lowercase strings for efficient filtering (avoid per-filter allocations)
    pub name_lower: Arc<str>,
    pub command_lower: Arc<str>,
    pub user_lower: Arc<str>,
    // Windows 11 Efficiency Mode (EcoQoS)
    pub efficiency_mode: bool,
    // Running as administrator
    pub is_elevated: bool,
    // Process architecture (x86/x64/ARM64)
    pub arch: ProcessArch,
    // Executable was modified after process started (like htop's red basename)
    pub exe_updated: bool,
    // Executable no longer exists at the original path
    pub exe_deleted: bool,
}

impl ProcessInfo {
    /// Return the stable identity captured with this process snapshot.
    #[inline]
    pub fn identity(&self) -> ProcessIdentity {
        ProcessIdentity {
            pid: self.pid,
            create_time_100ns: self.create_time_100ns,
        }
    }

    /// The status letter (`'R'`, `'S'`, `'?'`, …). `status` stores its ASCII
    /// code; format this, not the raw byte, which prints as a number.
    #[inline]
    pub fn status_char(&self) -> char {
        char::from(self.status)
    }

    /// Format CPU time as HH:MM:SS or MM:SS.ms
    pub fn format_cpu_time(&self) -> impl std::fmt::Display {
        // cpu_time is 100 ns ticks: 10_000_000 ticks = 1 s, 100_000 = 1 cs.
        let secs = self.cpu_time / 10_000_000;
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        let secs = secs % 60;
        let centis = (self.cpu_time % 10_000_000) / 100_000;

        std::fmt::from_fn(move |f| {
            if hours > 0 {
                write!(f, "{hours:02}:{mins:02}:{secs:02}")
            } else {
                write!(f, "{mins:02}:{secs:02}.{centis:02}")
            }
        })
    }

    /// Update existing ProcessInfo from raw SystemProcess (avoids reallocation)
    #[cfg(windows)]
    pub fn update_from_raw(&mut self, proc: &SystemProcess, cpu_percent: f32, total_mem: u64) {
        self.cpu_percent = cpu_percent;
        self.mem_percent = if total_mem > 0 {
            (proc.working_set() as f64 / total_mem as f64 * 100.0) as f32
        } else {
            0.0
        };

        self.virtual_mem = proc.virtual_size();
        self.resident_mem = proc.working_set();
        self.shared_mem = proc
            .working_set()
            .saturating_sub(proc.private_working_set());
        self.priority = proc.base_priority();
        self.status = proc.status();
        self.thread_count = proc.thread_count();
        self.handle_count = proc.handle_count();
        self.io_read_bytes = proc.read_bytes();
        self.io_write_bytes = proc.write_bytes();

        self.parent_pid = proc.parent_pid();

        // Native unit passthrough: ticks need no conversion.
        self.cpu_time = proc.kernel_time().saturating_add(proc.user_time());

        self.create_time_100ns = proc.create_time();
        self.start_time = filetime_to_unix(self.create_time_100ns) as u32;
    }

    /// Create ProcessInfo from raw SystemProcess
    #[cfg(windows)]
    pub fn from_raw(proc: &SystemProcess, cpu_percent: f32, total_mem: u64) -> Self {
        use super::cache::{CACHE, config};

        let pid = proc.pid();
        let create_time_100ns = proc.create_time();
        let now = std::time::Instant::now();

        // Read only this PID's cached fields under a short read lock, instead of
        // cloning the entire cache map (`snapshot()`) just to look up one entry.
        // from_raw runs once per *new* process, so the old full-map clone was
        // O(processes^2) string-cloning on boot / mass-spawn.
        let (is_elevated, arch, cached_exe_path, cached_command_line, efficiency_mode, user) =
            CACHE.with_read(|cache| {
                let cached_entry = cache
                    .get(&pid)
                    .filter(|entry| entry.create_time == create_time_100ns);

                // System Idle (0) and System (4) are pseudo-processes with
                // fixed facts (SYSTEM, native, System elevated), set here once
                // per process: the scan keeps no cache entry for PID 0, and
                // metadata queries skip both (`rows_needing_query`).
                let is_elevated = cached_entry.and_then(|e| e.is_elevated).unwrap_or(pid == 4);
                let arch = cached_entry
                    .and_then(|e| e.arch)
                    .unwrap_or(ProcessArch::Native);
                let cached_exe_path = cached_entry
                    .and_then(|e| e.exe_path.clone())
                    .unwrap_or_default();
                let cached_command_line = cached_entry.and_then(|e| e.command_line.clone());

                let efficiency_mode = cached_entry
                    .and_then(|e| {
                        if let (Some(mode), Some(updated)) =
                            (e.efficiency_mode, e.efficiency_updated)
                            && (!efficiency_read_supported()
                                || now.saturating_duration_since(updated).as_millis()
                                    < config::EFFICIENCY_TTL_MS)
                        {
                            return Some(mode);
                        }
                        None
                    })
                    .unwrap_or(false);

                let user: Arc<str> =
                    cached_entry
                        .and_then(|e| e.user.clone())
                        .unwrap_or_else(|| {
                            if pid == 0 || pid == 4 {
                                Arc::clone(&SYSTEM_ARC)
                            } else {
                                Arc::clone(&DASH_ARC)
                            }
                        });

                (
                    is_elevated,
                    arch,
                    cached_exe_path,
                    cached_command_line,
                    efficiency_mode,
                    user,
                )
            });

        let mem_percent = if total_mem > 0 {
            (proc.working_set() as f64 / total_mem as f64 * 100.0) as f32
        } else {
            0.0
        };

        let cpu_time = proc.kernel_time().saturating_add(proc.user_time());

        let start_time = filetime_to_unix(create_time_100ns) as u32;

        // Parse name only here (allocation)
        let name: Arc<str> = proc.name().into();
        let name_lower: Arc<str> = name.to_lowercase().into();

        let exe_path: Arc<str> = if !cached_exe_path.is_empty() {
            Arc::from(cached_exe_path)
        } else {
            Arc::clone(&EMPTY_ARC)
        };
        let (command, command_lower): (Arc<str>, Arc<str>) =
            if let Some(cmdline) = cached_command_line {
                let lower: Arc<str> = cmdline.to_lowercase().into();
                (cmdline, lower)
            } else if !exe_path.is_empty() {
                let lower: Arc<str> = exe_path.to_lowercase().into();
                (exe_path.clone(), lower)
            } else {
                // No exe path or command line: command falls back to the (already-owned) name.
                (name.clone(), name_lower.clone())
            };

        let (exe_updated, exe_deleted) = check_exe_status(&exe_path, create_time_100ns);

        let user_lower: Arc<str> = user.to_lowercase().into();

        ProcessInfo {
            pid,
            parent_pid: proc.parent_pid(),
            name,
            exe_path,
            command,
            user,
            status: proc.status(),
            cpu_percent,
            mem_percent,
            virtual_mem: proc.virtual_size(),
            resident_mem: proc.working_set(),
            shared_mem: proc
                .working_set()
                .saturating_sub(proc.private_working_set()),
            priority: proc.base_priority(),
            cpu_time,
            thread_count: proc.thread_count(),
            start_time,
            create_time_100ns,
            handle_count: proc.handle_count(),
            io_read_bytes: proc.read_bytes(),
            io_write_bytes: proc.write_bytes(),
            io_read_rate: 0,
            io_write_rate: 0,
            gpu_percent: 0.0,
            gpu_memory: 0,
            npu_percent: 0.0,
            npu_memory: 0,
            name_lower,
            command_lower,
            user_lower,
            efficiency_mode,
            is_elevated,
            arch,
            exe_updated,
            exe_deleted,
        }
    }
}

/// Forcefully terminate a process after verifying its stable identity.
#[cfg(windows)]
pub fn kill_process(identity: ProcessIdentity) -> Result<(), String> {
    unsafe {
        let handle = open_verified_process(identity, PROCESS_TERMINATE)?;

        let result = TerminateProcess(handle, 1);
        let _ = CloseHandle(handle);

        result.map_err(|e| format!("Cannot terminate: {}", e))?;
    }
    Ok(())
}

/// Suspend all threads of a process (`NtSuspendProcess`, Windows equivalent of `SIGSTOP`).
#[cfg(windows)]
pub fn suspend_process(identity: ProcessIdentity) -> Result<(), String> {
    use windows::Win32::System::Threading::PROCESS_SUSPEND_RESUME;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process_handle: HANDLE) -> i32;
    }

    unsafe {
        let handle = open_verified_process(identity, PROCESS_SUSPEND_RESUME)?;
        let status = NtSuspendProcess(handle);
        let _ = CloseHandle(handle);
        if status < 0 {
            return Err(format!("NtSuspendProcess failed: 0x{:08X}", status as u32));
        }
    }
    Ok(())
}

/// Resume all threads of a suspended process (`NtResumeProcess`, Windows equivalent of `SIGCONT`).
#[cfg(windows)]
pub fn resume_process(identity: ProcessIdentity) -> Result<(), String> {
    use windows::Win32::System::Threading::PROCESS_SUSPEND_RESUME;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtResumeProcess(process_handle: HANDLE) -> i32;
    }

    unsafe {
        let handle = open_verified_process(identity, PROCESS_SUSPEND_RESUME)?;
        let status = NtResumeProcess(handle);
        let _ = CloseHandle(handle);
        if status < 0 {
            return Err(format!("NtResumeProcess failed: 0x{:08X}", status as u32));
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn suspend_process(_identity: ProcessIdentity) -> Result<(), String> {
    Err("Suspend is only available on Windows".to_string())
}

#[cfg(not(windows))]
pub fn resume_process(_identity: ProcessIdentity) -> Result<(), String> {
    Err("Resume is only available on Windows".to_string())
}

#[cfg(not(windows))]
pub fn kill_process(identity: ProcessIdentity) -> Result<(), String> {
    use std::process::Command;
    Command::new("kill")
        .args(["-s", "KILL", &identity.pid.to_string()])
        .output()
        .map_err(|e| format!("Failed to kill process: {}", e))?;
    Ok(())
}

/// Set process priority class directly
#[cfg(windows)]
pub fn set_priority_class(
    identity: ProcessIdentity,
    priority: crate::app::WindowsPriorityClass,
) -> Result<(), String> {
    use crate::app::WindowsPriorityClass;

    unsafe {
        let handle = open_verified_process(identity, PROCESS_SET_INFORMATION)?;

        // Map WindowsPriorityClass to Windows API constant
        let priority_class = match priority {
            WindowsPriorityClass::Idle => IDLE_PRIORITY_CLASS,
            WindowsPriorityClass::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            WindowsPriorityClass::Normal => NORMAL_PRIORITY_CLASS,
            WindowsPriorityClass::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            WindowsPriorityClass::High => HIGH_PRIORITY_CLASS,
            WindowsPriorityClass::Realtime => REALTIME_PRIORITY_CLASS,
        };

        let result = SetPriorityClass(handle, priority_class);
        let _ = CloseHandle(handle);

        result.map_err(|e| format!("Cannot set priority: {}", e))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_priority_class(
    identity: ProcessIdentity,
    priority: crate::app::WindowsPriorityClass,
) -> Result<(), String> {
    use crate::app::WindowsPriorityClass;
    use std::process::Command;

    // Map to nice value for Unix
    let nice = match priority {
        WindowsPriorityClass::Idle => 19,
        WindowsPriorityClass::BelowNormal => 10,
        WindowsPriorityClass::Normal => 0,
        WindowsPriorityClass::AboveNormal => -5,
        WindowsPriorityClass::High => -10,
        WindowsPriorityClass::Realtime => -20,
    };

    Command::new("renice")
        .args([&nice.to_string(), "-p", &identity.pid.to_string()])
        .output()
        .map_err(|e| format!("Failed to set priority: {}", e))?;
    Ok(())
}

/// Set process efficiency mode (EcoQoS power throttling)
#[cfg(windows)]
pub fn set_efficiency_mode(identity: ProcessIdentity, enabled: bool) -> Result<(), String> {
    use windows::Win32::System::Threading::{
        PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        PROCESS_POWER_THROTTLING_STATE, PROCESS_SET_INFORMATION, ProcessPowerThrottling,
        SetProcessInformation,
    };

    unsafe {
        let handle = open_verified_process(identity, PROCESS_SET_INFORMATION)?;

        // Windows 11 supports both EXECUTION_SPEED and IGNORE_TIMER_RESOLUTION;
        // Windows 10 rejects IGNORE_TIMER_RESOLUTION with ERROR_INVALID_PARAMETER,
        // so fall back to EXECUTION_SPEED alone on failure.
        let control_mask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;

        let mut throttle_state: PROCESS_POWER_THROTTLING_STATE = std::mem::zeroed();
        throttle_state.Version = 1;
        throttle_state.ControlMask = control_mask;
        if enabled {
            throttle_state.StateMask = control_mask;
        }

        let mut result = SetProcessInformation(
            handle,
            ProcessPowerThrottling,
            &mut throttle_state as *mut _ as *mut _,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        if result.is_err() {
            throttle_state.ControlMask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            throttle_state.StateMask = if enabled {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            };
            result = SetProcessInformation(
                handle,
                ProcessPowerThrottling,
                &mut throttle_state as *mut _ as *mut _,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        }

        let _ = CloseHandle(handle);
        result.map_err(|e| format!("Cannot set efficiency mode: {}", e))?;
    }

    // Update the cache immediately so UI reflects the change
    update_efficiency_mode_cache(identity, enabled);

    Ok(())
}

/// Update the efficiency mode cache for a specific PID
#[cfg(windows)]
fn update_efficiency_mode_cache(identity: ProcessIdentity, enabled: bool) {
    super::cache::CACHE.update_batch(&[identity.pid], |_, entry| {
        if entry.create_time == identity.create_time_100ns {
            entry.efficiency_mode = Some(enabled);
            entry.efficiency_updated = Some(std::time::Instant::now());
        }
    });
}

#[cfg(not(windows))]
pub fn set_efficiency_mode(_identity: ProcessIdentity, _enabled: bool) -> Result<(), String> {
    Err("Efficiency mode is only available on Windows".to_string())
}

/// Get process CPU affinity mask
#[cfg(windows)]
pub fn get_process_affinity(identity: ProcessIdentity) -> Result<u64, String> {
    use windows::Win32::System::Threading::{
        GetProcessAffinityMask, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    unsafe {
        let handle = open_verified_process(identity, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut process_mask: usize = 0;
        let mut system_mask: usize = 0;
        let result = GetProcessAffinityMask(handle, &mut process_mask, &mut system_mask);
        let _ = CloseHandle(handle);
        result.map_err(|e| format!("Cannot get affinity: {}", e))?;
        Ok(process_mask as u64)
    }
}

#[cfg(not(windows))]
pub fn get_process_affinity(_identity: ProcessIdentity) -> Result<u64, String> {
    // Not implemented for non-Windows
    Ok(u64::MAX)
}

/// Set process CPU affinity mask
#[cfg(windows)]
pub fn set_process_affinity(identity: ProcessIdentity, mask: u64) -> Result<(), String> {
    use windows::Win32::System::Threading::{PROCESS_SET_INFORMATION, SetProcessAffinityMask};

    unsafe {
        let handle = open_verified_process(identity, PROCESS_SET_INFORMATION)?;
        let result = SetProcessAffinityMask(handle, mask as usize);
        let _ = CloseHandle(handle);
        result.map_err(|e| format!("Cannot set affinity: {}", e))?;
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_process_affinity(_identity: ProcessIdentity, _mask: u64) -> Result<(), String> {
    // Not implemented for non-Windows
    Ok(())
}

#[cfg(all(test, windows))]
mod verified_query_tests {
    use super::{ProcessIdentity, open_verified_process_query, process_creation_time};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessId};

    fn current_identity() -> ProcessIdentity {
        let creation = process_creation_time(unsafe { GetCurrentProcess() }).unwrap();
        assert_ne!(creation, 0);
        ProcessIdentity {
            pid: std::process::id(),
            create_time_100ns: creation,
        }
    }

    #[test]
    fn query_handle_matches_the_current_process_identity() {
        let identity = current_identity();
        let handle = open_verified_process_query(identity).expect("current process is queryable");
        let actual_pid = unsafe { GetProcessId(handle) };
        let actual_creation = process_creation_time(handle).unwrap();
        unsafe { CloseHandle(handle).unwrap() };
        assert_eq!(actual_pid, identity.pid);
        assert_eq!(actual_creation, identity.create_time_100ns);
    }

    #[test]
    fn query_handle_rejects_a_reused_pid_identity() {
        let mut identity = current_identity();
        identity.create_time_100ns += 1;
        assert!(open_verified_process_query(identity).is_none());
    }

    #[test]
    fn query_handle_rejects_an_unknown_creation_time() {
        let identity = ProcessIdentity {
            create_time_100ns: 0,
            ..current_identity()
        };
        assert!(open_verified_process_query(identity).is_none());
    }
}

#[cfg(all(test, windows))]
mod exe_path_query_tests {
    use super::query_exe_path_with;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER};
    use windows::core::Error;

    fn insufficient_buffer() -> Error {
        Error::from_hresult(ERROR_INSUFFICIENT_BUFFER.to_hresult())
    }

    #[test]
    fn retries_when_insufficient_buffer_leaves_size_unchanged() {
        let expected = format!("C:\\{}\\程序.exe", "x".repeat(1500));
        let wide: Vec<u16> = expected.encode_utf16().collect();
        let mut capacities = Vec::new();
        let path = query_exe_path_with(|buffer, size| {
            capacities.push(buffer.len());
            assert_eq!(*size as usize, buffer.len());
            if buffer.len() <= wide.len() {
                // This matches the actual Windows API: error 122 leaves the
                // input length untouched instead of reporting a required size.
                return Err(insufficient_buffer());
            }
            buffer[..wide.len()].copy_from_slice(&wide);
            *size = wide.len() as u32;
            Ok(())
        });
        assert_eq!(path, expected);
        assert_eq!(capacities, vec![1024, 2048]);
    }

    #[test]
    fn accepts_a_path_that_fits_only_at_the_maximum_capacity() {
        let wide = vec![u16::from(b'x'); 32767];
        let mut capacities = Vec::new();
        let path = query_exe_path_with(|buffer, size| {
            capacities.push(buffer.len());
            if buffer.len() <= wide.len() {
                return Err(insufficient_buffer());
            }
            buffer[..wide.len()].copy_from_slice(&wide);
            *size = wide.len() as u32;
            Ok(())
        });
        assert_eq!(path.len(), 32767);
        assert_eq!(capacities, vec![1024, 2048, 4096, 8192, 16384, 32768]);
    }

    #[test]
    fn stops_at_the_capacity_limit_when_the_query_never_fits() {
        let mut capacities = Vec::new();
        let path = query_exe_path_with(|buffer, _| {
            capacities.push(buffer.len());
            Err(insufficient_buffer())
        });
        assert!(path.is_empty());
        assert_eq!(capacities, vec![1024, 2048, 4096, 8192, 16384, 32768]);
    }

    #[test]
    fn does_not_retry_access_denied() {
        let mut calls = 0;
        let path = query_exe_path_with(|_, _| {
            calls += 1;
            Err(Error::from_hresult(ERROR_ACCESS_DENIED.to_hresult()))
        });
        assert!(path.is_empty());
        assert_eq!(calls, 1);
    }
}

#[cfg(test)]
mod lookup_account_retry_tests {
    use super::lookup_account_retry_sizes;

    #[test]
    fn grows_both_buffers_and_leaves_null_room() {
        assert_eq!(
            lookup_account_retry_sizes(256, 256, 300, 20),
            Some((301, 257))
        );
        assert_eq!(lookup_account_retry_sizes(16, 16, 20, 24), Some((21, 25)));
    }

    #[test]
    fn ignores_reports_smaller_than_current_capacity() {
        // A failure can never be satisfied by shrinking a buffer.
        assert_eq!(lookup_account_retry_sizes(256, 256, 8, 8), None);
    }

    #[test]
    fn keeps_the_side_that_was_already_big_enough() {
        // Only the domain buffer was undersized, so its size argument moved.
        assert_eq!(lookup_account_retry_sizes(256, 16, 0, 30), Some((257, 31)));
    }

    #[test]
    fn bails_when_no_size_is_reported() {
        assert_eq!(lookup_account_retry_sizes(256, 256, 0, 0), None);
    }

    #[test]
    fn bails_when_nothing_grows() {
        // API echoed our input sizes back: a retry cannot succeed.
        assert_eq!(lookup_account_retry_sizes(64, 64, 64, 64), None);
    }

    #[test]
    fn bails_on_implausible_size_instead_of_allocating_it() {
        assert_eq!(lookup_account_retry_sizes(256, 256, u32::MAX, 10), None);
        assert_eq!(lookup_account_retry_sizes(256, 256, 10, u32::MAX), None);
    }
}

#[cfg(test)]
mod arch_sort_rank_tests {
    use super::ProcessArch;

    #[test]
    fn arch_sort_rank_matches_display_string_order() {
        let all = [
            ProcessArch::Native,
            ProcessArch::X86,
            ProcessArch::X64,
            ProcessArch::ARM64,
        ];
        for a in all {
            for b in all {
                assert_eq!(
                    a.sort_rank().cmp(&b.sort_rank()),
                    a.as_str().cmp(b.as_str()),
                    "{a:?} vs {b:?}: rank order diverges from as_str order"
                );
            }
        }
    }
}

#[cfg(test)]
mod size_tests {
    use super::ProcessInfo;

    #[test]
    fn process_info_stays_at_shrunk_size() {
        // Round 3 shrank this from 296 B (Duration cpu_time, usize
        // tree_depth, u64 start_time, char status → 280). Moving the list
        // view's tree layout and search flag to `app::DisplayRow` took it
        // to 248.
        assert_eq!(std::mem::size_of::<ProcessInfo>(), 248);
    }
}
