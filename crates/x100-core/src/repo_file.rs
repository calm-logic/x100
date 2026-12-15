use serde::{Deserialize, Serialize};

use crate::sandbox::CREDENTIAL_PATHS;

pub const CREDENTIAL_REFUSAL: &str = "x100 does not show credential files";

pub const TEXT_PAGE: u64 = 2 * 1024 * 1024;
pub const IMAGE_CAP: u64 = 25 * 1024 * 1024;
pub const PDF_CAP: u64 = 50 * 1024 * 1024;
pub const VIDEO_CAP: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Text,
    Markdown,
    Csv,
    Tsv,
    Html,
    Image,
    Pdf,
    Video,
    Other,
}

impl FileKind {
    pub fn cap(self) -> u64 {
        match self {
            FileKind::Text
            | FileKind::Markdown
            | FileKind::Csv
            | FileKind::Tsv
            | FileKind::Html => TEXT_PAGE,
            FileKind::Image => IMAGE_CAP,
            FileKind::Pdf => PDF_CAP,
            FileKind::Video => VIDEO_CAP,
            FileKind::Other => 0,
        }
    }

    pub fn paged(self) -> bool {
        self.cap() == TEXT_PAGE
    }

    pub fn is_media(self) -> bool {
        matches!(self, FileKind::Image | FileKind::Pdf | FileKind::Video)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sniffed {
    pub kind: FileKind,
    pub media_type: &'static str,
}

const MAGIC: [(&[u8], &str); 6] = [
    (b"\x89PNG\r\n\x1a\n", "image/png"),
    (b"\xff\xd8\xff", "image/jpeg"),
    (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"),
    (b"BM", "image/bmp"),
    (b"%PDF-", "application/pdf"),
];

const BY_EXTENSION: [(&str, FileKind, &str); 9] = [
    ("md", FileKind::Markdown, "text/markdown"),
    ("markdown", FileKind::Markdown, "text/markdown"),
    ("csv", FileKind::Csv, "text/csv"),
    ("tsv", FileKind::Tsv, "text/tab-separated-values"),
    ("html", FileKind::Html, "text/html"),
    ("htm", FileKind::Html, "text/html"),
    ("svg", FileKind::Image, "image/svg+xml"),
    ("pdf", FileKind::Pdf, "application/pdf"),
    ("webp", FileKind::Image, "image/webp"),
];

pub fn sniff(name: &str, head: &[u8]) -> Sniffed {
    if let Some((_, media_type)) = MAGIC.iter().find(|(m, _)| head.starts_with(m)) {
        let kind = if *media_type == "application/pdf" {
            FileKind::Pdf
        } else {
            FileKind::Image
        };
        return Sniffed { kind, media_type };
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Sniffed {
            kind: FileKind::Image,
            media_type: "image/webp",
        };
    }
    let extension = extension(name);
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        return Sniffed {
            kind: FileKind::Video,
            media_type: if extension == "mov" {
                "video/quicktime"
            } else {
                "video/mp4"
            },
        };
    }
    if head.starts_with(b"\x1a\x45\xdf\xa3") {
        return Sniffed {
            kind: FileKind::Video,
            media_type: if extension == "mkv" {
                "video/x-matroska"
            } else {
                "video/webm"
            },
        };
    }
    if extension == "ogv" && head.starts_with(b"OggS") {
        return Sniffed {
            kind: FileKind::Video,
            media_type: "video/ogg",
        };
    }
    let text = looks_like_text(head);
    if let Some((_, kind, media_type)) = BY_EXTENSION
        .iter()
        .find(|(e, _, _)| *e == extension)
        .filter(|(_, kind, _)| text || matches!(kind, FileKind::Pdf | FileKind::Image))
        .filter(|(_, kind, _)| *kind != FileKind::Image || svg(head))
    {
        return Sniffed {
            kind: *kind,
            media_type,
        };
    }
    if text && svg(head) {
        return Sniffed {
            kind: FileKind::Image,
            media_type: "image/svg+xml",
        };
    }
    if text {
        return Sniffed {
            kind: FileKind::Text,
            media_type: "text/plain",
        };
    }
    Sniffed {
        kind: FileKind::Other,
        media_type: "application/octet-stream",
    }
}

pub fn named_image(name: &str) -> bool {
    ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"].contains(&extension(name).as_str())
}

pub fn named_video(name: &str) -> bool {
    ["mp4", "m4v", "mov", "webm", "mkv", "ogv"].contains(&extension(name).as_str())
}

pub fn named_media(name: &str) -> bool {
    named_image(name) || named_video(name) || extension(name) == "pdf"
}

fn extension(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    base.rsplit_once('.')
        .filter(|(stem, _)| !stem.is_empty())
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn svg(head: &[u8]) -> bool {
    let start = &head[..head.len().min(1024)];
    String::from_utf8_lossy(start).contains("<svg")
}

fn looks_like_text(head: &[u8]) -> bool {
    let sample = &head[..head.len().min(8192)];
    if sample.contains(&0) {
        return false;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && e.valid_up_to() + 4 > sample.len(),
    }
}

pub fn credential_file(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let lower_parts: Vec<String> = parts.iter().map(|p| p.to_ascii_lowercase()).collect();
    if lower_parts.iter().any(|p| p == ".git") {
        return Some(".git".into());
    }
    if let Some(found) = CREDENTIAL_PATHS.iter().find(|c| {
        let wanted: Vec<String> = c.split('/').map(str::to_ascii_lowercase).collect();
        lower_parts
            .windows(wanted.len())
            .any(|w| w == wanted.as_slice())
    }) {
        return Some((*found).to_owned());
    }
    let name = *parts.last()?;
    let lower = name.to_ascii_lowercase();
    let key_extension = ["pem", "key", "p12", "pfx", "jks", "keystore"]
        .iter()
        .any(|e| extension(&lower) == *e);
    let secret_name = lower == ".env"
        || lower.starts_with(".env.")
        || lower == ".envrc"
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_dsa")
        || lower.starts_with("id_ecdsa")
        || lower.starts_with("id_ed25519")
        || lower == "credentials"
        || lower == "credentials.json"
        || lower == ".credentials.json"
        || lower == "credentials.toml";
    let public_key = lower.ends_with(".pub");
    ((key_extension || secret_name) && !public_key).then(|| name.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathRefused {
    Empty,
    Up,
    Outside,
    Credentials(String),
}

impl PathRefused {
    pub fn why(&self, path: &str) -> String {
        match self {
            PathRefused::Empty => "a path is needed".into(),
            PathRefused::Up => format!("{path} climbs out with `..`, which is not read"),
            PathRefused::Outside => {
                format!("{path} is outside the project's repository and its worktrees")
            }
            PathRefused::Credentials(what) => {
                format!("{CREDENTIAL_REFUSAL}: {path} is or sits in {what}")
            }
        }
    }
}

pub fn relative(path: &str) -> Result<String, PathRefused> {
    if path.contains('\0') {
        return Err(PathRefused::Outside);
    }
    let parts: Vec<&str> = path
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.contains(&"..") {
        return Err(PathRefused::Up);
    }
    if parts.is_empty() {
        return Err(PathRefused::Empty);
    }
    let joined = parts.join("/");
    if let Some(what) = credential_file(&joined) {
        return Err(PathRefused::Credentials(what));
    }
    Ok(joined)
}

pub fn follow(link: &str, target: &str) -> Result<String, PathRefused> {
    if target.starts_with('/') {
        return Err(PathRefused::Outside);
    }
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or(PathRefused::Outside)?;
            }
            name => parts.push(name),
        }
    }
    relative(&parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_comes_from_the_bytes_first_and_the_name_second() {
        let kind = |name: &str, head: &[u8]| sniff(name, head).kind;
        assert_eq!(kind("shot.bin", b"\x89PNG\r\n\x1a\n...."), FileKind::Image);
        assert_eq!(kind("a.txt", b"%PDF-1.7\n"), FileKind::Pdf);
        assert_eq!(kind("notes.md", b"# Hi"), FileKind::Markdown);
        assert_eq!(kind("rows.CSV", b"a,b\n1,2\n"), FileKind::Csv);
        assert_eq!(kind("rows.tsv", b"a\tb\n"), FileKind::Tsv);
        assert_eq!(kind("page.html", b"<!doctype html>"), FileKind::Html);
        assert_eq!(kind("logo.svg", b"<svg xmlns='x'/>"), FileKind::Image);
        assert_eq!(kind("main.rs", b"fn main() {}\n"), FileKind::Text);
        assert_eq!(kind("Makefile", b"all:\n"), FileKind::Text);
        assert_eq!(kind("blob.md", b"\x00\x01\x02\xff"), FileKind::Other);
        assert_eq!(kind("data.bin", b"\x00\x01\x02\xff"), FileKind::Other);
        assert_eq!(
            sniff("a.webp", b"RIFF\0\0\0\0WEBPVP8 ").media_type,
            "image/webp"
        );
        assert_eq!(FileKind::Other.cap(), 0);
        assert!(FileKind::Csv.paged() && !FileKind::Pdf.paged());
        assert!(named_image("docs/Shot.PNG") && named_image("a/logo.svg"));
        assert!(!named_image("main.rs") && !named_image(".png"));
        assert_eq!(
            sniff("clip.mp4", b"\0\0\0\x18ftypisom").kind,
            FileKind::Video
        );
        assert_eq!(
            sniff("clip.mov", b"\0\0\0\x14ftypqt  ").media_type,
            "video/quicktime"
        );
        assert_eq!(
            sniff("clip.webm", b"\x1a\x45\xdf\xa3\x9f").media_type,
            "video/webm"
        );
        assert_eq!(sniff("clip.ogv", b"OggS\0\x02").media_type, "video/ogg");
        assert!(named_video("demo.MP4") && named_media("demo.webm") && named_media("manual.pdf"));
        assert!(!named_media("src/main.rs"));
    }

    #[test]
    fn a_text_cut_inside_a_character_is_still_text() {
        let head = "caf\u{e9}".as_bytes();
        assert_eq!(sniff("x", &head[..head.len() - 1]).kind, FileKind::Text);
    }

    #[test]
    fn env_files_keys_and_every_credential_location_are_refused_and_their_neighbours_are_not() {
        for path in [
            ".env",
            "web/.env.production",
            ".envrc",
            "deploy/id_ed25519",
            "certs/server.pem",
            "certs/tls.KEY",
            ".git/config",
            ".GIT/config",
            "home/.ssh/config",
            "home/.SSH/config",
            ".aws/credentials",
            ".AWS/config",
            "ops/.docker/config.json",
            "ops/.DOCKER/config.json",
            ".cargo/credentials.toml",
            "secrets/credentials.json",
        ] {
            assert!(
                matches!(relative(path), Err(PathRefused::Credentials(_))),
                "{path}"
            );
        }
        for c in CREDENTIAL_PATHS {
            assert!(credential_file(c).is_some(), "{c}");
        }
        for path in [
            "src/env.rs",
            "deploy/id_ed25519.pub",
            "docs/keys.md",
            ".envoy/config.yaml",
            "docker/config.json",
        ] {
            assert_eq!(relative(path).as_deref(), Ok(path), "{path}");
        }
    }

    #[test]
    fn a_link_is_followed_inside_the_tree_and_refused_out_of_it_or_onto_credentials() {
        assert_eq!(
            follow("docs/readme", "../README.md").as_deref(),
            Ok("README.md")
        );
        assert_eq!(follow("a/b/link", "c.txt").as_deref(), Ok("a/b/c.txt"));
        assert_eq!(follow("link", "../secret"), Err(PathRefused::Outside));
        assert_eq!(follow("link", "/etc/passwd"), Err(PathRefused::Outside));
        assert!(matches!(
            follow("notes.txt", ".env"),
            Err(PathRefused::Credentials(_))
        ));
    }

    #[test]
    fn a_path_is_made_plain_and_one_that_climbs_is_refused() {
        assert_eq!(relative("./src//main.rs").as_deref(), Ok("src/main.rs"));
        assert_eq!(relative("src/../../etc/passwd"), Err(PathRefused::Up));
        assert_eq!(relative("../x"), Err(PathRefused::Up));
        assert_eq!(relative("./"), Err(PathRefused::Empty));
        assert!(
            PathRefused::Credentials(".env".into())
                .why(".env")
                .starts_with(CREDENTIAL_REFUSAL)
        );
    }
}
