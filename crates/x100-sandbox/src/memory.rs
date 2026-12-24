pub fn memory() -> (u64, u64) {
    let mut s = sysinfo::System::new();
    s.refresh_memory();
    (free_memory(&s), s.total_memory())
}

fn free_memory(s: &sysinfo::System) -> u64 {
    if cfg!(target_os = "macos") {
        return s.total_memory().saturating_sub(s.used_memory());
    }
    s.available_memory()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_memory_is_read_and_within_the_total() {
        let (free, total) = memory();
        assert!(total > 0);
        assert!(free > 0, "free memory read as 0");
        assert!(free <= total);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn compressed_memory_is_not_taken_off_twice() {
        let counted = |name: &str| -> u64 {
            let out = std::process::Command::new("vm_stat").output().unwrap();
            let out = String::from_utf8(out.stdout).unwrap();
            let line = out.lines().find(|l| l.starts_with(name)).expect(name);
            let pages = line.rsplit(' ').next().unwrap().trim_end_matches('.');
            pages.parse::<u64>().unwrap()
        };
        let page = nix::unistd::sysconf(nix::unistd::SysconfVar::PAGE_SIZE);
        let page = u64::try_from(page.unwrap().unwrap()).unwrap();
        let reclaimable = (counted("Pages free") + counted("Pages inactive")) * page;
        let (free, total) = memory();
        let apart = free.abs_diff(reclaimable);
        assert!(apart < total / 10, "{free} free, {reclaimable} counted");
    }
}
