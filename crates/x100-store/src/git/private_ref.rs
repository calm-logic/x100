//! Access to an assigned branch while git in the sandbox can rename its parent directories.
use rustix::fs::{Mode, OFlags, mkdirat, openat, renameat};
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::{Component, Path};

fn parent(base: &Path, rel: &Path, create: bool) -> io::Result<File> {
    let mut dir = File::open(base)?;
    for part in rel.components() {
        let Component::Normal(name) = part else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if create {
            match mkdirat(&dir, name, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        dir = openat(
            &dir,
            name,
            OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?
        .into();
    }
    Ok(dir)
}

pub(super) fn directory(base: &Path, path: &Path) -> io::Result<()> {
    parent(base, path, false).map(drop)
}

fn regular(dir: &File, name: &Path) -> io::Result<File> {
    let file: File = openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?
    .into();
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

fn loose(dir: &File, name: &Path) -> io::Result<String> {
    let mut value = String::new();
    regular(dir, name)?.take(201).read_to_string(&mut value)?;
    if value.len() > 200 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value.trim().to_owned())
}

pub(super) fn tip(base: &Path, branch: &str) -> Option<String> {
    let name = format!("refs/heads/{branch}");
    let path = Path::new(&name);
    let value = parent(base, path.parent().unwrap(), false)
        .and_then(|dir| loose(&dir, Path::new(path.file_name().unwrap())));
    match value {
        Ok(value) => Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => packed_tip(base, path).ok().flatten(),
        Err(_) => None,
    }
}

fn packed_tip(base: &Path, name: &Path) -> io::Result<Option<String>> {
    let dir = File::open(base)?;
    let file = match regular(&dir, Path::new("packed-refs")) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut reader = io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let len = (&mut reader).take(8192).read_until(b'\n', &mut line)?;
        if len == 0 {
            return Ok(None);
        }
        if len == 8192 && !line.ends_with(b"\n") {
            reader.skip_until(b'\n')?;
            continue;
        }
        let line = line.strip_suffix(b"\n").unwrap_or(&line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"#") || line.starts_with(b"^") {
            continue;
        }
        if let Some(space) = line.iter().position(|&b| b == b' ')
            && &line[space + 1..] == name.as_os_str().as_encoded_bytes()
        {
            let value = std::str::from_utf8(&line[..space]).map_err(io::Error::other)?;
            return Ok(Some(value.to_owned()));
        }
    }
}

pub(super) fn set(
    base: &Path,
    branch: &str,
    value: &str,
    expected: Option<&str>,
) -> io::Result<()> {
    let path = Path::new("refs/heads").join(branch);
    let dir = parent(base, path.parent().unwrap(), true)?;
    let name = path.file_name().unwrap();
    let lock = format!("{}.lock", name.to_string_lossy());
    let lock_path = base.join(path.with_file_name(&lock));
    let lock_error =
        |e: io::Error| io::Error::new(e.kind(), format!("ref lock {}: {e}", lock_path.display()));
    let mut file: File = openat(
        &dir,
        lock.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(|e| lock_error(e.into()))?
    .into();
    let result = (|| {
        let actual = match loose(&dir, Path::new(name)) {
            Ok(tip) => Some(tip),
            Err(e) if e.kind() == io::ErrorKind::NotFound => packed_tip(base, &path)?,
            // A leaf symlink can be replaced by rename without reading its target.
            Err(e) if e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => None,
            Err(e) => return Err(e),
        };
        if actual.as_deref() != expected {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "ref changed since it was read",
            ));
        }
        writeln!(file, "{}", value.trim())?;
        renameat(&dir, lock.as_str(), &dir, name)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(&dir, lock.as_str(), rustix::fs::AtFlags::empty());
    }
    result.map_err(lock_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{FileTypeExt, symlink};

    const BRANCH: &str = "x100/agent";
    const REF: &str = "refs/heads/x100/agent";
    const LOCK: &str = "refs/heads/x100/agent.lock";
    const OLD: &str = "1111111111111111111111111111111111111111";
    const NEW: &str = "2222222222222222222222222222222222222222";

    fn store() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("refs/heads")).unwrap();
        dir
    }

    #[test]
    fn symlinked_parent_is_rejected() {
        let dir = store();
        let outside = tempfile::tempdir().unwrap();
        let outside_ref = outside.path().join("agent");
        fs::write(&outside_ref, OLD).unwrap();
        symlink(outside.path(), dir.path().join("refs/heads/x100")).unwrap();
        fs::write(dir.path().join("packed-refs"), format!("{NEW} {REF}\n")).unwrap();

        assert_eq!(tip(dir.path(), BRANCH), None);
        assert!(set(dir.path(), BRANCH, NEW, Some(OLD)).is_err());
        assert_eq!(fs::read_to_string(outside_ref).unwrap(), OLD);
        assert!(!outside.path().join("agent.lock").exists());
    }

    #[test]
    fn stale_lock_is_kept_and_ref_is_untouched() {
        let dir = store();
        set(dir.path(), BRANCH, OLD, None).unwrap();
        let lock = dir.path().join(LOCK);
        fs::write(&lock, "stale").unwrap();

        let err = set(dir.path(), BRANCH, NEW, Some(OLD)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(
            err.to_string()
                .contains(&format!("ref lock {}", lock.display()))
        );
        assert_eq!(tip(dir.path(), BRANCH).as_deref(), Some(OLD));
        assert_eq!(fs::read_to_string(lock).unwrap(), "stale");
    }

    #[test]
    fn changed_tip_releases_the_lock_and_keeps_the_ref() {
        let dir = store();
        set(dir.path(), BRANCH, OLD, None).unwrap();
        let lock = dir.path().join(LOCK);

        let err = set(dir.path(), BRANCH, NEW, Some(NEW)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(
            err.to_string()
                .contains(&format!("ref lock {}", lock.display()))
        );
        assert!(err.to_string().contains("ref changed"));
        assert_eq!(tip(dir.path(), BRANCH).as_deref(), Some(OLD));
        assert!(!lock.exists());

        set(dir.path(), BRANCH, NEW, Some(OLD)).unwrap();
        assert_eq!(tip(dir.path(), BRANCH).as_deref(), Some(NEW));
    }

    #[test]
    fn packed_ref_skips_comments_peeled_and_oversize_lines() {
        let dir = store();
        let packed = format!(
            "#{NEW} {REF}\n^{NEW} {REF}\n{}{NEW} {REF}\n{OLD} {REF}\n",
            "a".repeat(8192)
        );
        let file = dir.path().join("packed-refs");
        fs::write(&file, &packed).unwrap();

        assert_eq!(tip(dir.path(), BRANCH).as_deref(), Some(OLD));
        set(dir.path(), BRANCH, NEW, Some(OLD)).unwrap();
        assert_eq!(tip(dir.path(), BRANCH).as_deref(), Some(NEW));
        assert_eq!(fs::read_to_string(file).unwrap(), packed);
    }

    #[test]
    fn directory_and_fifo_at_ref_are_rejected() {
        let dir = store();
        let path = dir.path().join(REF);
        fs::create_dir_all(&path).unwrap();
        fs::write(dir.path().join("packed-refs"), format!("{OLD} {REF}\n")).unwrap();

        assert_eq!(tip(dir.path(), BRANCH), None);
        assert_eq!(
            set(dir.path(), BRANCH, NEW, None).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(path.is_dir());
        assert!(!dir.path().join(LOCK).exists());

        fs::remove_dir(&path).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(tip(dir.path(), BRANCH), None);
        assert_eq!(
            set(dir.path(), BRANCH, NEW, None).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_fifo());
        assert!(!dir.path().join(LOCK).exists());
    }
}
