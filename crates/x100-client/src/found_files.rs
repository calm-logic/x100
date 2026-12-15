use std::collections::{BTreeSet, HashMap};

use x100_core::fold::ProjectPart;
use x100_proto::{FileFrom, FoundPath};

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

pub fn may_move_files(parts: &BTreeSet<ProjectPart>) -> bool {
    parts.contains(&ProjectPart::Chat) || parts.contains(&ProjectPart::Tasks)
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
            changed |= found != before;
            self.answers.insert(asked, Answer { found, old });
        }
        changed
    }

    pub fn files_may_have_moved(&mut self) {
        for ((from, _), answer) in &mut self.answers {
            answer.old |= answer.found.as_ref().is_none_or(|f| f.from != *from);
        }
        for again in self.flying.values_mut() {
            *again = true;
        }
    }

    pub fn old(&self) -> Vec<Asked> {
        self.answers
            .keys()
            .filter(|asked| self.wants(asked))
            .cloned()
            .collect()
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
        assert_eq!(l.old(), [asked()]);
        assert!(answer(&mut l, at(lead())));

        l.files_may_have_moved();
        assert_eq!(
            l.found(&asked()),
            at(lead()).as_ref(),
            "the link stays while it is asked again"
        );
        assert!(answer(&mut l, at(FileFrom::Main)), "it moved to main");

        l.files_may_have_moved();
        assert!(l.old().is_empty(), "found where it was asked for");
        assert!(!l.wants(&asked()));
    }

    #[test]
    fn an_answer_that_was_on_its_way_when_files_moved_is_asked_again() {
        let mut l = Lookups::default();
        l.sent(asked());
        l.files_may_have_moved();
        l.learn(FileFrom::Main, vec![PATH.into()], Some(vec![None]));
        assert_eq!(l.old(), [asked()]);
        assert!(answer(&mut l, at(FileFrom::Main)));
        assert!(l.old().is_empty());
    }

    #[test]
    fn a_lookup_that_failed_keeps_what_was_known_and_waits_for_the_next_change() {
        let mut l = Lookups::default();
        answer(&mut l, at(lead()));
        l.files_may_have_moved();
        l.sent(asked());
        assert!(!l.learn(FileFrom::Main, vec![PATH.into()], None));
        assert_eq!(l.found(&asked()), at(lead()).as_ref());
        assert!(l.old().is_empty(), "a failure is not asked again at once");
        l.files_may_have_moved();
        assert_eq!(l.old(), [asked()]);
    }
}
