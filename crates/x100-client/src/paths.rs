//! Choosing a path of the builder's to name with `@` in a message (R16): what a folder holds, for
//! the app's picker, and the completion of a path typed after `@`, for the terminal interface.
//! The paths are this machine's, which is the daemon's: the daemon looks at each again when the
//! message arrives and refuses what it may not grant.

use std::path::{Path, PathBuf};

/// One thing in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
}

/// What `dir` holds: folders first, then files, each by name, and hidden ones after the rest.
pub fn listing(dir: &Path) -> Result<Vec<Entry>, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out: Vec<Entry> = read
        .flatten()
        .map(|e| {
            let path = e.path();
            Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                folder: path.is_dir(),
                path,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let key = |e: &Entry| (e.name.starts_with('.'), !e.folder, e.name.to_lowercase());
        key(a).cmp(&key(b))
    });
    Ok(out)
}

/// What a path typed so far completes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// The typed path made as long as every candidate allows: a folder that is the only one
    /// ends in `/`.
    pub text: String,
    /// What it could still become, as the folder lists them.
    pub candidates: Vec<Entry>,
}

/// Completes `typed`, a path from the root or from `~`, against the folder it names, as a shell
/// does: hidden entries only when what is typed of the name starts with a dot.
pub fn complete(typed: &str, home: &Path) -> Completion {
    let unchanged = || Completion {
        text: typed.to_owned(),
        candidates: Vec::new(),
    };
    if typed == "~" {
        return Completion {
            text: "~/".into(),
            candidates: Vec::new(),
        };
    }
    let Some(slash) = typed.rfind('/') else {
        return unchanged();
    };
    let (dir_typed, prefix) = typed.split_at(slash + 1);
    let dir = match dir_typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if dir_typed.starts_with('/') => PathBuf::from(dir_typed),
        None => return unchanged(),
    };
    let Ok(entries) = listing(&dir) else {
        return unchanged();
    };
    let candidates: Vec<Entry> = entries
        .into_iter()
        .filter(|e| {
            e.name.starts_with(prefix) && (prefix.starts_with('.') || !e.name.starts_with('.'))
        })
        .collect();
    let shared = candidates
        .iter()
        .map(|e| e.name.as_str())
        .reduce(|a, b| {
            let n = a
                .char_indices()
                .zip(b.chars())
                .take_while(|((_, x), y)| x == y)
                .last()
                .map_or(0, |((i, x), _)| i + x.len_utf8());
            &a[..n]
        })
        .unwrap_or(prefix);
    let mut text = format!("{dir_typed}{shared}");
    if let [only] = candidates.as_slice()
        && only.folder
    {
        text.push('/');
    }
    Completion { text, candidates }
}

/// A path being typed after `@` at the end of a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typed<'a> {
    /// What of the path is typed, without the `@` and the quote.
    pub path: &'a str,
    /// It follows `@"`, so it may hold spaces and is still open.
    pub quoted: bool,
    /// How many characters of the text it takes, from the `@`.
    pub chars: usize,
}

/// The path `text` ends by typing after `@`, if it does: after an `@"` whose quote is still open,
/// or as a last word `@/…` or `@~…`.
pub fn typed_mention(text: &str) -> Option<Typed<'_>> {
    let starts = |at: usize| {
        text[..at]
            .chars()
            .last()
            .is_none_or(|c| c.is_whitespace() || "([{".contains(c))
    };
    let open = text
        .match_indices("@\"")
        .map(|(at, _)| at)
        .filter(|at| starts(*at) && !text[at + 2..].contains('"'))
        .last();
    let (at, path, quoted) = match open {
        Some(at) => (at, &text[at + 2..], true),
        None => {
            let at = text
                .char_indices()
                .rfind(|(_, c)| c.is_whitespace())
                .map_or(0, |(i, c)| i + c.len_utf8());
            (at, text[at..].strip_prefix('@')?, false)
        }
    };
    (path.starts_with('/') || path.starts_with('~')).then(|| Typed {
        path,
        quoted,
        chars: text[at..].chars().count(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for d in ["photos", "projects/foo", "projects/fob", ".hidden"] {
            std::fs::create_dir_all(dir.path().join(d)).unwrap();
        }
        std::fs::write(dir.path().join("photo.png"), "p").unwrap();
        dir
    }

    #[test]
    fn a_folder_lists_its_folders_first_and_hidden_ones_last() {
        let dir = tree();
        let names: Vec<(String, bool)> = listing(dir.path())
            .unwrap()
            .into_iter()
            .map(|e| (e.name, e.folder))
            .collect();
        assert_eq!(
            names,
            [
                ("photos".to_owned(), true),
                ("projects".to_owned(), true),
                ("photo.png".to_owned(), false),
                (".hidden".to_owned(), true),
            ]
        );
    }

    #[test]
    fn a_typed_path_completes_as_far_as_its_candidates_share() {
        let dir = tree();
        let home = dir.path();
        let c = complete("~/pho", home);
        assert_eq!(c.text, "~/photo");
        assert_eq!(c.candidates.len(), 2);
        assert_eq!(complete("~/proj", home).text, "~/projects/");
        let deeper = complete("~/projects/f", home);
        assert_eq!(deeper.text, "~/projects/fo");
        assert_eq!(
            complete(&format!("{}/photo.", home.display()), home).text,
            format!("{}/photo.png", home.display())
        );
        assert!(
            complete("~/", home)
                .candidates
                .iter()
                .all(|e| e.name != ".hidden")
        );
        assert_eq!(complete("~/.h", home).text, "~/.hidden/");
        assert_eq!(complete("~/nothing", home).text, "~/nothing");
        assert_eq!(complete("~", home).text, "~/");
    }

    #[test]
    fn a_path_is_being_typed_after_an_at_or_inside_an_open_quote() {
        let typed = |text| typed_mention(text).map(|t| (t.path, t.quoted, t.chars));
        assert_eq!(typed("look at @~/pho"), Some(("~/pho", false, 6)));
        assert_eq!(typed("@/srv"), Some(("/srv", false, 5)));
        assert_eq!(
            typed("look at @\"/out/my d"),
            Some(("/out/my d", true, 11)),
            "an open quote holds the space"
        );
        assert_eq!(typed("@\"/out/my dir\" and "), None, "a closed one is done");
        assert_eq!(typed("@/out/my d"), None, "without quotes a space ends it");
        assert_eq!(typed("ask @chief"), None);
        assert_eq!(typed("done "), None);
    }
}
