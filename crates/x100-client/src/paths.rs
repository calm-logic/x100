use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub text: String,
    pub candidates: Vec<Entry>,
}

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
    let Some(slash) = typed.rfind(|c| c == '/' || (cfg!(windows) && c == '\\')) else {
        return unchanged();
    };
    let (dir_typed, prefix) = typed.split_at(slash + 1);
    let dir = match dir_typed.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if dir_typed.starts_with('/') || Path::new(dir_typed).is_absolute() => {
            PathBuf::from(dir_typed)
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typed<'a> {
    pub path: &'a str,
    pub quoted: bool,
    pub chars: usize,
}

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

    #[cfg(windows)]
    #[test]
    fn a_windows_path_completes_across_either_separator() {
        let dir = tree();
        let home = dir.path();
        assert_eq!(
            complete(&format!("{}\\proj", home.display()), home).text,
            format!("{}\\projects/", home.display())
        );
        assert_eq!(complete("photos/pho", home).text, "photos/pho");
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
        assert_eq!(typed("ask @lead"), None);
        assert_eq!(typed("done "), None);
    }
}
