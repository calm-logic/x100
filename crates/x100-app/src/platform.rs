use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui::{
    App, Bounds, Global, PathPromptOptions, Pixels, Task, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions,
};

static BEGAN: OnceLock<Instant> = OnceLock::new();

pub fn began() {
    BEGAN.get_or_init(Instant::now);
}

pub fn startup(step: &str) {
    if let Some(began) = BEGAN.get() {
        let ms = began.elapsed().as_secs_f64() * 1000.0;
        log::info!(target: "x100::startup", "{step} at {ms:.1} ms");
    }
}

pub fn splash_options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        kind: WindowKind::PopUp,
        focus: false,
        show: !cfg!(windows),
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("x100".into()),
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        ..Default::default()
    }
}

pub fn show_frameless(window: &mut Window) {
    #[cfg(windows)]
    {
        use winsafe::DwmAttr;
        use winsafe::co::{DWMNCRENDERINGPOLICY, DWMWCP};
        if let Some(hwnd) = hwnd(window) {
            for attribute in [
                DwmAttr::NcRenderingPolicy(DWMNCRENDERINGPOLICY::DISABLED),
                DwmAttr::TransitionsForceDisabled(true),
                DwmAttr::WindowCornerPreference(DWMWCP::DONOTROUND),
            ] {
                if let Err(e) = hwnd.DwmSetWindowAttribute(attribute) {
                    log::warn!("could not take the frame off the opening's window: {e}");
                }
            }
        }
        window.activate_window();
    }
    #[cfg(not(windows))]
    let _ = window;
}

pub fn window_transitions(window: &Window, on: bool) {
    #[cfg(windows)]
    if let Some(hwnd) = hwnd(window)
        && let Err(e) = hwnd.DwmSetWindowAttribute(winsafe::DwmAttr::TransitionsForceDisabled(!on))
    {
        log::warn!("could not set the window's transitions: {e}");
    }
    #[cfg(not(windows))]
    let _ = (window, on);
}

pub type ScreenRect = (i32, i32, i32, i32);

pub fn inside_on_screen(window: &Window) -> Option<ScreenRect> {
    #[cfg(windows)]
    {
        let hwnd = hwnd(window)?;
        let rc = hwnd.ClientToScreenRc(hwnd.GetClientRect().ok()?).ok()?;
        Some((rc.left, rc.top, rc.right, rc.bottom))
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        None
    }
}

pub fn fit_inside(window: &Window, to: ScreenRect) {
    #[cfg(windows)]
    if let Some(hwnd) = hwnd(window) {
        let (Ok(outer), Ok(inner)) = (
            hwnd.GetWindowRect(),
            hwnd.GetClientRect()
                .and_then(|rc| hwnd.ClientToScreenRc(rc)),
        ) else {
            return;
        };
        let (left, top, right, bottom) = to;
        let at = winsafe::POINT {
            x: left - (inner.left - outer.left),
            y: top - (inner.top - outer.top),
        };
        let size = winsafe::SIZE {
            cx: (right - left) + (outer.right - outer.left) - (inner.right - inner.left),
            cy: (bottom - top) + (outer.bottom - outer.top) - (inner.bottom - inner.top),
        };
        let flags = winsafe::co::SWP::NOZORDER | winsafe::co::SWP::NOACTIVATE;
        if let Err(e) = hwnd.SetWindowPos(winsafe::HwndPlace::None, at, size, flags) {
            log::warn!("could not lay the opening over the window: {e}");
        }
    }
    #[cfg(not(windows))]
    let _ = (window, to);
}

#[cfg(windows)]
fn hwnd(window: &Window) -> Option<winsafe::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw() else {
        return None;
    };
    let mut found = None;
    let _ = winsafe::EnumThreadWindows(winsafe::GetCurrentThreadId(), |hwnd: winsafe::HWND| {
        if hwnd.ptr() as isize == raw.hwnd.get() {
            found = Some(hwnd);
            false
        } else {
            true
        }
    });
    found
}

pub fn under_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some()
        || std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .is_ok_and(|r| r.to_ascii_lowercase().contains("microsoft"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDialog {
    System,
    Windows { powershell: PathBuf },
}

impl Global for FileDialog {}

impl FileDialog {
    pub fn here() -> Self {
        if under_wsl() {
            Self::Windows {
                powershell: "powershell.exe".into(),
            }
        } else {
            Self::System
        }
    }
}

pub fn choose_files(cx: &mut App) -> Task<Result<Option<Vec<PathBuf>>, String>> {
    prompt_files(cx, "Attach", false)
}

pub fn choose_files_with(
    cx: &mut App,
    prompt: &'static str,
) -> Task<Result<Option<Vec<PathBuf>>, String>> {
    prompt_files(cx, prompt, true)
}

fn prompt_files(
    cx: &mut App,
    prompt: &'static str,
    for_daemon: bool,
) -> Task<Result<Option<Vec<PathBuf>>, String>> {
    match cx.try_global::<FileDialog>().cloned() {
        None | Some(FileDialog::System) => {
            let chosen = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some(prompt.into()),
            });
            cx.spawn(async move |_| match chosen.await {
                Ok(Ok(Some(paths))) => Ok(Some(if for_daemon {
                    paths.into_iter().map(daemon_path).collect()
                } else {
                    paths
                })),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("the file dialog gave no answer".into()),
            })
        }
        Some(FileDialog::Windows { powershell }) => cx
            .background_executor()
            .spawn(async move { windows_dialog(&powershell, windows_files_script(prompt)) }),
    }
}

pub fn choose_folder(cx: &mut App, prompt: &'static str) -> Task<Result<Option<PathBuf>, String>> {
    match cx.try_global::<FileDialog>().cloned() {
        None | Some(FileDialog::System) => {
            let chosen = cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(prompt.into()),
            });
            cx.spawn(async move |_| match chosen.await {
                Ok(Ok(Some(paths))) => Ok(paths.into_iter().next().map(daemon_path)),
                Ok(Ok(None)) => Ok(None),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("the folder dialog gave no answer".into()),
            })
        }
        Some(FileDialog::Windows { powershell }) => cx.background_executor().spawn(async move {
            Ok(windows_dialog(&powershell, windows_folder_script(prompt))?
                .and_then(|paths| paths.into_iter().next()))
        }),
    }
}

pub fn daemon_path(path: PathBuf) -> PathBuf {
    path_for_daemon(path, cfg!(windows))
}

fn path_for_daemon(path: PathBuf, on_windows: bool) -> PathBuf {
    if on_windows {
        PathBuf::from(wsl_path(&path.to_string_lossy()))
    } else {
        path
    }
}

pub fn relative_to(root: &Path, chosen: &Path) -> Result<PathBuf, String> {
    if let Ok(rel) = chosen.strip_prefix(root) {
        return Ok(rel.to_path_buf());
    }
    if let (Ok(root_canon), Ok(chosen_canon)) = (root.canonicalize(), chosen.canonicalize())
        && let Ok(rel) = chosen_canon.strip_prefix(&root_canon)
    {
        return Ok(rel.to_path_buf());
    }
    Err("Choose a folder inside the project's code directory.".into())
}

fn windows_files_script(title: &str) -> String {
    let title = title.replace('\'', "''");
    format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
         Add-Type -AssemblyName System.Windows.Forms; \
         $owner = New-Object Windows.Forms.Form -Property @{{ TopMost = $true }}; \
         $dialog = New-Object Windows.Forms.OpenFileDialog -Property @{{ Multiselect = $true; Title = '{title}' }}; \
         if ($dialog.ShowDialog($owner) -eq 'OK') {{ $dialog.FileNames }}"
    )
}

fn windows_folder_script(title: &str) -> String {
    let title = title.replace('\'', "''");
    format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; \
         Add-Type -AssemblyName System.Windows.Forms; \
         $owner = New-Object Windows.Forms.Form -Property @{{ TopMost = $true }}; \
         $dialog = New-Object Windows.Forms.FolderBrowserDialog -Property @{{ Description = '{title}'; UseDescriptionForTitle = $true }}; \
         if ($dialog.ShowDialog($owner) -eq 'OK') {{ $dialog.SelectedPath }}"
    )
}

fn windows_dialog(powershell: &Path, script: String) -> Result<Option<Vec<PathBuf>>, String> {
    let out = std::process::Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command"])
        .arg(script)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not start {}: {e}", powershell.display()))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        return Err(format!("{} failed: {}", powershell.display(), said.trim()));
    }
    Ok(chosen_in_windows(&String::from_utf8_lossy(&out.stdout)))
}

fn chosen_in_windows(printed: &str) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = printed
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.is_empty())
        .map(|line| PathBuf::from(wsl_path(line)))
        .collect();
    (!paths.is_empty()).then_some(paths)
}

pub fn expand_home(path: &str) -> String {
    match (path.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            format!("{}{rest}", home.display())
        }
        _ => path.to_owned(),
    }
}

fn wsl_path(typed: &str) -> String {
    let slashed = typed.replace('\\', "/");
    let in_distro = ["//wsl$/", "//wsl.localhost/"]
        .iter()
        .find_map(|share| slashed.strip_prefix(share));
    if let Some(rest) = in_distro {
        let path = rest.find('/').map_or("", |i| &rest[i..]);
        return if path.is_empty() {
            "/".into()
        } else {
            path.into()
        };
    }
    let mut chars = slashed.chars();
    match (chars.next(), chars.next(), chars.as_str()) {
        (Some(drive), Some(':'), rest)
            if drive.is_ascii_alphabetic() && (rest.is_empty() || rest.starts_with('/')) =>
        {
            format!("/mnt/{}{rest}", drive.to_ascii_lowercase())
        }
        _ => typed.to_owned(),
    }
}

pub fn reduces_motion() -> bool {
    if let Ok(v) = std::env::var("X100_REDUCE_MOTION") {
        return v == "1";
    }
    let said = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
    };
    if cfg!(target_os = "macos") {
        said(
            "defaults",
            &["read", "com.apple.universalaccess", "reduceMotion"],
        )
        .is_some_and(|v| v == "1")
    } else if cfg!(windows) {
        let key = r"HKCU\Control Panel\Desktop\WindowMetrics";
        said("reg", &["query", key, "/v", "MinAnimate"]).is_some_and(|v| v.ends_with(" 0"))
    } else {
        said(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "enable-animations"],
        )
        .is_some_and(|v| v == "false")
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);

pub fn started() {
    STARTED.store(true, Ordering::SeqCst);
}

pub fn run(start: impl FnOnce(&mut App) + 'static) -> Result<(), String> {
    use std::panic;
    use std::sync::{Arc, Mutex};

    let message = Arc::new(Mutex::new(None::<String>));
    let previous: Arc<dyn Fn(&panic::PanicHookInfo<'_>) + Send + Sync> =
        Arc::from(panic::take_hook());
    panic::set_hook({
        let message = Arc::clone(&message);
        let previous = Arc::clone(&previous);
        Box::new(move |info| {
            if STARTED.load(Ordering::SeqCst) {
                return previous(info);
            }
            let payload = info.payload();
            let text = payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()));
            *message.lock().unwrap_or_else(|e| e.into_inner()) = text;
        })
    });
    let ran = panic::catch_unwind(panic::AssertUnwindSafe(|| {
        application().map(|app| app.run(start))
    }));
    match ran {
        Ok(result) => result,
        Err(payload) if STARTED.load(Ordering::SeqCst) => panic::resume_unwind(payload),
        Err(_) => {
            let text = message.lock().unwrap_or_else(|e| e.into_inner()).take();
            Err(format!(
                "could not connect to the display: {}",
                text.unwrap_or_else(|| "no reason given".into())
            ))
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn display_named() -> Result<(), String> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn application() -> Result<gpui::Application, String> {
    Ok(gpui_platform::application())
}

#[cfg(target_os = "linux")]
fn modes() -> gpui::WindowingModes {
    use gpui::WindowingModes;
    match std::env::var("X100_WINDOWING").as_deref() {
        Ok("x11") => WindowingModes::X11,
        Ok("wayland") => WindowingModes::WAYLAND,
        _ if under_wsl() => WindowingModes::X11,
        _ => WindowingModes::X11 | WindowingModes::WAYLAND,
    }
}

#[cfg(target_os = "linux")]
pub fn display_named() -> Result<(), String> {
    use gpui::WindowingModes;
    let modes = modes();
    let named = |var: &str| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    if (modes.contains(WindowingModes::X11) && named("DISPLAY"))
        || (modes.contains(WindowingModes::WAYLAND) && named("WAYLAND_DISPLAY"))
    {
        Ok(())
    } else if modes == WindowingModes::X11 {
        Err("no display: DISPLAY is not set".into())
    } else {
        Err("no display: neither DISPLAY nor WAYLAND_DISPLAY is set".into())
    }
}

#[cfg(target_os = "linux")]
fn application() -> Result<gpui::Application, String> {
    display_named()?;
    Ok(gpui_platform::linux(modes()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{chosen_in_windows, path_for_daemon, wsl_path};

    #[test]
    fn the_windows_dialogs_files_are_read_at_their_wsl_paths_in_its_order() {
        let printed = "C:\\Users\\Ada Lovelace\\My Pictures\\sketch 2.png\r\n\
            \\\\wsl.localhost\\Ubuntu\\home\\ada\\fernleaf\\notes.md\r\n\
            \\\\wsl$\\Ubuntu\\tmp\\a b\\c.txt\r\n";
        assert_eq!(
            chosen_in_windows(printed),
            Some(
                [
                    "/mnt/c/Users/Ada Lovelace/My Pictures/sketch 2.png",
                    "/home/ada/fernleaf/notes.md",
                    "/tmp/a b/c.txt",
                ]
                .map(PathBuf::from)
                .to_vec()
            )
        );
    }

    #[test]
    fn a_cancelled_windows_dialog_chose_nothing() {
        assert_eq!(chosen_in_windows(""), None);
        assert_eq!(chosen_in_windows("\r\n"), None);
    }

    #[test]
    fn a_path_found_on_windows_is_named_to_the_daemon_by_its_wsl_path_and_left_alone_elsewhere() {
        let found = |p: &str, windows| path_for_daemon(PathBuf::from(p), windows);
        assert_eq!(
            found(r"C:\Users\Ada\code", true),
            PathBuf::from("/mnt/c/Users/Ada/code")
        );
        assert_eq!(
            found(r"\\wsl.localhost\Ubuntu\home\ada", true),
            PathBuf::from("/home/ada")
        );
        assert_eq!(found("/home/ada", true), PathBuf::from("/home/ada"));
        assert_eq!(
            found(r"C:\Users\Ada", false),
            PathBuf::from(r"C:\Users\Ada")
        );
        assert_eq!(found("/home/ada", false), PathBuf::from("/home/ada"));
    }

    #[test]
    fn a_windows_path_becomes_the_path_wsl_knows_it_by() {
        let cases = [
            (r"\\wsl$\Ubuntu\home\ada\fernleaf", "/home/ada/fernleaf"),
            (r"\\wsl.localhost\Ubuntu\home\ada", "/home/ada"),
            (r"\\wsl.localhost\Ubuntu", "/"),
            (r"C:\Users\Ada\code", "/mnt/c/Users/Ada/code"),
            (r"C:\Users\Ada\My Code\a b", "/mnt/c/Users/Ada/My Code/a b"),
            (
                r"\\wsl.localhost\Ubuntu\home\ada\my notes.md",
                "/home/ada/my notes.md",
            ),
            ("d:/work", "/mnt/d/work"),
            ("C:", "/mnt/c"),
            ("/home/ada/fernleaf", "/home/ada/fernleaf"),
            ("~/fernleaf", "~/fernleaf"),
            ("C:relative", "C:relative"),
        ];
        for (typed, wsl) in cases {
            assert_eq!(wsl_path(typed), wsl, "{typed}");
        }
    }
}
