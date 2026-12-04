#![cfg_attr(not(windows), allow(dead_code))]

use std::sync::OnceLock;

/// Cached page size - never changes at runtime
static PAGE_SIZE: OnceLock<u64> = OnceLock::new();

/// Get the system page size (cached after first call)
#[cfg(windows)]
fn get_page_size() -> u64 {
    *PAGE_SIZE.get_or_init(|| {
        use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
        let mut sys_info = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut sys_info) };
        sys_info.dwPageSize as u64
    })
}

#[cfg(not(windows))]
fn get_page_size() -> u64 {
    4096
}

/// Memory usage information matching htop's memory breakdown
/// htop shows: Used (green) + Shared (magenta) + Buffers (blue) + Cache (yellow)
#[derive(Default, Clone)]
pub struct MemoryInfo {
    /// Total physical memory in bytes
    pub total: u64,
    /// Used memory in bytes (application working sets - excludes cache/buffers)
    /// htop: MEMORY_USED = totalMem - freeMem - cachedMem - buffersMem
    pub used: u64,
    /// Shared memory in bytes (memory shared between processes)
    /// htop: MEMORY_SHARED - on Windows we can approximate this
    pub shared: u64,
    /// Buffer cache in bytes (disk I/O buffers)
    /// htop: MEMORY_BUFFERS - minimal on Windows
    pub buffers: u64,
    /// Page/file cache in bytes (standby list on Windows)
    /// htop: MEMORY_CACHE (yellow segment)
    pub cached: u64,
    /// Memory used percentage (used / total)
    pub used_percent: f32,
    /// Total swap in bytes
    pub swap_total: u64,
    /// Used swap in bytes
    pub swap_used: u64,
    /// Swap used percentage
    pub swap_percent: f32,
}

impl MemoryInfo {
    /// Create MemoryInfo using native Windows API
    /// Uses NtQuerySystemInformation for accurate memory breakdown matching htop style:
    /// - Used (green): In-use memory (Modified + InUse pages)
    /// - Buffers (blue): System file cache working set
    /// - Cache (yellow): Standby memory (can be reclaimed)
    #[cfg(windows)]
    pub fn from_native() -> Self {
        use windows::Wdk::System::SystemInformation::{
            NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS,
        };
        use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };

        let mut perf_info = PERFORMANCE_INFORMATION {
            cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
            ..Default::default()
        };

        unsafe {
            if GlobalMemoryStatusEx(&mut status).is_ok() {
                let total = status.ullTotalPhys;
                let available = status.ullAvailPhys;

                // "In Use" as shown by Task Manager = Total - Available
                // This is the most reliable calculation that matches Windows Task Manager
                let in_use = total.saturating_sub(available);

                // Use cached page size (never changes at runtime)
                let page_size = get_page_size();

                // Get system cache size from GetPerformanceInfo
                let system_cache = if GetPerformanceInfo(&mut perf_info, perf_info.cb).is_ok() {
                    (perf_info.SystemCache as u64).saturating_mul(page_size)
                } else {
                    0
                };

                // Try to get detailed memory breakdown for cache visualization
                // SYSTEM_MEMORY_LIST_INFORMATION = 80 (requires SeProfileSingleProcessPrivilege).
                // Cache STATUS_ACCESS_DENIED so non-elevated runs don't pay a failing
                // kernel transition on every refresh tick.
                static MEM_LIST_DENIED: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);

                #[repr(C)]
                #[derive(Default)]
                struct SystemMemoryListInfo {
                    zero_page_count: usize,
                    free_page_count: usize,
                    modified_page_count: usize,
                    modified_no_write_page_count: usize,
                    bad_page_count: usize,
                    page_count_by_priority: [usize; 8], // Standby lists 0-7
                    repurposed_page_by_priority: [usize; 8],
                    modified_page_count_page_file: usize,
                }

                let mut mem_list = SystemMemoryListInfo::default();
                let mem_list_ok = if MEM_LIST_DENIED.load(std::sync::atomic::Ordering::Relaxed) {
                    false
                } else {
                    let status_code = NtQuerySystemInformation(
                        SYSTEM_INFORMATION_CLASS(80), // SystemMemoryListInformation
                        &mut mem_list as *mut _ as *mut _,
                        std::mem::size_of::<SystemMemoryListInfo>() as u32,
                        std::ptr::null_mut(),
                    );
                    if status_code.0 as u32 == 0xC000_0022 {
                        MEM_LIST_DENIED.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    status_code.is_ok()
                };

                // Calculate cache breakdown for visualization
                // "In Use" is always from GlobalMemoryStatusEx to match Task Manager
                let (used, cached, buffers, shared) = if mem_list_ok {
                    // Calculate standby (cache) from priority lists
                    let standby_pages: u64 = mem_list
                        .page_count_by_priority
                        .iter()
                        .map(|&pages| pages as u64)
                        .sum();
                    let standby = standby_pages.saturating_mul(page_size);

                    // Keep cache disjoint from Task Manager "In Use" memory. Modified
                    // pages are already part of `in_use`, so including them in cache
                    // double-counts the meter segments.
                    let cache = standby;

                    // Buffers: portion of system file cache (for htop-style display)
                    let buffers = system_cache.min(in_use / 10); // Cap at 10% of used
                    let used = in_use.saturating_sub(buffers);

                    (used, cache, buffers, 0)
                } else {
                    // Fallback without SystemMemoryListInformation: keep segments
                    // disjoint instead of double-counting `system_cache` in both
                    // `buffers` and `cached`.
                    let cached = system_cache.min(available);
                    (in_use, cached, 0, 0)
                };

                // Get actual page file usage using NtQuerySystemInformation
                // SystemPageFileInformation = 18.
                //
                // Fixed record layout of SYSTEM_PAGEFILE_INFORMATION: four ULONGs
                // (NextEntryOffset, TotalSize, TotalInUse, PeakUsage) followed by a
                // UNICODE_STRING. The pagefile name's wchars live AFTER the fixed record
                // (referenced by the UNICODE_STRING's Buffer pointer), so they are not
                // part of the fixed size. A UNICODE_STRING occupies two pointer-sized
                // words (Length+MaximumLength, then Buffer): 16 bytes on x64, 8 on x86.
                //
                // The previous code modeled the tail as an inline `[u16; 260]`, inflating
                // the size to 536 bytes; the `return_length >= size` guard below then
                // essentially never passed, so this accurate per-pagefile branch was dead
                // code and swap always fell back to the cruder commit-based estimate.
                let pf_struct_size =
                    4 * std::mem::size_of::<u32>() + 2 * std::mem::size_of::<*mut u16>();
                let mut pagefile_info: [u8; 4096] = [0; 4096];
                let mut return_length: u32 = 0;
                let pf_status = NtQuerySystemInformation(
                    SYSTEM_INFORMATION_CLASS(18), // SystemPageFileInformation
                    pagefile_info.as_mut_ptr() as *mut _,
                    pagefile_info.len() as u32,
                    &mut return_length,
                );

                let (swap_total, swap_used) = if pf_status.is_ok()
                    && return_length as usize >= pf_struct_size
                {
                    // Parse the page file info - may have multiple page files
                    let mut total_size: u64 = 0;
                    let mut total_in_use: u64 = 0;
                    let mut offset = 0usize;
                    let buf_len = (return_length as usize).min(pagefile_info.len());

                    loop {
                        if offset + pf_struct_size > buf_len {
                            break;
                        }
                        // Read fields with read_unaligned: `pagefile_info` is a byte
                        // array (align 1) but the record contains an 8-aligned pointer,
                        // so forming a `&SystemPageFileInfo` reference would be UB. The
                        // first three ULONGs sit at byte offsets 0/4/8.
                        let base = pagefile_info.as_ptr().add(offset);
                        let next_entry_offset = (base.add(0) as *const u32).read_unaligned();
                        let entry_total_size = (base.add(4) as *const u32).read_unaligned();
                        let entry_total_in_use = (base.add(8) as *const u32).read_unaligned();
                        total_size = total_size
                            .saturating_add((entry_total_size as u64).saturating_mul(page_size));
                        total_in_use = total_in_use
                            .saturating_add((entry_total_in_use as u64).saturating_mul(page_size));

                        if next_entry_offset == 0 {
                            break;
                        }
                        let Some(next) = offset.checked_add(next_entry_offset as usize) else {
                            break;
                        };
                        if next <= offset || next + pf_struct_size > buf_len {
                            break; // Prevent infinite loop or out-of-bounds
                        }
                        offset = next;
                    }
                    (total_size, total_in_use)
                } else {
                    // Fallback: estimate from GetPerformanceInfo
                    // Page file size ≈ commit limit - physical memory
                    let pf_total = (perf_info.CommitLimit as u64)
                        .saturating_sub(perf_info.PhysicalTotal as u64)
                        .saturating_mul(page_size);
                    // Usage estimate: committed that exceeds physical
                    let pf_used = (perf_info.CommitTotal as u64)
                        .saturating_mul(page_size)
                        .saturating_sub(total);
                    (pf_total, pf_used.min(pf_total))
                };

                // used_percent reflects actual application memory usage
                let total_used = used + buffers + shared;
                Self {
                    total,
                    used,
                    shared,
                    buffers,
                    cached,
                    used_percent: if total > 0 {
                        total_used as f32 / total as f32 * 100.0
                    } else {
                        0.0
                    },
                    swap_total,
                    swap_used,
                    swap_percent: if swap_total > 0 {
                        swap_used as f32 / swap_total as f32 * 100.0
                    } else {
                        0.0
                    },
                }
            } else {
                Self::default()
            }
        }
    }

    #[cfg(not(windows))]
    pub fn from_native() -> Self {
        Self::default()
    }

    /// Get total memory (for ProcessInfo calculations).
    /// Cached once a non-zero value is read so a transient failure does not
    /// permanently pin total memory to 0.
    #[cfg(windows)]
    pub fn total_memory() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        static TOTAL_MEM: AtomicU64 = AtomicU64::new(0);
        let cached = TOTAL_MEM.load(Ordering::Relaxed);
        if cached != 0 {
            return cached;
        }
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        unsafe {
            if GlobalMemoryStatusEx(&mut status).is_ok() && status.ullTotalPhys > 0 {
                TOTAL_MEM.store(status.ullTotalPhys, Ordering::Relaxed);
                status.ullTotalPhys
            } else {
                0
            }
        }
    }

    #[cfg(not(windows))]
    pub fn total_memory() -> u64 {
        0
    }
}

/// Format bytes into human-readable string
pub fn format_bytes(bytes: u64) -> String {
    let mut text = String::new();
    push_bytes(&mut text, bytes);
    text
}

/// [`format_bytes`] appended to `buf` (render paths write into pooled strings).
pub fn push_bytes(buf: &mut String, bytes: u64) {
    use crate::numfmt::{push_scaled_bytes, scaled_round0};
    use std::fmt::Write as _;

    // Byte formatters use integer math (crate::numfmt) so the frame path
    // never touches core::fmt's float machinery. Exponent = log2 of the unit.
    if bytes >= (1u64 << 40) {
        push_scaled_bytes(buf, bytes, 40);
        buf.push('T');
    } else if bytes >= (1u64 << 30) {
        push_scaled_bytes(buf, bytes, 30);
        buf.push('G');
    } else if bytes >= (1u64 << 20) {
        let _ = write!(buf, "{}M", scaled_round0(bytes, 20));
    } else if bytes >= (1u64 << 10) {
        let _ = write!(buf, "{}K", scaled_round0(bytes, 10));
    } else {
        let _ = write!(buf, "{bytes}B");
    }
}
