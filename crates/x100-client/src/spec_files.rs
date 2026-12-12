use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::spec::SpecList;

pub const NO_SPECS: &str = "Main has no spec files yet.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainAt {
    dir: String,
    merged: Option<CommitId>,
}

impl MainAt {
    pub fn of(p: &ProjectState) -> Option<MainAt> {
        let project = p.project()?;
        project.settings.specs.then(|| MainAt {
            dir: project.settings.spec_dir.clone(),
            merged: project.after_merge.merged.as_ref().map(|(c, _)| c.clone()),
        })
    }
}

#[derive(Debug, Default)]
pub struct SpecFiles {
    asked: Option<MainAt>,
    any: bool,
    reading: bool,
}

impl SpecFiles {
    pub fn due(&mut self, p: &ProjectState) -> Option<MainAt> {
        let now = MainAt::of(p);
        if now == self.asked {
            return None;
        }
        self.asked = now.clone();
        self.reading = now.is_some();
        now
    }

    pub fn forget(&mut self) {
        self.asked = None;
        self.reading = false;
    }

    pub fn arrived<E>(&mut self, at: &MainAt, list: Result<&SpecList, E>) {
        if self.asked.as_ref() != Some(at) {
            return;
        }
        self.reading = false;
        match list {
            Ok(list) => self.any = !list.files.is_empty(),
            Err(_) => self.asked = None,
        }
    }

    pub fn shown(&self) -> bool {
        self.any
    }

    pub fn reading(&self) -> bool {
        self.reading
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::spec::SpecFile;

    fn list(files: &[&str]) -> SpecList {
        SpecList {
            dir: "specs".into(),
            commit: None,
            files: files
                .iter()
                .map(|f| SpecFile {
                    path: (*f).into(),
                    headings: vec![],
                })
                .collect(),
            missing: vec![],
        }
    }

    fn at(merged: Option<&str>) -> MainAt {
        MainAt {
            dir: "specs".into(),
            merged: merged.map(|c| CommitId(c.into())),
        }
    }

    fn asked(files: &mut SpecFiles, at: MainAt) {
        files.asked = Some(at);
        files.reading = true;
    }

    #[test]
    fn the_tab_shows_only_once_a_read_of_main_finds_a_file() {
        let mut files = SpecFiles::default();
        assert!(!files.shown(), "nothing is known before the first read");
        asked(&mut files, at(None));
        files.arrived::<()>(&at(None), Ok(&list(&[])));
        assert!(!files.shown(), "an empty specs folder hides the tab");
        asked(&mut files, at(Some("a")));
        files.arrived::<()>(&at(Some("a")), Ok(&list(&["specs/brief.md"])));
        assert!(files.shown(), "a file on main shows it");
    }

    #[test]
    fn a_read_of_an_older_main_is_ignored_and_a_failed_read_keeps_what_was_known_and_asks_again() {
        let mut files = SpecFiles::default();
        asked(&mut files, at(Some("b")));
        assert!(files.reading(), "a read is out");
        files.arrived::<()>(&at(Some("b")), Ok(&list(&["specs/brief.md"])));
        assert!(!files.reading());
        files.arrived::<()>(&at(Some("a")), Ok(&list(&[])));
        assert!(files.shown(), "the read of the older main came late");
        files.arrived(&at(Some("b")), Err("the daemon went away"));
        assert!(files.shown(), "a failed read keeps what was known");
        assert!(files.asked.is_none(), "and the next change asks again");
    }

    #[test]
    fn a_first_read_that_fails_is_not_known_and_is_due_again() {
        let mut files = SpecFiles::default();
        asked(&mut files, at(None));
        files.arrived(&at(None), Err("the daemon went away"));
        assert!(!files.reading(), "the read has answered, with an error");
        assert!(!files.shown());
        assert!(files.asked.is_none());
    }

    #[test]
    fn forgetting_asks_again_for_the_same_main_and_keeps_the_tab_meanwhile() {
        let mut files = SpecFiles::default();
        asked(&mut files, at(None));
        files.arrived::<()>(&at(None), Ok(&list(&["specs/brief.md"])));
        files.forget();
        assert!(files.asked.is_none());
        assert!(
            files.shown(),
            "a reconnect asks again without hiding the tab, so the tab bar does not move"
        );
    }
}
