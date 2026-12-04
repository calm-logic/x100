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

fn loose(base: &Path, name: &Path) -> io::Result<String> {
    let dir = parent(base, name.parent().unwrap(), false)?;
    let mut value = String::new();
    regular(&dir, Path::new(name.file_name().unwrap()))?
        .take(201)
        .read_to_string(&mut value)?;
    if value.len() > 200 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value.trim().to_owned())
}

pub(super) fn tip(base: &Path, branch: &str) -> Option<String> {
    let name = format!("refs/heads/{branch}");
    match loose(base, Path::new(&name)) {
        Ok(value) => return Some(value),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let dir = File::open(base).ok()?;
    let file = regular(&dir, Path::new("packed-refs")).ok()?;
    let mut reader = io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let len = (&mut reader).take(8192).read_until(b'\n', &mut line).ok()?;
        if len == 0 {
            return None;
        }
        if len == 8192 && !line.ends_with(b"\n") {
            reader.skip_until(b'\n').ok()?;
            continue;
        }
        let line = line.strip_suffix(b"\n").unwrap_or(&line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"#") || line.starts_with(b"^") {
            continue;
        }
        if let Some(space) = line.iter().position(|&b| b == b' ')
            && &line[space + 1..] == name.as_bytes()
        {
            return std::str::from_utf8(&line[..space]).ok().map(str::to_owned);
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
    let mut file: File = openat(
        &dir,
        lock.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?
    .into();
    let result = (|| {
        if tip(base, branch).as_deref() != expected {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        writeln!(file, "{}", value.trim())?;
        renameat(&dir, lock.as_str(), &dir, name)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(&dir, lock.as_str(), rustix::fs::AtFlags::empty());
    }
    result
}
