/// Per-core CPU time breakdown (in percentages)
#[derive(Default, Clone, Copy)]
#[allow(dead_code)]
pub struct CpuBreakdown {
    /// User mode CPU usage percentage
    pub user: f32,
    /// Kernel/system mode CPU usage percentage (excluding IRQ & DPC)
    pub system: f32,
    /// Hardware interrupt (IRQ) CPU usage percentage
    pub irq: f32,
    /// Deferred Procedure Call (DPC / SoftIRQ) CPU usage percentage
    pub softirq: f32,
    /// Idle percentage (for reference, not displayed in bar)
    pub idle: f32,
}

/// CPU usage information
#[derive(Default, Clone)]
pub struct CpuInfo {
    /// Per-core CPU usage percentages
    pub core_usage: Vec<f32>,
    /// Per-core CPU breakdown (user/system/idle)
    pub core_breakdown: Vec<CpuBreakdown>,
}

impl CpuInfo {
    /// Create CpuInfo using NtQuerySystemInformation(SystemProcessorPerformanceInformation)
    #[cfg(windows)]
    pub fn from_native() -> Self {
        let (core_usage, core_breakdown) = get_cpu_info_nt();
        Self {
            core_usage,
            core_breakdown,
        }
    }

    #[cfg(not(windows))]
    pub fn from_native() -> Self {
        Self::default()
    }

    /// In-place refresh reusing `core_usage`/`core_breakdown` capacity across ticks.
    #[cfg(windows)]
    pub fn refresh_in_place(&mut self) {
        get_cpu_info_nt_into(&mut self.core_usage, &mut self.core_breakdown);
    }

    #[cfg(not(windows))]
    pub fn refresh_in_place(&mut self) {
        *self = Self::default();
    }

    /// Zero readings for every logical processor: exactly what the counters'
    /// first sample reports (rates need two samples), without setting the
    /// counters up (see [`prime_counters`]).
    #[cfg(windows)]
    pub fn zero_fill(&mut self) {
        zero_readings(
            cached_processor_layout_len(),
            &mut self.core_usage,
            &mut self.core_breakdown,
        );
    }

    #[cfg(not(windows))]
    pub fn zero_fill(&mut self) {
        *self = Self::default();
    }
}

/// Take the priming sample so the next [`CpuInfo::refresh_in_place`] reports
/// real rates immediately (costs a single ~5us NT syscall, zero PDH overhead).
#[cfg(windows)]
pub(crate) fn prime_counters() {
    let (mut usage, mut breakdowns) = (Vec::new(), Vec::new());
    get_cpu_info_nt_into(&mut usage, &mut breakdowns);
}

#[cfg(not(windows))]
pub(crate) fn prime_counters() {}

/// `cpu_count` zero-usage readings (breakdowns fully idle).
#[cfg(windows)]
fn zero_readings(cpu_count: usize, core_usage: &mut Vec<f32>, breakdowns: &mut Vec<CpuBreakdown>) {
    core_usage.clear();
    core_usage.resize(cpu_count, 0.0);
    breakdowns.clear();
    breakdowns.resize(
        cpu_count,
        CpuBreakdown {
            user: 0.0,
            system: 0.0,
            irq: 0.0,
            softirq: 0.0,
            idle: 100.0,
        },
    );
}

/// Re-prime flag for [`reset_first_sample`]: clears the previous NT counter
/// baseline on the next collection so post-pause samples report 0% instead of
/// a gap-averaged rate.
#[cfg(windows)]
static CPU_REPRIME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Re-prime CPU counters so the first collection after the CPU gate is re-enabled
/// re-baselines (reports 0%) instead of a gap-averaged rate.
#[cfg(windows)]
pub(crate) fn reset_first_sample() {
    CPU_REPRIME.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(windows))]
pub(crate) fn reset_first_sample() {}

/// How often the processor topology is re-enumerated. Hot-add and processor-group
/// changes are rare, but per-tick enumeration costs a syscall per group on
/// every refresh *and* on every CPU% capacity-denominator update. Thirty
/// seconds matches the D3DKMT adapter topology check interval.
#[cfg(windows)]
const LAYOUT_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Cached processor topology shared by the per-tick CPU refresh and the CPU%
/// capacity denominator so neither enumerates processor groups every tick.
#[cfg(windows)]
static LAYOUT_CACHE: std::sync::Mutex<Option<CachedLayout>> = std::sync::Mutex::new(None);

/// The processor layout and when it was read.
#[cfg(windows)]
type CachedLayout = (Vec<(u16, u32)>, std::time::Instant);

/// Runs `f` against the cached layout, refreshing it under the lock when the
/// TTL has lapsed. Shared by the full-clone accessor and the clone-free len
/// accessor used on the per-tick hot paths.
#[cfg(windows)]
fn with_layout<R>(f: impl FnOnce(&[(u16, u32)]) -> R) -> R {
    let mut guard = LAYOUT_CACHE.lock().unwrap();
    let stale = guard
        .as_ref()
        .is_none_or(|(_, sampled_at)| sampled_at.elapsed() >= LAYOUT_TTL);
    if stale {
        *guard = Some((processor_layout(), std::time::Instant::now()));
    }
    f(guard
        .as_ref()
        .map(|(layout, _)| layout.as_slice())
        .unwrap_or(&[]))
}

/// Cached processor layout (see [`LAYOUT_TTL`]). The vector is tiny (one entry
/// per logical processor); cold paths (debug dumps) may clone it — hot paths
/// should prefer [`cached_processor_layout_len`].
#[cfg(windows)]
#[allow(dead_code)]
pub(crate) fn cached_processor_layout() -> Vec<(u16, u32)> {
    with_layout(<[(u16, u32)]>::to_vec)
}

/// Logical-processor count from the cached topology, without cloning the
/// layout vector (the per-tick callers only need the count).
#[cfg(windows)]
pub(crate) fn cached_processor_layout_len() -> usize {
    with_layout(<[(u16, u32)]>::len)
}

/// Flat list of (group, processor-in-group) for every active logical processor
/// across all Windows processor groups, in group-then-index order.
///
/// Windows splits systems with >64 logical processors into groups of up to 64.
/// `GetSystemInfo`/`dwNumberOfProcessors` and the legacy `\Processor(N)` PDH
/// counterset only ever see the *current* group (<=64), so high-core-count
/// servers/HEDT would show only the first 64 CPUs. Enumerating every group and
/// using the group-aware `\Processor Information(group,n)` counters makes them
/// all visible. Falls back to a single GetSystemInfo-sized group if the group
/// APIs report nothing.
#[cfg(windows)]
fn processor_layout() -> Vec<(u16, u32)> {
    use windows::Win32::System::Threading::{
        GetActiveProcessorCount, GetActiveProcessorGroupCount,
    };
    let mut layout = Vec::new();
    unsafe {
        let groups = GetActiveProcessorGroupCount();
        for group in 0..groups {
            let count = GetActiveProcessorCount(group);
            for n in 0..count {
                layout.push((group, n));
            }
        }
    }
    if layout.is_empty() {
        use windows::Win32::System::SystemInformation::GetSystemInfo;
        let count = unsafe {
            let mut si = std::mem::zeroed();
            GetSystemInfo(&mut si);
            si.dwNumberOfProcessors
        };
        for n in 0..count {
            layout.push((0, n));
        }
    }
    layout
}

/// Layout of `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` (class 8, 48 bytes).
#[cfg(any(windows, test))]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ProcessorPerfSample {
    idle_time: i64,
    kernel_time: i64, // Includes idle_time, dpc_time, and interrupt_time
    user_time: i64,
    dpc_time: i64,
    interrupt_time: i64,
    interrupt_count: u32,
    _pad: u32,
}

/// Compute per-core utilization and (user, system, irq, softirq, idle) breakdown
/// from two consecutive `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` samples.
#[cfg(any(windows, test))]
fn compute_core_breakdown(
    prev: ProcessorPerfSample,
    cur: ProcessorPerfSample,
) -> (f32, CpuBreakdown) {
    let d_idle = cur.idle_time.saturating_sub(prev.idle_time).max(0) as u64;
    let d_kernel = cur.kernel_time.saturating_sub(prev.kernel_time).max(0) as u64;
    let d_user = cur.user_time.saturating_sub(prev.user_time).max(0) as u64;
    let d_dpc = cur.dpc_time.saturating_sub(prev.dpc_time).max(0) as u64;
    let d_irq = cur
        .interrupt_time
        .saturating_sub(prev.interrupt_time)
        .max(0) as u64;

    let d_total = d_kernel.saturating_add(d_user);
    if d_total == 0 {
        return (
            0.0,
            CpuBreakdown {
                user: 0.0,
                system: 0.0,
                irq: 0.0,
                softirq: 0.0,
                idle: 100.0,
            },
        );
    }

    // In Windows NT, KernelTime includes IdleTime, InterruptTime, and DpcTime.
    let d_priv = d_kernel.saturating_sub(d_idle);
    let d_irq_clamped = d_irq.min(d_priv);
    let d_dpc_clamped = d_dpc.min(d_priv.saturating_sub(d_irq_clamped));
    let d_sys_pure = d_priv
        .saturating_sub(d_irq_clamped)
        .saturating_sub(d_dpc_clamped);

    let inv = 100.0 / (d_total as f64);
    let user = (d_user as f64 * inv).clamp(0.0, 100.0) as f32;
    let system = (d_sys_pure as f64 * inv).clamp(0.0, 100.0) as f32;
    let irq = (d_irq_clamped as f64 * inv).clamp(0.0, 100.0) as f32;
    let softirq = (d_dpc_clamped as f64 * inv).clamp(0.0, 100.0) as f32;
    let total = (user + system + irq + softirq).min(100.0);
    let idle = (100.0 - total).max(0.0);

    (
        total,
        CpuBreakdown {
            user,
            system,
            irq,
            softirq,
            idle,
        },
    )
}

/// Query `SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION` for all logical processors
/// across all processor groups. Uses 1 syscall on <=64-core hosts and 1 syscall
/// per processor group via `NtQuerySystemInformationEx` on >64-core hosts.
#[cfg(windows)]
fn sample_all_processors(
    out: &mut Vec<ProcessorPerfSample>,
    group_buf: &mut Vec<ProcessorPerfSample>,
) -> bool {
    use windows::Wdk::System::SystemInformation::{
        NtQuerySystemInformation, SystemProcessorPerformanceInformation,
    };
    use windows::Win32::System::Threading::{
        GetActiveProcessorCount, GetActiveProcessorGroupCount,
    };

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformationEx(
            system_information_class: i32,
            input_buffer: *const std::ffi::c_void,
            input_buffer_length: u32,
            system_information: *mut std::ffi::c_void,
            system_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
    }

    out.clear();
    let groups = unsafe { GetActiveProcessorGroupCount() };
    if groups <= 1 {
        let count = cached_processor_layout_len().max(1);
        out.resize(count, ProcessorPerfSample::default());
        let mut ret_len = 0u32;
        let status = unsafe {
            NtQuerySystemInformation(
                SystemProcessorPerformanceInformation,
                out.as_mut_ptr().cast(),
                (out.len() * std::mem::size_of::<ProcessorPerfSample>()) as u32,
                &mut ret_len,
            )
        };
        if status.is_err() {
            out.clear();
            return false;
        }
        let filled = (ret_len as usize) / std::mem::size_of::<ProcessorPerfSample>();
        out.truncate(filled.min(out.len()));
        return !out.is_empty();
    }

    // Multi-group host (>64 logical processors): query each group individually,
    // reusing `group_buf` across ticks to avoid a per-tick allocation.
    for group in 0..groups {
        let count = unsafe { GetActiveProcessorCount(group) } as usize;
        if count == 0 {
            continue;
        }
        group_buf.clear();
        group_buf.resize(count, ProcessorPerfSample::default());
        let mut ret_len = 0u32;
        let group_id: u16 = group;
        let nt_status = unsafe {
            NtQuerySystemInformationEx(
                SystemProcessorPerformanceInformation.0,
                (&raw const group_id).cast(),
                std::mem::size_of::<u16>() as u32,
                group_buf.as_mut_ptr().cast(),
                (group_buf.len() * std::mem::size_of::<ProcessorPerfSample>()) as u32,
                &mut ret_len,
            )
        };
        if nt_status < 0 {
            out.clear();
            return false;
        }
        let filled = (ret_len as usize) / std::mem::size_of::<ProcessorPerfSample>();
        out.extend_from_slice(&group_buf[..filled.min(group_buf.len())]);
    }
    !out.is_empty()
}

/// NT-based CPU info collection (single syscall per processor group, zero PDH
/// startup latency, includes IRQ and DPC/SoftIRQ breakdown).
#[cfg(windows)]
fn get_cpu_info_nt() -> (Vec<f32>, Vec<CpuBreakdown>) {
    let mut core_usage = Vec::new();
    let mut core_breakdown = Vec::new();
    get_cpu_info_nt_into(&mut core_usage, &mut core_breakdown);
    (core_usage, core_breakdown)
}

#[cfg(windows)]
fn get_cpu_info_nt_into(core_usage: &mut Vec<f32>, breakdowns: &mut Vec<CpuBreakdown>) {
    use std::sync::Mutex;

    #[derive(Default)]
    struct NtCpuState {
        prev: Vec<ProcessorPerfSample>,
        cur: Vec<ProcessorPerfSample>,
        group_buf: Vec<ProcessorPerfSample>,
    }

    static NT_CPU_STATE: Mutex<Option<NtCpuState>> = Mutex::new(None);

    let mut guard = NT_CPU_STATE.lock().unwrap();
    let state = guard.get_or_insert_with(NtCpuState::default);

    if CPU_REPRIME.swap(false, std::sync::atomic::Ordering::Relaxed) {
        state.prev.clear();
    }

    if !sample_all_processors(&mut state.cur, &mut state.group_buf) {
        zero_readings(cached_processor_layout_len(), core_usage, breakdowns);
        return;
    }

    let cpu_count = state.cur.len();
    if state.prev.len() != cpu_count {
        // First sample or processor hot-add/remove: store baseline and report 0%.
        state.prev.clear();
        state.prev.extend_from_slice(&state.cur);
        zero_readings(cpu_count, core_usage, breakdowns);
        return;
    }

    core_usage.clear();
    core_usage.reserve(cpu_count);
    breakdowns.clear();
    breakdowns.reserve(cpu_count);

    for (prev, &cur) in state.prev.iter_mut().zip(state.cur.iter()) {
        let (total, bd) = compute_core_breakdown(*prev, cur);
        core_usage.push(total);
        breakdowns.push(bd);
        *prev = cur;
    }
}

/// Diagnostics for CPU/processor-group enumeration (`--cpu-debug`): samples
/// per-core usage twice and reports the group layout.
#[cfg(windows)]
pub fn debug_dump() -> String {
    use std::fmt::Write as _;
    let layout = processor_layout();
    let groups = layout
        .iter()
        .map(|(g, _)| *g)
        .max()
        .map(|g| g + 1)
        .unwrap_or(0);
    let _ = get_cpu_info_nt(); // first sample primes the baseline
    std::thread::sleep(std::time::Duration::from_millis(300));
    let (usage, breakdown) = get_cpu_info_nt();

    let mut out = String::new();
    let _ = writeln!(out, "Logical processors: {}", layout.len());
    let _ = writeln!(out, "Processor groups:   {groups}");
    let per_group: std::collections::BTreeMap<u16, usize> =
        layout
            .iter()
            .fold(std::collections::BTreeMap::new(), |mut m, (g, _)| {
                *m.entry(*g).or_default() += 1;
                m
            });
    for (g, n) in &per_group {
        let _ = writeln!(out, "  group {g}: {n} processors");
    }
    let _ = writeln!(out, "\nper-core usage (after 300ms):");
    for (i, (u, bd)) in usage.iter().zip(breakdown.iter()).enumerate() {
        let _ = writeln!(
            out,
            "  CPU {i:>3}: {}%  (user {} sys {} irq {} dpc {})",
            crate::numfmt::tenths_str(*u, 5),
            crate::numfmt::tenths_str(bd.user, 0),
            crate::numfmt::tenths_str(bd.system, 0),
            crate::numfmt::tenths_str(bd.irq, 0),
            crate::numfmt::tenths_str(bd.softirq, 0),
        );
    }
    out
}

#[cfg(not(windows))]
pub fn debug_dump() -> String {
    "CPU / processor-group diagnostics are only available on Windows".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_core_breakdown_separates_user_sys_irq_dpc_idle() {
        let prev = ProcessorPerfSample {
            idle_time: 1000,
            kernel_time: 2000,
            user_time: 500,
            dpc_time: 100,
            interrupt_time: 50,
            ..Default::default()
        };
        // Delta: total = (2800-2000) + (700-500) = 1000
        // idle = 500 (50%), priv = 800-500 = 300 (30%: irq=50 [5%], dpc=100 [10%], pure sys=150 [15%])
        // user = 200 (20%) -> total busy = 50%
        let cur = ProcessorPerfSample {
            idle_time: 1500,
            kernel_time: 2800,
            user_time: 700,
            dpc_time: 200,
            interrupt_time: 100,
            ..Default::default()
        };
        let (total, bd) = compute_core_breakdown(prev, cur);
        assert!((total - 50.0).abs() < 0.01);
        assert!((bd.user - 20.0).abs() < 0.01);
        assert!((bd.system - 15.0).abs() < 0.01);
        assert!((bd.irq - 5.0).abs() < 0.01);
        assert!((bd.softirq - 10.0).abs() < 0.01);
        assert!((bd.idle - 50.0).abs() < 0.01);
    }
}
