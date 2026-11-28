// On Linux: the linker asks for `libxkbcommon-x11.so`, which only the `-dev` package provides.
// Where just the runtime library is installed (this project's WSL machine), point the linker at a
// symlink of our own instead of changing the system. Wherever the `-dev` package is installed, and
// for any target but Linux, this does nothing.
//
// On Windows: embed `assets/x100.ico` as icon resource 1 in `x100-app.exe` so Windows Explorer,
// the Start Menu, the taskbar and GPUI's `load_icon()` all use the x100 icon.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // A build script runs on the host, so the target is read from Cargo, not from `cfg`.
    #[cfg(unix)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        link_xkbcommon_x11();
    }
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        embed_windows_icon();
    }
}

#[cfg(unix)]
fn link_xkbcommon_x11() {
    use std::path::Path;
    let dir = Path::new("/usr/lib/x86_64-linux-gnu");
    let (dev, runtime) = (
        dir.join("libxkbcommon-x11.so"),
        dir.join("libxkbcommon-x11.so.0"),
    );
    if dev.exists() || !runtime.exists() {
        return;
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let link = Path::new(&out).join("libxkbcommon-x11.so");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&runtime, &link).expect("a symlink in OUT_DIR");
    println!("cargo:rustc-link-search=native={out}");
}

#[cfg(windows)]
fn embed_windows_icon() {
    use std::path::PathBuf;
    use std::process::Command;

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let assets = manifest.join("assets");
    let icon = assets.join("x100.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    if !icon.exists() {
        return;
    }

    let Some(rc) = find_rc_exe() else {
        println!(
            "cargo:warning=rc.exe not found; x100-app.exe will be built without an embedded icon"
        );
        return;
    };

    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    let rc_file = out.join("x100.rc");
    let res_file = out.join("x100.res");
    // GPUI loads icon resource 1 via `LoadImageW(..., PCWSTR(1), IMAGE_ICON, ...)`.
    std::fs::write(&rc_file, "1 ICON \"x100.ico\"\n").expect("write x100.rc");

    let status = Command::new(&rc)
        .arg("/nologo")
        .arg("/I")
        .arg(&assets)
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status()
        .expect("run rc.exe");
    assert!(status.success(), "rc.exe failed with {status}");
    println!("cargo:rustc-link-arg-bin=x100-app={}", res_file.display());
}

#[cfg(windows)]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    use std::process::Command;

    if let Ok(out) = Command::new("where.exe").arg("rc.exe").output()
        && out.status.success()
        && let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next()
    {
        let path = PathBuf::from(first.trim());
        if path.exists() {
            return Some(path);
        }
    }

    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => return None,
    };
    let program_files = std::env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"));
    let bin_root = program_files.join(r"Windows Kits\10\bin");
    let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&bin_root)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let parts: Vec<u32> = name
                .split('.')
                .map(|p| p.parse().ok())
                .collect::<Option<_>>()?;
            let candidate = e.path().join(arch).join("rc.exe");
            candidate.exists().then_some((parts, candidate))
        })
        .collect();
    versions.sort_by(|a, b| a.0.cmp(&b.0));
    versions.pop().map(|(_, p)| p)
}
