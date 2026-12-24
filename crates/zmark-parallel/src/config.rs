//! Pool sizing heuristics and threshold configuration.

use std::num::NonZeroUsize;

/// Default minimum input size (64 KiB) for Tier 1 parallel leaf rendering.
pub const DEFAULT_TIER1_MIN_BYTES: usize = 64 * 1024;
/// Default minimum input size (256 KiB) for Tier 2 speculative chunked parsing.
pub const DEFAULT_TIER2_MIN_BYTES: usize = 256 * 1024;
/// Default minimum document size (64 KiB) for intra-document splitting inside
/// [`ParallelPool::render_batch`](crate::ParallelPool::render_batch).
pub const DEFAULT_BATCH_SPLIT_MIN_BYTES: usize = 64 * 1024;

/// Default spin window in microseconds for quiet workstation mode.
pub const DEFAULT_QUIET_SPIN_US: u32 = 50;
/// Default spin window in microseconds for full-throughput batch mode.
pub const DEFAULT_BATCH_SPIN_US: u32 = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SizingPreset {
    Quiet,
    Batch,
    Explicit(usize),
}

/// Configuration for constructing a [`ParallelPool`](crate::ParallelPool).
///
/// Default sizing uses best-effort OS heuristics (querying process CPU affinity
/// and physical-core topology on Linux, or conservative performance-core
/// estimates on macOS) rather than hard core-pinning guarantees. Call
/// [`PoolConfig::threads`] whenever an exact active thread count is desired.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoolConfig {
    sizing: SizingPreset,
    max_spin_us: u32,
    tier1_min_bytes: usize,
    tier2_min_bytes: usize,
    batch_split_min_bytes: usize,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl PoolConfig {
    /// Quiet workstation heuristic default: reserves headroom for interactive
    /// desktop tasks and avoids spilling onto efficiency cores or SMT siblings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sizing: SizingPreset::Quiet,
            max_spin_us: DEFAULT_QUIET_SPIN_US,
            tier1_min_bytes: DEFAULT_TIER1_MIN_BYTES,
            tier2_min_bytes: DEFAULT_TIER2_MIN_BYTES,
            batch_split_min_bytes: DEFAULT_BATCH_SPLIT_MIN_BYTES,
        }
    }

    /// Full-throughput batch heuristic preset: targets permitted physical or
    /// performance cores with a longer spin window before parking idle workers.
    #[must_use]
    pub fn batch() -> Self {
        Self {
            sizing: SizingPreset::Batch,
            max_spin_us: DEFAULT_BATCH_SPIN_US,
            tier1_min_bytes: DEFAULT_TIER1_MIN_BYTES,
            tier2_min_bytes: DEFAULT_TIER2_MIN_BYTES,
            batch_split_min_bytes: DEFAULT_BATCH_SPLIT_MIN_BYTES,
        }
    }

    /// Sets an explicit total active thread count (`n.max(1)`).
    ///
    /// Because the calling thread acts as Worker 0, the pool spawns exactly
    /// `n - 1` background threads.
    #[must_use]
    pub fn threads(mut self, n: usize) -> Self {
        self.sizing = SizingPreset::Explicit(n.max(1));
        self
    }

    /// Sets the maximum wall-clock spin duration (in microseconds) before an
    /// idle background worker parks on its condition variable.
    ///
    /// Passing `0` disables spinning completely so idle workers park
    /// immediately.
    #[must_use]
    pub fn max_spin_us(mut self, us: u32) -> Self {
        self.max_spin_us = us;
        self
    }

    /// Sets the minimum document size in bytes for Tier 1 parallel leaf
    /// rendering (default: `65_536`).
    #[must_use]
    pub fn tier1_min_bytes(mut self, bytes: usize) -> Self {
        self.tier1_min_bytes = bytes;
        self
    }

    /// Sets the minimum document size in bytes for Tier 2 speculative chunked
    /// block parsing (default: `262_144`).
    #[must_use]
    pub fn tier2_min_bytes(mut self, bytes: usize) -> Self {
        self.tier2_min_bytes = bytes;
        self
    }

    /// Sets the minimum document size in bytes for intra-document splitting
    /// during [`ParallelPool::render_batch`](crate::ParallelPool::render_batch)
    /// (default: `65_536`).
    #[must_use]
    pub fn batch_split_min_bytes(mut self, bytes: usize) -> Self {
        self.batch_split_min_bytes = bytes;
        self
    }

    /// Returns the active thread count that [`ParallelPool::try_new`](crate::ParallelPool::try_new)
    /// will configure for this host.
    #[must_use]
    pub fn resolved_threads(&self) -> usize {
        match self.sizing {
            SizingPreset::Explicit(n) => n.max(1),
            SizingPreset::Quiet => heuristic_quiet_threads(),
            SizingPreset::Batch => heuristic_batch_threads(),
        }
    }

    #[inline]
    pub(crate) fn spin_us(&self) -> u32 {
        self.max_spin_us
    }

    #[inline]
    pub(crate) fn tier1_threshold(&self) -> usize {
        self.tier1_min_bytes
    }

    #[inline]
    pub(crate) fn tier2_threshold(&self) -> usize {
        self.tier2_min_bytes
    }

    #[inline]
    pub(crate) fn batch_split_threshold(&self) -> usize {
        self.batch_split_min_bytes
    }
}

fn logical_parallelism() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

#[cfg(target_os = "macos")]
fn heuristic_quiet_threads() -> usize {
    let avail = logical_parallelism();
    // Conservative Apple Silicon performance-core heuristic avoiding E-core
    // spill (e.g., 4 on 8/10-core 4P+4E/4P+6E systems; 6 on 12/14-core;
    // 8 on 16-core 12P+4E).
    match avail {
        0..=4 => avail.max(1),
        5..=10 => 4,
        11..=14 => 6,
        15..=16 => 8,
        n => (n / 2).clamp(8, 12),
    }
}

#[cfg(target_os = "macos")]
fn heuristic_batch_threads() -> usize {
    let avail = logical_parallelism();
    match avail {
        0..=4 => avail.max(1),
        5..=10 => 4,
        11..=12 => 8,
        13..=14 => 10,
        15..=16 => 12,
        n => ((n * 3) / 4).max(1),
    }
}

#[cfg(target_os = "linux")]
fn linux_permitted_physical_cores() -> Option<usize> {
    use std::collections::BTreeSet;

    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let allowed_line = status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))?
        .trim();
    let allowed = parse_cpu_list(allowed_line);
    if allowed.is_empty() {
        return None;
    }

    let mut distinct_cores: BTreeSet<usize> = BTreeSet::new();
    let mut saw_topology = false;
    for &cpu in &allowed {
        let path_core = format!("/sys/devices/system/cpu/cpu{cpu}/topology/core_cpus_list");
        let path_sib = format!("/sys/devices/system/cpu/cpu{cpu}/topology/thread_siblings_list");
        let raw =
            std::fs::read_to_string(&path_core).or_else(|_| std::fs::read_to_string(&path_sib));
        if let Ok(text) = raw {
            let siblings = parse_cpu_list(text.trim());
            if let Some(&min_sib) = siblings.first() {
                saw_topology = true;
                distinct_cores.insert(min_sib);
                continue;
            }
        }
        distinct_cores.insert(cpu);
    }
    if saw_topology {
        Some(distinct_cores.len().max(1))
    } else {
        Some(allowed.len().max(1))
    }
}

#[cfg(target_os = "linux")]
fn parse_cpu_list(spec: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(start), Ok(end)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                if start <= end && end - start <= 4096 {
                    out.extend(start..=end);
                }
            }
        } else if let Ok(cpu) = part.parse::<usize>() {
            out.push(cpu);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(target_os = "linux")]
fn heuristic_quiet_threads() -> usize {
    let phys =
        linux_permitted_physical_cores().unwrap_or_else(|| (logical_parallelism() / 2).max(1));
    let avail = logical_parallelism();
    let bounded = phys.min(avail);
    if bounded <= 2 {
        bounded.max(1)
    } else if bounded <= 6 {
        bounded - 1
    } else {
        ((bounded * 3) / 4).clamp(4, 8)
    }
}

#[cfg(target_os = "linux")]
fn heuristic_batch_threads() -> usize {
    let phys =
        linux_permitted_physical_cores().unwrap_or_else(|| (logical_parallelism() / 2).max(1));
    phys.min(logical_parallelism()).max(1)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn heuristic_quiet_threads() -> usize {
    (logical_parallelism() / 2).clamp(1, 8)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn heuristic_batch_threads() -> usize {
    logical_parallelism().max(1)
}
