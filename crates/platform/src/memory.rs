//! How much memory another process holds.

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

/// The bytes that process `id` holds: its private memory on Windows, its resident memory
/// elsewhere. `None` when that cannot be read.
pub fn of_process(id: u32) -> Option<u64> {
    let pid = Pid::from_u32(id);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        false,
        ProcessRefreshKind::nothing().with_memory().without_tasks(),
    );
    let process = system.process(pid)?;
    // sysinfo calls the private bytes of Windows "virtual"; elsewhere that is address space.
    let bytes = if cfg!(windows) {
        process.virtual_memory()
    } else {
        process.memory()
    };
    (bytes > 0).then_some(bytes)
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_process_holds_memory() {
        assert!(super::of_process(std::process::id()).is_some());
    }
}
