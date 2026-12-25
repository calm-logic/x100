use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use crate::seatbelt::real;
use crate::{Error, Mount, io};

const HEADLESS: &str = "chromium_headless_shell-";
const FULL: &str = "chromium-";
const LIBRARY: &str = "x100-ports.dylib";

pub(crate) struct Browsers {
    pub shown: PathBuf,
    ports: PathBuf,
}

impl Browsers {
    pub(crate) fn open(installed: &Path, own: &Path) -> Result<Browsers, Error> {
        let ports = own.join("ports");
        let library = ports.join(LIBRARY);
        let making = |p: &Path| io(format!("making {}", p.display()));
        std::fs::create_dir_all(&ports).map_err(making(&ports))?;
        std::fs::write(&library, x100_seatbelt::PORT_LIBRARY).map_err(making(&library))?;
        let shown = own.join("browsers");
        show(installed, &shown, &real(&library))?;
        Ok(Browsers { shown, ports })
    }

    pub(crate) fn mounts(&self) -> [Mount; 2] {
        [Mount::read_only(&self.shown), Mount::read_only(&self.ports)]
    }
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let reading = || format!("reading {}", dir.display());
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io(reading()))? {
        found.push(entry.map_err(io(reading()))?.path());
    }
    found.sort();
    Ok(found)
}

fn show(installed: &Path, shown: &Path, library: &Path) -> Result<(), Error> {
    let making = |p: &Path| io(format!("making {}", p.display()));
    match std::fs::remove_dir_all(shown) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(making(shown)(e)),
        _ => {}
    }
    std::fs::create_dir_all(shown).map_err(making(shown))?;
    for from in entries(installed)? {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        let headless = name.starts_with(HEADLESS);
        if !headless && !name.starts_with(FULL) {
            let to = shown.join(&*name);
            symlink(&from, &to).map_err(making(&to))?;
            continue;
        }
        for inside in entries(&from)? {
            let to = |p: &Path| shown.join(p.strip_prefix(installed).unwrap_or(p));
            if !inside.is_dir() {
                std::fs::create_dir_all(to(&from)).map_err(making(&to(&from)))?;
                std::fs::write(to(&inside), "").map_err(making(&to(&inside)))?;
                continue;
            }
            for program in programs_in(&inside)? {
                let at = to(&program);
                let script = match headless {
                    true => stand_in(library, &real(&program)),
                    false => NO_WINDOW.to_owned(),
                };
                std::fs::create_dir_all(at.parent().unwrap_or(shown)).map_err(making(&at))?;
                std::fs::write(&at, script).map_err(making(&at))?;
                std::fs::set_permissions(&at, PermissionsExt::from_mode(0o755))
                    .map_err(making(&at))?;
            }
        }
    }
    Ok(())
}

const NO_WINDOW: &str = "#!/bin/sh
echo 'x100: only the headless Chromium runs in a sandbox on macOS. Launch it with headless: true \
and no channel.' >&2
exit 1
";

fn programs_in(build: &Path) -> Result<Vec<PathBuf>, Error> {
    let plain = build.join("chrome-headless-shell");
    if plain.is_file() {
        return Ok(vec![plain]);
    }
    let mut found = Vec::new();
    for app in entries(build)? {
        let programs = app.join("Contents/MacOS");
        if programs.is_dir() {
            found.extend(entries(&programs)?);
        }
    }
    Ok(found)
}

fn stand_in(library: &Path, program: &Path) -> String {
    let quoted = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\\''"));
    let (library, program) = (quoted(library), quoted(program));
    format!(
        "#!/bin/sh\nexport DYLD_INSERT_LIBRARIES={library}\n\
         for arg; do [ \"$arg\" = --no-sandbox ] && exec {program} \"$@\"; done\n\
         exec {program} --no-sandbox \"$@\"\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installed_in(base: &Path) -> (PathBuf, PathBuf, PathBuf) {
        let installed = base.join("ms-playwright");
        let headless = installed.join("chromium_headless_shell-1/chrome-headless-shell-mac-arm64");
        let full = installed.join("chromium-1/chrome-mac/Chrome.app/Contents/MacOS");
        for dir in [&headless, &full, &installed.join("ffmpeg-1")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(full.join("Chrome"), "real").unwrap();
        for build in ["chromium_headless_shell-1", "chromium-1"] {
            std::fs::write(installed.join(build).join("INSTALLATION_COMPLETE"), "").unwrap();
        }
        (
            installed,
            headless.join("chrome-headless-shell"),
            full.join("Chrome"),
        )
    }

    #[test]
    fn the_shown_folder_holds_a_stand_in_for_each_build_and_links_the_rest() {
        let base = tempfile::tempdir().unwrap();
        let (installed, headless, full) = installed_in(base.path());
        std::fs::write(&headless, "real").unwrap();
        let shown = base.path().join("shown");
        for _ in 0..2 {
            show(&installed, &shown, Path::new("/o'dd/ports.dylib")).unwrap();
        }
        let read = |p: &Path| {
            std::fs::read_to_string(shown.join(p.strip_prefix(&installed).unwrap())).unwrap()
        };
        let stand_in = read(&headless);
        assert!(
            stand_in.contains("export DYLD_INSERT_LIBRARIES='/o'\\''dd/ports.dylib'\n"),
            "{stand_in}"
        );
        assert!(
            stand_in.contains(&format!(
                "exec '{}' --no-sandbox",
                real(&headless).display()
            )),
            "{stand_in}"
        );
        assert!(read(&full).contains("only the headless Chromium"));
        assert!(shown.join("chromium-1/INSTALLATION_COMPLETE").is_file());
        assert!(shown.join("ffmpeg-1").is_symlink());
    }

    #[test]
    fn the_stand_in_adds_no_sandbox_only_when_it_is_missing() {
        let base = tempfile::tempdir().unwrap();
        let (installed, headless, _) = installed_in(base.path());
        std::fs::write(&headless, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        std::fs::set_permissions(&headless, PermissionsExt::from_mode(0o755)).unwrap();
        let shown = base.path().join("shown");
        show(&installed, &shown, Path::new("/usr/lib/libSystem.B.dylib")).unwrap();
        let stand_in = shown.join(headless.strip_prefix(&installed).unwrap());
        let ran = |args: &[&str]| {
            let out = std::process::Command::new(&stand_in)
                .args(args)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap()
        };
        assert_eq!(ran(&["a b", "c"]), "--no-sandbox|a b|c|");
        assert_eq!(ran(&["a", "--no-sandbox"]), "a|--no-sandbox|");
    }
}
