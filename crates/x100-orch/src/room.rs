//! Measuring the machine's room: free memory, and free space on the disks that hold the daemon's
//! data and the projects' code. Read when a driver is about to start, and when a client asks.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use x100_core::capacity::{ByteCount, Room};

/// The machine's room now, or `None` when it cannot be measured.
pub type RoomProbe = Arc<dyn Fn() -> Option<Room> + Send + Sync>;

/// Measures the machine this daemon runs on. Disk space is the least free among `paths` that
/// exist, so a full disk under the projects' code counts even when the daemon's data is on
/// another.
pub fn measure_room(paths: Vec<PathBuf>) -> RoomProbe {
    let system = Mutex::new(sysinfo::System::new());
    Arc::new(move || {
        let (memory_free, memory_total) = {
            let mut s = system.lock().expect("room lock");
            s.refresh_memory();
            (s.available_memory(), s.total_memory())
        };
        let disk = paths
            .iter()
            .filter_map(|p| disk_of(p))
            .min_by_key(|(free, _)| *free)?;
        Some(Room {
            memory_free: ByteCount(memory_free),
            memory_total: ByteCount(memory_total),
            disk_free: ByteCount(disk.0),
            disk_total: ByteCount(disk.1),
        })
    })
}

/// Free and total bytes on the file system that holds `path`, or its nearest existing parent.
// The widths of these counts differ between Linux and macOS.
#[allow(clippy::useless_conversion)]
fn disk_of(path: &Path) -> Option<(u64, u64)> {
    let at = path.ancestors().find(|p| p.exists())?;
    let s = nix::sys::statvfs::statvfs(at).ok()?;
    let block = u64::from(s.fragment_size());
    Some((
        u64::from(s.blocks_available()).saturating_mul(block),
        u64::from(s.blocks()).saturating_mul(block),
    ))
}
