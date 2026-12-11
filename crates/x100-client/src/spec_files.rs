use x100_core::fold::ProjectState;
use x100_core::git::CommitId;
use x100_core::spec::SpecList;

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
}

impl SpecFiles {
    pub fn due(&mut self, p: &ProjectState) -> Option<MainAt> {
        let now = MainAt::of(p);
        if now == self.asked {
            return None;
        }
        if now.is_none() {
            self.any = false;
        }
        self.asked = now.clone();
        now
    }

    pub fn forget(&mut self) {
        self.asked = None;
    }

    pub fn arrived<E>(&mut self, at: &MainAt, list: Result<&SpecList, E>) {
        if self.asked.as_ref() != Some(at) {
            return;
        }
        if let Ok(list) = list {
            self.any = !list.files.is_empty();
        }
    }

    pub fn shown(&self) -> bool {
        self.asked.is_some() && self.any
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
    fn a_read_of_an_older_main_is_ignored_and_a_failed_read_keeps_what_was_known() {
        let mut files = SpecFiles::default();
        asked(&mut files, at(Some("b")));
        files.arrived::<()>(&at(Some("b")), Ok(&list(&["specs/brief.md"])));
        files.arrived::<()>(&at(Some("a")), Ok(&list(&[])));
        assert!(files.shown(), "the read of the older main came late");
        files.arrived(&at(Some("b")), Err("the daemon went away"));
        assert!(files.shown());
    }

    #[test]
    fn forgetting_asks_again_for_the_same_main() {
        let mut files = SpecFiles::default();
        asked(&mut files, at(None));
        files.forget();
        assert!(files.asked.is_none());
    }
}
