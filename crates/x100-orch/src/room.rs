use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use x100_core::capacity::{ByteCount, Room};

pub type RoomProbe = Arc<dyn Fn() -> Option<Room> + Send + Sync>;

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
