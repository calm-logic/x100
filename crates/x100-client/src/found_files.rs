use std::collections::HashMap;

use x100_core::fold::ProjectPart;
use x100_core::id::ProjectId;
use x100_proto::{FileFrom, FoundPath};

use crate::Change;

pub type Asked = (FileFrom, String);

#[derive(Debug)]
struct Answer {
    found: Option<FoundPath>,
    old: bool,
}

#[derive(Debug, Default)]
pub struct Lookups {
    answers: HashMap<Asked, Answer>,
    flying: HashMap<Asked, bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    Nowhere,
    In(ProjectId),
    Anywhere,
}

impl Moved {
    pub fn by(change: &Change) -> Self {
        match change {
            Change::Reset | Change::Connection { connected: true } => Moved::Anywhere,
            Change::Project { project, changes }
                if changes.parts.contains(&ProjectPart::Chat)
                    || changes.parts.contains(&ProjectPart::Tasks) =>
            {
                Moved::In(*project)
            }
            _ => Moved::Nowhere,
        }
    }

    pub fn reaches(self, project: ProjectId) -> bool {
        match self {
            Moved::Nowhere => false,
            Moved::In(of) => of == project,
            Moved::Anywhere => true,
        }
    }
}

impl Lookups {
    pub fn found(&self, asked: &Asked) -> Option<&FoundPath> {
        self.answers.get(asked)?.found.as_ref()
    }

    pub fn wants(&self, asked: &Asked) -> bool {
        !self.flying.contains_key(asked) && self.answers.get(asked).is_none_or(|a| a.old)
    }

    pub fn sent(&mut self, asked: Asked) {
        self.flying.insert(asked, false);
    }

    pub fn learn(
        &mut self,
        from: FileFrom,
        paths: Vec<String>,
        found: Option<Vec<Option<FoundPath>>>,
    ) -> bool {
        let mut answers = found.map(Vec::into_iter);
        let mut changed = false;
        for path in paths {
            let asked = (from, path);
            let old = self.flying.remove(&asked).unwrap_or(false);
            let before = self.found(&asked).cloned();
            let found = match &mut answers {
                Some(answers) => answers.next().flatten(),
                None => before.clone(),
            };
            changed |= old || found != before;
            self.answers.insert(asked, Answer { found, old });
        }
        changed
    }

    pub fn files_may_have_moved(&mut self) {
        self.answers.retain(|(from, _), answer| {
            answer.old |= answer
                .found
                .as_ref()
                .is_some_and(|f| f.from != *from || matches!(from, FileFrom::Run { .. }));
            answer.found.is_some()
        });
        for again in self.flying.values_mut() {
            *again = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x100_core::id::AgentId;

    const PATH: &str = "specs/game.md";

    fn asked() -> Asked {
        (FileFrom::Main, PATH.into())
    }

    fn at(from: FileFrom) -> Option<FoundPath> {
        Some(FoundPath {
            path: PATH.into(),
            from,
        })
    }

    fn lead() -> FileFrom {
        FileFrom::Worktree {
            agent: AgentId::from_u128(1),
        }
    }

    fn answer(l: &mut Lookups, found: Option<FoundPath>) -> bool {
        assert!(l.wants(&asked()));
        l.sent(asked());
        assert!(!l.wants(&asked()), "a path in flight is not asked again");
        l.learn(FileFrom::Main, vec![PATH.into()], Some(vec![found]))
    }

    #[test]
    fn a_file_that_comes_later_then_lands_is_followed_and_a_settled_one_is_not_asked_again() {
        let mut l = Lookups::default();
        assert!(!answer(&mut l, None), "a miss draws nothing new");
        assert!(!l.wants(&asked()), "a miss is not asked again by itself");

        l.files_may_have_moved();
        assert!(l.answers.is_empty(), "misses do not pile up");
        assert!(answer(&mut l, at(lead())));

        l.files_may_have_moved();
        assert_eq!(
            l.found(&asked()),
            at(lead()).as_ref(),
            "the link stays while it is asked again"
        );
        assert!(answer(&mut l, at(FileFrom::Main)), "it moved to main");

        l.files_may_have_moved();
        assert!(!l.wants(&asked()), "found where it was asked for");
    }

    #[test]
    fn an_answer_that_was_on_its_way_when_files_moved_is_drawn_and_asked_again() {
        let mut l = Lookups::default();
        l.sent(asked());
        l.files_may_have_moved();
        assert!(l.learn(FileFrom::Main, vec![PATH.into()], Some(vec![None])));
        assert!(answer(&mut l, at(FileFrom::Main)));
        assert!(!l.wants(&asked()));
    }

    #[test]
    fn a_lookup_that_failed_keeps_what_was_known_and_waits_for_the_next_change() {
        let mut l = Lookups::default();
        answer(&mut l, at(lead()));
        l.files_may_have_moved();
        l.sent(asked());
        assert!(!l.learn(FileFrom::Main, vec![PATH.into()], None));
        assert_eq!(l.found(&asked()), at(lead()).as_ref());
        assert!(!l.wants(&asked()), "a failure is not asked again at once");
        l.files_may_have_moved();
        assert!(l.wants(&asked()));
    }

    #[test]
    fn chat_tasks_and_a_connection_that_is_back_may_have_moved_files() {
        let (ours, other) = (ProjectId::from_u128(1), ProjectId::from_u128(2));
        let change = |part| Change::Project {
            project: ours,
            changes: x100_core::fold::Changes {
                parts: [part].into(),
                records: Default::default(),
            },
        };
        for part in [ProjectPart::Chat, ProjectPart::Tasks] {
            let moved = Moved::by(&change(part));
            assert!(moved.reaches(ours) && !moved.reaches(other), "{part:?}");
        }
        for back in [Change::Reset, Change::Connection { connected: true }] {
            assert!(Moved::by(&back).reaches(ours), "{back:?}");
        }
        for quiet in [
            change(ProjectPart::Team),
            Change::Connection { connected: false },
        ] {
            assert!(!Moved::by(&quiet).reaches(ours), "{quiet:?}");
        }
    }
}
