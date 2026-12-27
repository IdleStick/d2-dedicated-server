//! How busy the computer is, and how much of it this program and the processes it started use.

use std::collections::{HashMap, HashSet};

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::memory;

/// What one look at the computer shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Of the whole computer's capacity, 0 to 100.
    pub cpu_percent: f32,
    /// This process and all it started, as a share of the whole computer's capacity, 0 to 100.
    pub own_cpu_percent: f32,
    /// What this process and all it started hold, in bytes.
    pub own_memory: u64,
    pub used_memory: u64,
    pub total_memory: u64,
}

/// Reads the load since its last reading, so the first reading after [`Sampler::new`] needs some
/// time to pass first. What it counts as its own: the process it was made for, what that started,
/// and the processes named at each reading with what they started.
pub struct Sampler {
    system: System,
    root: Pid,
}

impl Sampler {
    /// Follows the process `root` and what it started.
    pub fn new(root: u32) -> Self {
        let mut sampler = Self {
            system: System::new(),
            root: Pid::from_u32(root),
        };
        sampler.refresh();
        sampler
    }

    fn refresh(&mut self) {
        self.system.refresh_cpu_usage();
        self.system.refresh_memory();
        // Only the figures read below. All processes, since the ones started by the root are only
        // known by their parent.
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu().with_memory(),
        );
    }

    /// `others`: processes that are not descendants but belong to it, such as a database server
    /// that a launcher started and left.
    pub fn read(&mut self, others: &[u32]) -> Reading {
        self.refresh();
        let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
        for (&pid, process) in self.system.processes() {
            if let Some(parent) = process.parent() {
                children.entry(parent).or_default().push(pid);
            }
        }
        // A visited set, since a parent id can be reused by the system and so form a loop.
        let mut pending = vec![self.root];
        pending.extend(others.iter().map(|&id| Pid::from_u32(id)));
        let mut seen: HashSet<Pid> = pending.iter().copied().collect();
        let (mut cpu, mut bytes) = (0.0, 0);
        while let Some(pid) = pending.pop() {
            if let Some(process) = self.system.process(pid) {
                cpu += process.cpu_usage();
                bytes += memory::held(process);
            }
            for &child in children.get(&pid).into_iter().flatten() {
                if seen.insert(child) {
                    pending.push(child);
                }
            }
        }
        // A process reports its use as a share of one core.
        let cores = self.system.cpus().len().max(1) as f32;
        Reading {
            cpu_percent: self.system.global_cpu_usage().clamp(0.0, 100.0),
            own_cpu_percent: (cpu / cores).clamp(0.0, 100.0),
            own_memory: bytes,
            used_memory: self.system.used_memory(),
            total_memory: self.system.total_memory(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Sampler;

    #[test]
    fn reads_this_process_and_the_computer() {
        let reading = Sampler::new(std::process::id()).read(&[]);
        assert!(reading.own_memory > 0);
        assert!(reading.total_memory >= reading.used_memory);
    }
}
