use std::path::PathBuf;

use gpui::App;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    ShowInFolder,
    OpenWithSystem,
}

pub fn daemon_file(absolute: String, way: Way, cx: &mut App) {
    let local = cx
        .background_executor()
        .spawn(async move { local_path(&absolute) });
    cx.spawn(async move |cx| match local.await {
        Ok(path) => cx.update(|cx| open(&path, way, cx)),
        Err(e) => log::warn!("could not reach the file from here: {e}"),
    })
    .detach();
}

pub fn bytes(name: &str, data: &[u8], way: Way, cx: &mut App) {
    match temp_file(name, data) {
        Ok(path) => open(&path, way, cx),
        Err(e) => log::warn!("could not write {name} to open it: {e}"),
    }
}

fn open(path: &std::path::Path, way: Way, cx: &mut App) {
    match way {
        Way::ShowInFolder => cx.reveal_path(path),
        Way::OpenWithSystem => cx.open_with_system(path),
    }
}

pub fn temp_file(name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hash);
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let dir = std::env::temp_dir()
        .join("x100-preview")
        .join(format!("{:016x}", hash.finish()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(base);
    std::fs::write(&path, data)?;
    Ok(path)
}

fn local_path(absolute: &str) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Ok(PathBuf::from(absolute));
    }
    let mut command = std::process::Command::new("wsl.exe");
    command.args(["-e", "wslpath", "-w", absolute]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let out = command
        .output()
        .map_err(|e| format!("wsl.exe did not start: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

const NO_NETWORK: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
     img-src data:; style-src 'unsafe-inline'; font-src data:\">";

pub fn offline_html(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    match lower
        .find("<head")
        .and_then(|at| lower[at..].find('>').map(|end| at + end + 1))
    {
        Some(at) => format!("{}{NO_NETWORK}{}", &html[..at], &html[at..]),
        None => format!("{NO_NETWORK}{html}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_given_a_policy_that_loads_nothing_from_the_network() {
        let page =
            offline_html("<html><HEAD><title>x</title></head><img src=\"https://x\"></html>");
        assert!(page.starts_with("<html><HEAD><meta http-equiv=\"Content-Security-Policy\""));
        assert!(page.contains("default-src 'none'"));
        assert!(offline_html("<p>hi</p>").starts_with("<meta"));
    }
}
