use std::io;
use std::os::fd::RawFd;

use nix::errno::Errno;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};

const OPEN_FILES: &str = "/dev/fd";
const LAST_STANDARD: RawFd = 2;

pub fn keep_open_files_from_children() -> io::Result<()> {
    let open: Vec<RawFd> = std::fs::read_dir(OPEN_FILES)?
        .filter_map(|entry| {
            entry
                .map(|e| e.file_name().to_str()?.parse().ok())
                .transpose()
        })
        .collect::<io::Result<_>>()?;
    for file in open.into_iter().filter(|file| *file > LAST_STANDARD) {
        match fcntl(file, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC)) {
            Ok(_) | Err(Errno::EBADF) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
