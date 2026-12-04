//! Native Windows process enumeration using NtQuerySystemInformation
//! This is significantly faster than sysinfo as it gets all process info in a single syscall.

use std::collections::HashMap;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{HANDLE, UNICODE_STRING};

// Reusable 8-byte-aligned buffer for NtQuerySystemInformation to avoid repeated
// allocations and guarantee alignment of `SystemProcessInfo` on 32-bit targets.
// Starts at 256 KB (typical lists are ~400 KB, so one grow usually happens)
// instead of eagerly holding a full 1 MiB; the loop below grows on demand.
thread_local! {
    static QUERY_BUFFER: std::cell::RefCell<Vec<u64>> =
        std::cell::RefCell::new(Vec::with_capacity(bytes_to_qwords(256 * 1024)));
}

#[inline]
fn bytes_to_qwords(bytes: usize) -> usize {
    bytes.div_ceil(std::mem::size_of::<u64>())
}

/// Wrapper around raw SystemProcessInfo and its trailing SYSTEM_THREAD_INFORMATION array.
pub struct SystemProcess<'a> {
    info: &'a SystemProcessInfo,
    threads: &'a [SystemThreadInfo],
}

impl<'a> SystemProcess<'a> {
    pub fn pid(&self) -> u32 {
        self.info.unique_process_id.0 as usize as u32
    }

    pub fn parent_pid(&self) -> u32 {
        self.info.inherited_from_unique_process_id.0 as usize as u32
    }

    pub fn thread_count(&self) -> u32 {
        self.info.number_of_threads
    }

    pub fn handle_count(&self) -> u32 {
        self.info.handle_count
    }

    pub fn base_priority(&self) -> i32 {
        self.info.base_priority
    }

    pub fn working_set(&self) -> u64 {
        self.info.working_set_size as u64
    }

    pub fn private_working_set(&self) -> u64 {
        self.info.working_set_private_size.max(0) as u64
    }

    pub fn virtual_size(&self) -> u64 {
        self.info.virtual_size as u64
    }

    pub fn kernel_time(&self) -> u64 {
        self.info.kernel_time.max(0) as u64
    }

    pub fn user_time(&self) -> u64 {
        self.info.user_time.max(0) as u64
    }

    pub fn create_time(&self) -> u64 {
        self.info.create_time.max(0) as u64
    }

    pub fn read_bytes(&self) -> u64 {
        self.info.read_transfer_count.max(0) as u64
    }

    pub fn write_bytes(&self) -> u64 {
        self.info.write_transfer_count.max(0) as u64
    }

    /// Derive Linux-htop-style single-char process state from inline
    /// `SYSTEM_THREAD_INFORMATION` records returned in the same syscall:
    /// - `'Z'`: zero threads (terminating/zombie)
    /// - `'R'`: at least one thread is Running (2), Ready (1), Standby (3), or DeferredReady (7)
    /// - `'D'`: waiting on page-in I/O (KWAIT_REASON PageIn=2 or WrPageIn=9)
    /// - `'T'`: all threads are Waiting (5) with WaitReason == Suspended (5)
    /// - `'S'`: sleeping / waiting
    pub fn status(&self) -> u8 {
        if self.threads.is_empty() {
            return if self.info.number_of_threads == 0 {
                b'Z'
            } else {
                b'S'
            };
        }
        let mut all_suspended = true;
        let mut any_disk_wait = false;
        for t in self.threads {
            // KTHREAD_STATE: Ready = 1, Running = 2, Standby = 3, Waiting = 5, DeferredReady = 7
            if matches!(t.thread_state, 1 | 2 | 3 | 7) {
                return b'R';
            }
            // KWAIT_REASON: PageIn = 2, Suspended = 5, WrPageIn = 9
            if t.thread_state == 5 && matches!(t.wait_reason, 2 | 9) {
                any_disk_wait = true;
            }
            if !(t.thread_state == 5 && t.wait_reason == 5) {
                all_suspended = false;
            }
        }
        if all_suspended {
            b'T'
        } else if any_disk_wait {
            b'D'
        } else {
            b'S'
        }
    }

    /// Extract name - allocates a new String
    pub fn name(&self) -> String {
        if self.info.image_name.Length > 0 && !self.info.image_name.Buffer.is_null() {
            let slice = unsafe {
                std::slice::from_raw_parts(
                    self.info.image_name.Buffer.0,
                    (self.info.image_name.Length / 2) as usize,
                )
            };
            String::from_utf16_lossy(slice)
        } else {
            match self.pid() {
                0 => "System Idle Process".to_string(),
                4 => "System".to_string(),
                _ => "<unknown>".to_string(),
            }
        }
    }
}

/// Iterator over system processes
pub struct SystemProcessIterator<'a> {
    buffer: &'a [u64],
    byte_len: usize,
    offset: usize,
    finished: bool,
}

impl<'a> Iterator for SystemProcessIterator<'a> {
    type Item = SystemProcess<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }

        let align = std::mem::align_of::<SystemProcessInfo>();
        let end = self
            .offset
            .checked_add(std::mem::size_of::<SystemProcessInfo>())?;
        if end > self.byte_len || !self.offset.is_multiple_of(align) {
            self.finished = true;
            return None;
        }

        let proc_info = unsafe {
            &*((self.buffer.as_ptr() as *const u8).add(self.offset) as *const SystemProcessInfo)
        };

        let entry_end = if proc_info.next_entry_offset == 0 {
            self.byte_len
        } else {
            self.offset
                .saturating_add(proc_info.next_entry_offset as usize)
                .min(self.byte_len)
        };
        let threads_offset = self.offset + std::mem::size_of::<SystemProcessInfo>();
        let thread_size = std::mem::size_of::<SystemThreadInfo>();
        let max_threads = entry_end.saturating_sub(threads_offset) / thread_size;
        let thread_count = (proc_info.number_of_threads as usize).min(max_threads);
        let threads = if thread_count > 0
            && threads_offset.is_multiple_of(std::mem::align_of::<SystemThreadInfo>())
        {
            unsafe {
                std::slice::from_raw_parts(
                    (self.buffer.as_ptr() as *const u8).add(threads_offset)
                        as *const SystemThreadInfo,
                    thread_count,
                )
            }
        } else {
            &[]
        };

        if proc_info.next_entry_offset == 0 {
            self.finished = true;
        } else if let Some(next) = self
            .offset
            .checked_add(proc_info.next_entry_offset as usize)
            && next > self.offset
        {
            self.offset = next;
        } else {
            self.finished = true;
        }

        Some(SystemProcess {
            info: proc_info,
            threads,
        })
    }
}

/// Helper struct to access the process list
pub struct SystemProcessList<'a> {
    buffer: &'a [u64],
    byte_len: usize,
}

impl<'a> SystemProcessList<'a> {
    pub fn iter(&self) -> SystemProcessIterator<'a> {
        SystemProcessIterator {
            buffer: self.buffer,
            byte_len: self.byte_len,
            offset: 0,
            finished: false,
        }
    }
}

/// Execute a closure with access to the system process list
/// This handles buffer management and syscalls
/// Returns `None` if the system query failed (other than a recoverable buffer-size
/// mismatch). Callers must treat `None` as "could not read processes this tick" and
/// keep their previous state — NOT as "zero processes exist", which would wipe the
/// list and corrupt CPU/disk baselines.
pub fn with_process_list<F, R>(f: F) -> Option<R>
where
    F: FnOnce(SystemProcessList) -> R,
{
    QUERY_BUFFER.with(|buf| {
        let mut buffer = buf.borrow_mut();
        let min_words = bytes_to_qwords(256 * 1024);
        let cap = buffer.capacity();
        if cap < min_words {
            buffer.reserve(min_words - cap);
        }
        // Only resize (zeroing) when the buffer needs to grow;
        // NtQuerySystemInformation overwrites the buffer contents.
        let new_cap = buffer.capacity();
        if buffer.len() < new_cap {
            buffer.resize(new_cap, 0);
        }

        let mut return_length: u32 = 0;

        // Query system process information
        loop {
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    buffer.as_mut_ptr() as *mut _,
                    (buffer.len() * std::mem::size_of::<u64>()) as u32,
                    &mut return_length,
                )
            };

            if status.is_ok() {
                break;
            }

            // STATUS_INFO_LENGTH_MISMATCH - need bigger buffer
            if status.0 as u32 == 0xC0000004 {
                let current_bytes = buffer.len() * std::mem::size_of::<u64>();
                let requested = return_length as usize + 65536;
                let next_bytes = (current_bytes.saturating_mul(2)).max(requested);
                buffer.resize(bytes_to_qwords(next_bytes), 0);
                continue;
            }

            // Other (transient) error, e.g. STATUS_ACCESS_DENIED / low memory.
            // Signal failure so the caller preserves its previous good list and
            // baselines instead of seeing an empty list.
            return None;
        }

        let buf_bytes = buffer.len() * std::mem::size_of::<u64>();
        let byte_len = if return_length > 0 {
            (return_length as usize).min(buf_bytes)
        } else {
            buf_bytes
        };
        Some(f(SystemProcessList {
            buffer: &buffer,
            byte_len,
        }))
    })
}

// Keep NativeProcessInfo for compatibility if needed, or remove if unused.
// It was used in from_native, so we might need a version of it or update from_native.
// We'll update from_native to use SystemProcess.

/// CPU and I/O rate data computed from cache deltas. Lives in thread-local
/// scratch (see `PROCESS_RATES`) and is cleared+refilled each tick so the
/// per-tick table allocations disappear; `Default` gives the empty starting
/// state.
#[derive(Default)]
pub struct ProcessRates {
    pub cpu_percentages: HashMap<u32, f32>,
    pub io_rates: HashMap<u32, (u64, u64)>, // (read_rate, write_rate)
}

thread_local! {
    /// Per-tick rate tables (see [`ProcessRates`]). Borrowed through
    /// `with_process_rates` during the merge pass; never re-entered from
    /// inside that closure.
    static PROCESS_RATES: std::cell::RefCell<ProcessRates> =
        std::cell::RefCell::new(ProcessRates::default());
}

/// Runs `f` with the rate tables filled by the most recent
/// [`calculate_process_rates`] call on this thread.
pub fn with_process_rates<R>(f: impl FnOnce(&ProcessRates) -> R) -> R {
    PROCESS_RATES.with(|rates| f(&rates.borrow()))
}

/// Calculate CPU percentages and I/O rates for all processes using cache deltas
/// in a single write-lock pass.
pub fn calculate_process_rates(
    list: &SystemProcessList,
    cpu_capacity_delta: u64,
    max_cpu_percent: f32,
) {
    use super::cache::CACHE;

    PROCESS_RATES.with(|rates_cell| {
        let mut rates = rates_cell.borrow_mut();
        let ProcessRates {
            cpu_percentages,
            io_rates,
        } = &mut *rates;
        CACHE.update_and_compute_rates(
            list,
            cpu_capacity_delta,
            max_cpu_percent,
            cpu_percentages,
            io_rates,
        );
    });
}

/// Convert FILETIME (100-ns intervals since 1601) to Unix timestamp
#[inline]
pub fn filetime_to_unix(filetime: u64) -> u64 {
    // FILETIME epoch: January 1, 1601
    // Unix epoch: January 1, 1970
    // Difference: 116444736000000000 100-nanosecond intervals
    filetime.saturating_sub(116444736000000000) / 10_000_000
}

// SYSTEM_PROCESS_INFORMATION with actual field layout
// Reference: https://www.geoffchappell.com/studies/windows/km/ntoskrnl/api/ex/sysinfo/process.htm
// Note: #[repr(C)] handles alignment padding automatically
#[repr(C)]
struct SystemProcessInfo {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UNICODE_STRING,
    base_priority: i32,
    unique_process_id: HANDLE,
    inherited_from_unique_process_id: HANDLE,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

/// `SYSTEM_THREAD_INFORMATION` layout immediately following `SystemProcessInfo`
/// in `NtQuerySystemInformation(SystemProcessInformation)` output.
#[repr(C)]
struct SystemThreadInfo {
    kernel_time: i64,
    user_time: i64,
    create_time: i64,
    wait_time: u32,
    start_address: *const std::ffi::c_void,
    client_id_unique_process: HANDLE,
    client_id_unique_thread: HANDLE,
    priority: i32,
    base_priority: i32,
    context_switches: u32,
    thread_state: u32,
    wait_reason: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_size_includes_reservations_not_just_commit() {
        // The raw Windows record contains only integers and raw pointers.
        let mut raw: SystemProcessInfo = unsafe { std::mem::zeroed() };
        raw.virtual_size = 1 << 30;
        raw.pagefile_usage = 1 << 20;
        raw.working_set_size = 1 << 19;
        let process = SystemProcess {
            info: &raw,
            threads: &[],
        };
        assert_eq!(process.virtual_size(), 1 << 30);
        assert_eq!(process.working_set(), 1 << 19);
        let info = crate::system::ProcessInfo::from_raw(&process, 0.0, 1 << 32);
        assert_eq!(info.virtual_mem, 1 << 30);
    }
}
