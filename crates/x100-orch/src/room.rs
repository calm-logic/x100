use std::path::{Path, PathBuf};
use std::sync::Arc;

use x100_core::capacity::{ByteCount, Room};

pub type RoomProbe = Arc<dyn Fn() -> Option<Room> + Send + Sync>;

pub fn measure_room(paths: Vec<PathBuf>) -> RoomProbe {
    Arc::new(move || {
        let (memory_free, memory_total) = x100_sandbox::memory::memory();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_room_reads_real_free_memory() {
        let dir = tempfile::tempdir().unwrap();
        let room = measure_room(vec![dir.path().to_path_buf()])().expect("a room");
        assert!(room.memory_total.0 > 0);
        assert!(room.memory_free.0 > 0, "free memory read as 0");
        assert!(room.memory_free.0 <= room.memory_total.0);
    }
}
