//! How much room a drive has.

use std::path::Path;

use sysinfo::Disks;

/// The bytes free for `folder`'s drive. `None` when the system does not name a drive for it.
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = std::path::absolute(folder).ok()?;
    let disks = Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|disk| folder.starts_with(disk.mount_point()))
        // A drive mounted inside another is the one that counts.
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}
