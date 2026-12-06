use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::id::{ActionId, MessageId};
use crate::sandbox::shows_credentials;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    ReadWrite,
}

impl Access {
    pub fn words(self) -> &'static str {
        match self {
            Access::Read => "read-only",
            Access::ReadWrite => "read-write",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    File,
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Grant {
    pub path: PathBuf,
    pub kind: PathKind,
    pub access: Access,
    pub given: Given,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Given {
    Mention {
        message: MessageId,
        #[serde(default)]
        written: Option<String>,
    },
    Request {
        action: ActionId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Found {
    pub path: PathBuf,
    pub kind: PathKind,
    pub bytes: u64,
    pub files: u64,
    pub counted_all: bool,
    pub repository: bool,
}

impl Found {
    pub fn words(&self) -> String {
        let path = self.path.display();
        let size = match self.bytes {
            b if b < 1 << 10 => format!("{b} bytes"),
            b if b < 1 << 20 => format!("{} KB", b >> 10),
            b => crate::capacity::ByteCount(b).to_string(),
        };
        let repository = if self.repository {
            ", a git repository"
        } else {
            ""
        };
        match self.kind {
            PathKind::File => format!("{path} (a file of {size}{repository})"),
            PathKind::Folder => {
                let more = if self.counted_all { "" } else { " or more" };
                format!(
                    "{path} (a folder of {} file(s){more}, {size}{more}{repository})",
                    self.files
                )
            }
        }
    }
}

pub const COUNTED: u64 = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub written: String,
    pub path: String,
    pub longer: Vec<String>,
}

pub fn mentions(body: &str) -> Vec<Mention> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = body[from..].find('@').map(|i| from + i) {
        from = at + 1;
        let starts = body[..at]
            .chars()
            .last()
            .is_none_or(|c| c.is_whitespace() || "([{".contains(c));
        if !starts {
            continue;
        }
        let after = &body[at + 1..];
        let (path, len, longer) = match after.strip_prefix('"') {
            Some(quoted) => match quoted.find('"') {
                Some(end) => (&quoted[..end], end + 2, Vec::new()),
                None => continue,
            },
            None => {
                let token = token(after);
                (token, token.len(), longer(after, token))
            }
        };
        if !names_a_path(path) {
            continue;
        }
        out.push(Mention {
            written: format!("@{}", &after[..len]),
            path: path.to_owned(),
            longer,
        });
        from += len;
    }
    out
}

fn longer(after: &str, path: &str) -> Vec<String> {
    let line = after.split('\n').next().unwrap_or_default();
    let mut end = line.find(char::is_whitespace).unwrap_or(line.len());
    let mut out: Vec<String> = Vec::new();
    loop {
        let rest = line[end..].trim_start();
        if rest.is_empty() || rest.starts_with('@') {
            return out;
        }
        end = line.len() - rest.len() + rest.find(char::is_whitespace).unwrap_or(rest.len());
        let reading = ends(&line[..end]);
        if reading != path && !out.iter().any(|r| r == reading) {
            out.push(reading.to_owned());
        }
    }
}

pub fn mention(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    [format!("@{text}"), format!("@\"{text}\"")]
        .into_iter()
        .find(|written| {
            matches!(mentions(written).as_slice(), [m] if m.path == text && m.written == *written)
        })
}

pub fn spotted(body: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in body.split_whitespace() {
        if word.starts_with('@') {
            continue;
        }
        let word = word.trim_start_matches(['(', '[', '{', '"', '\'', '`', '<']);
        let path = token(word);
        if names_a_path(path) && path != "/" && !out.iter().any(|p| p == path) {
            out.push(path.to_owned());
        }
    }
    out
}

fn token(s: &str) -> &str {
    ends(&s[..s.find(char::is_whitespace).unwrap_or(s.len())])
}

fn ends(s: &str) -> &str {
    s.trim_end_matches([
        '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '`', '>',
    ])
}

fn names_a_path(p: &str) -> bool {
    p == "~" || p.starts_with("~/") || (p.starts_with('/') && !p.starts_with("//"))
}

pub fn expand(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

pub fn refusal(path: &Path, home: &Path, private: &[(PathBuf, &str)]) -> Option<String> {
    if let Some(found) = shows_credentials(path, home) {
        return Some(if path.starts_with(&found) {
            format!(
                "{} is where credentials are kept ({}), which no agent is ever shown",
                path.display(),
                found.display()
            )
        } else {
            format!(
                "{} holds {}, where credentials are kept, so it cannot be granted: name a folder \
                 inside it that holds none",
                path.display(),
                found.display()
            )
        });
    }
    for (p, what) in private {
        if path.starts_with(p) {
            return Some(format!(
                "{} is inside {what} ({}), which no sandbox may see",
                path.display(),
                p.display()
            ));
        }
        if p.starts_with(path) {
            return Some(format!(
                "{} holds {what} ({}), which no sandbox may see, so it cannot be granted: name a \
                 folder inside it that does not hold it",
                path.display(),
                p.display()
            ));
        }
    }
    None
}

pub fn covers(grant: &Grant, path: &Path, wants: Access) -> bool {
    path.starts_with(&grant.path) && grant.access >= wants
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(body: &str) -> Vec<String> {
        mentions(body).into_iter().map(|m| m.path).collect()
    }

    #[test]
    fn a_mention_is_a_path_after_an_at_sign_and_nothing_else_is() {
        assert_eq!(
            paths("see @/home/b/foo.png and @~/notes, @~ and @\"/home/b/a b/c.txt\"."),
            ["/home/b/foo.png", "~/notes", "~", "/home/b/a b/c.txt"]
        );
        assert_eq!(
            mentions("look at (@/srv/data) now")[0].written,
            "@/srv/data"
        );
        assert_eq!(
            mentions("@\"/a b\" x")[0].written,
            "@\"/a b\"",
            "the quotes are part of what was written"
        );
        assert!(paths("mail b@example.com, ask @chief, @foo.png, @./x").is_empty());
        assert!(paths("an unclosed @\"/a b").is_empty());
    }

    #[test]
    fn a_mention_without_quotes_ends_at_a_space_and_says_what_longer_path_it_could_be() {
        let m = mentions("copy @/out/my dir/x.txt. Then @/srv/b\n@/srv/c d\ne");
        assert_eq!(m[0].path, "/out/my");
        assert_eq!(
            m[0].longer,
            ["/out/my dir/x.txt", "/out/my dir/x.txt. Then"],
            "to each word's end, before the next @"
        );
        assert!(m[1].longer.is_empty(), "nothing after it on its line");
        assert_eq!(m[2].longer, ["/srv/c d"], "the line ends it");
        assert!(
            mentions("copy @\"/out/my dir/x.txt\" now")[0]
                .longer
                .is_empty(),
            "quotes say where it ends"
        );
    }

    #[test]
    fn a_path_is_written_so_that_it_reads_back_as_itself() {
        for (path, written) in [
            ("/a/b.png", "@/a/b.png"),
            ("/out/my dir", "@\"/out/my dir\""),
            ("/out/my dir/x.txt", "@\"/out/my dir/x.txt\""),
            ("/a/b.", "@\"/a/b.\""),
            ("/a/(b)", "@\"/a/(b)\""),
            ("/a/b\"c", "@/a/b\"c"),
        ] {
            assert_eq!(mention(Path::new(path)).as_deref(), Some(written));
            let read = mentions(&format!("see {written} now"));
            assert_eq!(read.len(), 1, "{written}");
            assert_eq!(read[0].path, path, "{written}");
        }
        assert_eq!(
            mention(Path::new("/a \"b")),
            None,
            "neither form names a path that needs quotes and holds one"
        );
    }

    #[test]
    fn a_plain_path_is_spotted_once_and_a_mention_is_not() {
        assert_eq!(
            spotted(
                "in this project (/home/projects/foobar), use `~/data/x.csv`. Not @/home/b/y, \
                 not https://x.org/a, not /, and /home/projects/foobar again"
            ),
            ["/home/projects/foobar", "~/data/x.csv"]
        );
    }

    #[test]
    fn a_tilde_is_the_builders_home() {
        let home = Path::new("/home/b");
        assert_eq!(expand("~", home), PathBuf::from("/home/b"));
        assert_eq!(expand("~/x/y", home), PathBuf::from("/home/b/x/y"));
        assert_eq!(expand("/srv/x", home), PathBuf::from("/srv/x"));
        assert_eq!(expand("~other/x", home), PathBuf::from("~other/x"));
    }

    #[test]
    fn a_credential_location_a_folder_that_holds_one_and_x100s_data_are_never_granted() {
        let home = Path::new("/home/b");
        let data = PathBuf::from("/home/b/.x1");
        let private = [(data.clone(), "x100's own data")];
        let refused = |p: &str| refusal(Path::new(p), home, &private).unwrap();
        assert!(refused("/home/b/.ssh").contains("is where credentials are kept (/home/b/.ssh)"));
        assert!(refused("/home/b/.aws/config").contains("(/home/b/.aws)"));
        let held = refused("/home/b");
        assert!(
            held.contains("/home/b holds /home/b/.cargo/credentials"),
            "{held}"
        );
        assert!(held.contains("name a folder inside it"), "{held}");
        assert!(refused("/home/b/.cargo").contains("holds /home/b/.cargo/credentials"));
        assert!(refused("/home/b/.x1/projects").contains("inside x100's own data"));
        assert!(refusal(Path::new("/home/b/.cargo/bin"), home, &private).is_none());
        assert!(refusal(Path::new("/home/b/projects/foo"), home, &private).is_none());
        assert!(refusal(Path::new("/srv/photos/a.png"), home, &private).is_none());
    }

    const EVERY_CREDENTIAL: &[&str] = &[
        ".cargo/credentials",
        ".cargo/credentials.toml",
        ".git-credentials",
        ".config/git/credentials",
        ".config/gh",
        ".ssh",
        ".gnupg",
        ".netrc",
        ".npmrc",
        ".pypirc",
        ".aws",
        ".docker/config.json",
        ".kube",
        ".claude",
        ".claude.json",
        ".codex",
        ".local/share/x100",
    ];

    #[test]
    fn every_credential_location_is_refused_itself_inside_it_and_from_a_folder_that_holds_it() {
        let home = Path::new("/home/b");
        for entry in EVERY_CREDENTIAL {
            let at = home.join(entry);
            for named in [at.clone(), at.join("inside")] {
                let why = refusal(&named, home, &[]).unwrap_or_else(|| panic!("{entry}"));
                assert!(
                    why.contains(&format!("is where credentials are kept ({})", at.display())),
                    "{}: {why}",
                    named.display()
                );
            }
            let holder = at.parent().unwrap();
            let why = refusal(holder, home, &[]).unwrap_or_else(|| panic!("{entry}"));
            assert!(
                why.contains("where credentials are kept, so it cannot be granted"),
                "{why}"
            );
        }
    }

    #[test]
    fn a_grant_covers_what_is_inside_it_at_no_more_than_its_access() {
        let grant = Grant {
            path: "/home/b/data".into(),
            kind: PathKind::Folder,
            access: Access::Read,
            given: Given::Mention {
                message: MessageId::from_u128(1),
                written: Some("@/home/b/data".into()),
            },
        };
        assert!(covers(&grant, Path::new("/home/b/data/x"), Access::Read));
        assert!(!covers(
            &grant,
            Path::new("/home/b/data/x"),
            Access::ReadWrite
        ));
        assert!(!covers(&grant, Path::new("/home/b/database"), Access::Read));
    }
}
