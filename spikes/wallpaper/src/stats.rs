//! Small numbers: percentiles, and what a process costs according to /proc.

use std::collections::HashSet;
use std::fs;
use std::time::{Duration, Instant};

/// The value that `p` percent of the samples stay at or below.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() { return f64::NAN }
    sorted[((sorted.len() - 1) as f64 * p / 100.0).round() as usize]
}

pub fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Cost {
    /// User and system time from /proc/PID/stat, counted by the kernel in ticks of 10 ms.
    pub cpu_ticks_ms: f64,
    /// The same from the scheduler, in nanoseconds, over all threads.
    pub cpu_ms: f64,
    /// Time the GPU's graphics engine worked for this process.
    pub gfx_ms: f64,
    pub rss_kb: u64,
    pub pss_kb: u64,
    pub vram_kb: u64,
    pub gtt_kb: u64,
}

fn field(text: &str, name: &str) -> u64 {
    text.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

impl Cost {
    pub fn of(pid: u32) -> Result<Cost, String> {
        let read = |f: &str| fs::read_to_string(format!("/proc/{pid}/{f}")).map_err(|e| format!("/proc/{pid}/{f}: {e}"));
        let stat = read("stat")?;
        // The name in brackets may hold spaces, so count fields after it.
        let after: Vec<&str> = stat.rsplit(')').next().unwrap_or("").split_whitespace().collect();
        let tick = |i: usize| after.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) * 10.0;
        let mut c = Cost { cpu_ticks_ms: tick(11) + tick(12), ..Cost::default() };
        for task in fs::read_dir(format!("/proc/{pid}/task")).map_err(|e| e.to_string())?.flatten() {
            let ns = fs::read_to_string(task.path().join("schedstat")).ok().and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok());
            c.cpu_ms += ns.unwrap_or(0.0) / 1e6;
        }
        c.rss_kb = field(&read("status")?, "VmRSS:");
        c.pss_kb = field(&read("smaps_rollup").unwrap_or_default(), "Pss:");
        // One GPU context can be open under several file numbers. The kernel gives each context an ID.
        let mut seen = HashSet::new();
        for fd in fs::read_dir(format!("/proc/{pid}/fdinfo")).map_err(|e| format!("/proc/{pid}/fdinfo: {e}"))?.flatten() {
            let Ok(info) = fs::read_to_string(fd.path()) else { continue };
            let id = field(&info, "drm-client-id:");
            if id == 0 || !seen.insert(id) { continue }
            c.gfx_ms += field(&info, "drm-engine-gfx:") as f64 / 1e6;
            c.vram_kb += field(&info, "drm-memory-vram:");
            c.gtt_kb += field(&info, "drm-memory-gtt:");
        }
        Ok(c)
    }
}

/// `amdgpu`'s sensors: graphics clock in MHz and power of the whole chip (CPU and GPU) in watts.
pub fn chip() -> Option<(f64, f64)> {
    let dir = fs::read_dir("/sys/class/hwmon").ok()?.flatten().map(|d| d.path()).find(|p| fs::read_to_string(p.join("name")).is_ok_and(|n| n.trim() == "amdgpu"))?;
    let read = |f: &str| fs::read_to_string(dir.join(f)).ok()?.trim().parse::<f64>().ok();
    Some((read("freq1_input")? / 1e6, read("power1_input")? / 1e6))
}

/// `probe SECONDS PID...`: what each process costs per second, side by side.
pub fn probe(mut a: crate::args::Args) -> Result<(), String> {
    let seconds = crate::args::parse("seconds", &a.word().ok_or("probe needs SECONDS and PIDs")?, 0.1, 600.0)?;
    let mut pids = vec![];
    while let Some(p) = a.word() {
        pids.push(p.parse::<u32>().map_err(|_| format!("{p} is not a process ID"))?);
    }
    a.finish()?;
    let before = pids.iter().map(|&p| Cost::of(p)).collect::<Result<Vec<_>, _>>()?;
    let start = Instant::now();
    let (mut mhz, mut watts) = (vec![], vec![]);
    while start.elapsed().as_secs_f64() < seconds {
        std::thread::sleep(Duration::from_millis(100));
        if let Some((m, w)) = chip() {
            mhz.push(m);
            watts.push(w);
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    for (&pid, b) in pids.iter().zip(before) {
        let c = Cost::of(pid)?;
        println!(
            "pid {pid} cpu {:.2} stat {:.1} gfx {:.2} rss {:.1} pss {:.1} vram {:.1} gtt {:.1} sclk {:.0} watt {:.1}",
            (c.cpu_ms - b.cpu_ms) / elapsed, (c.cpu_ticks_ms - b.cpu_ticks_ms) / elapsed, (c.gfx_ms - b.gfx_ms) / elapsed,
            c.rss_kb as f64 / 1024.0, c.pss_kb as f64 / 1024.0, c.vram_kb as f64 / 1024.0, c.gtt_kb as f64 / 1024.0, mean(&mhz), mean(&watts)
        );
    }
    Ok(())
}
