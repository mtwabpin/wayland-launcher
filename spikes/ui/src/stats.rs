//! Numbers from the kernel, and percentiles. Shared by the prototype and the test tool.
#![allow(dead_code)]

use std::{collections::HashMap, fs, time::Duration};

/// Nanoseconds on the monotonic clock, the same clock in every process.
pub fn now_ns() -> u64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid out pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

/// CPU time of a whole process, all threads. Nanosecond resolution, unlike /proc/<pid>/stat.
pub fn cpu_time(pid: i32) -> Duration {
    let mut clock = 0;
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: both are valid out pointers; a wrong pid gives an error and leaves zero.
    unsafe {
        if libc::clock_getcpuclockid(pid, &mut clock) == 0 {
            libc::clock_gettime(clock, &mut t);
        }
    }
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// Voluntary and forced context switches of every thread: wakeups, which an idle process must not have.
pub fn switches(pid: i32) -> u64 {
    let Ok(tasks) = fs::read_dir(format!("/proc/{pid}/task")) else { return 0 };
    tasks
        .flatten()
        .filter_map(|task| fs::read_to_string(task.path().join("status")).ok())
        .flat_map(|status| {
            status
                .lines()
                .filter(|l| l.contains("ctxt_switches"))
                .filter_map(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
                .collect::<Vec<_>>()
        })
        .sum()
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Gpu {
    /// Time on the graphics engine.
    pub gfx: Duration,
    pub vram_kib: u64,
    pub gtt_kib: u64,
}

/// GPU use from the DRM file descriptors. Two descriptors of one client count once.
pub fn gpu(pid: i32) -> Gpu {
    let mut clients: HashMap<String, Gpu> = HashMap::new();
    let Ok(infos) = fs::read_dir(format!("/proc/{pid}/fdinfo")) else { return Gpu::default() };
    for info in infos.flatten() {
        let Ok(text) = fs::read_to_string(info.path()) else { continue };
        let field = |name: &str| {
            text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')?.split_whitespace().next().map(str::to_owned))
        };
        let Some(client) = field("drm-client-id") else { continue };
        let number = |name: &str| field(name).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        clients.insert(
            client,
            Gpu {
                gfx: Duration::from_nanos(number("drm-engine-gfx")),
                vram_kib: number("drm-memory-vram"),
                gtt_kib: number("drm-memory-gtt"),
            },
        );
    }
    clients.values().fold(Gpu::default(), |a, b| Gpu {
        gfx: a.gfx + b.gfx,
        vram_kib: a.vram_kib + b.vram_kib,
        gtt_kib: a.gtt_kib + b.gtt_kib,
    })
}

/// Memory in KiB. Idle programs are squeezed by the kernel when memory is short, so what sits in swap counts too.
#[derive(Clone, Copy, Default, Debug)]
pub struct Memory {
    pub rss: u64,
    pub pss: u64,
    /// The program's own data, in memory or in swap. The part that no other program could share.
    pub own: u64,
    /// Largest resident size so far.
    pub peak: u64,
}

pub fn memory(pid: i32) -> Memory {
    let text = fs::read_to_string(format!("/proc/{pid}/smaps_rollup")).unwrap_or_default();
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let field = |text: &str, name: &str| {
        text.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0)
    };
    let swap = field(&text, "SwapPss:");
    Memory {
        rss: field(&text, "Rss:"),
        pss: field(&text, "Pss:") + swap,
        own: field(&text, "Pss_Anon:") + swap,
        peak: field(&status, "VmHWM:"),
    }
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// `n, median, p95, p99, worst` of a list in milliseconds.
pub fn summary(values: &[f64]) -> String {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    format!(
        "n={} median={:.2} p95={:.2} p99={:.2} worst={:.2}",
        v.len(),
        percentile(&v, 0.5),
        percentile(&v, 0.95),
        percentile(&v, 0.99),
        v.last().copied().unwrap_or(f64::NAN)
    )
}
