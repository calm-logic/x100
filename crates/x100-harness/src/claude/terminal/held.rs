use std::collections::{HashSet, VecDeque};

use crate::output::ConnectionOutput;
use crate::protocol::Effects;

const SCRIPT_CALL_PREFIX: &str = "repl_";

pub(super) fn is_script_call(id: &str) -> bool {
    id.starts_with(SCRIPT_CALL_PREFIX)
}

#[derive(Default)]
pub(super) struct Held {
    written: HashSet<String>,
    waiting: VecDeque<(Option<String>, ConnectionOutput)>,
}

impl Held {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub fn call(&mut self, id: &str, shown: ConnectionOutput, fx: &mut Effects) {
        let unwritten = (!id.is_empty() && !is_script_call(id) && !self.written.contains(id))
            .then(|| id.to_owned());
        self.waiting.push_back((unwritten, shown));
        self.give(fx);
    }

    pub fn then(&mut self, shown: ConnectionOutput, fx: &mut Effects) {
        self.waiting.push_back((None, shown));
        self.give(fx);
    }

    pub fn written(&mut self, id: String, fx: &mut Effects) {
        self.written.insert(id);
        self.give(fx);
    }

    pub fn release(&mut self, fx: &mut Effects) {
        for (_, shown) in self.waiting.drain(..) {
            fx.emit(shown);
        }
    }

    fn give(&mut self, fx: &mut Effects) {
        let held = |id: &Option<String>| id.as_ref().is_some_and(|id| !self.written.contains(id));
        while self.waiting.front().is_some_and(|(id, _)| !held(id)) {
            let (_, shown) = self.waiting.pop_front().expect("a first one");
            fx.emit(shown);
        }
    }
}
