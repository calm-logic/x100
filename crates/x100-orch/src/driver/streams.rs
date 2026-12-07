use std::collections::HashSet;
use std::time::Duration;

use tokio::time::Instant;
use x100_drivers::Entry;

pub(super) const STREAM_EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Streams {
    open: HashSet<String>,
    held: Vec<(String, Entry)>,
    due: Option<Instant>,
}

impl Streams {
    pub(super) fn admit(&mut self, entry: Entry, now: Instant) -> Option<Entry> {
        let Some(source) = entry.source.clone() else {
            return Some(entry);
        };
        if !entry.streaming {
            self.open.remove(&source);
            self.held.retain(|(held, _)| *held != source);
            return Some(entry);
        }
        if self.open.insert(source.clone()) {
            return Some(entry);
        }
        match self.held.iter_mut().find(|(held, _)| *held == source) {
            Some((_, held)) => *held = entry,
            None => self.held.push((source, entry)),
        }
        self.due.get_or_insert(now + STREAM_EVERY);
        None
    }

    pub(super) fn due(&self) -> Option<Instant> {
        self.due
    }

    pub(super) fn release(&mut self) -> Vec<Entry> {
        self.due = None;
        self.held.drain(..).map(|(_, entry)| entry).collect()
    }
}

#[cfg(test)]
mod tests {
    use x100_core::thread::ItemBody;

    use super::*;

    fn delta(source: &str, text: &str, streaming: bool) -> Entry {
        Entry {
            source: Some(source.into()),
            streaming,
            ..Entry::of(ItemBody::Text { text: text.into() })
        }
    }

    fn text(entry: &Entry) -> &str {
        match &entry.body {
            ItemBody::Text { text } => text,
            other => panic!("only text was admitted: {other:?}"),
        }
    }

    #[test]
    fn a_stream_is_written_at_its_first_delta_then_held_until_due_and_its_final_replaces_what_is_held()
     {
        let mut streams = Streams::default();
        let start = Instant::now();
        let mut written = Vec::new();
        let mut so_far = String::new();
        for n in 0..500 {
            so_far.push_str(&format!("{n} "));
            written.extend(streams.admit(delta("msg:1", &so_far, true), start));
        }
        assert_eq!(
            written.len(),
            1,
            "only the first of 500 deltas is written at once"
        );
        assert_eq!(text(&written[0]), "0 ");
        assert_eq!(streams.due(), Some(start + STREAM_EVERY));

        let released = streams.release();
        assert_eq!(released.len(), 1, "one write carries every held delta");
        assert_eq!(text(&released[0]), so_far);
        assert!(released[0].streaming);
        assert_eq!(streams.due(), None);

        let later = start + STREAM_EVERY;
        assert!(streams.admit(delta("msg:1", "more", true), later).is_none());
        assert_eq!(streams.due(), Some(later + STREAM_EVERY));
        let last = streams
            .admit(delta("msg:1", "final", false), later)
            .expect("a final version is written at once");
        assert_eq!(text(&last), "final");
        assert!(
            streams.release().is_empty(),
            "the final version drops what was held"
        );
    }

    #[test]
    fn streams_of_two_sources_are_held_apart_and_an_unsourced_delta_is_never_held() {
        let mut streams = Streams::default();
        let now = Instant::now();
        assert!(streams.admit(delta("a", "a1", true), now).is_some());
        assert!(streams.admit(delta("b", "b1", true), now).is_some());
        assert!(streams.admit(delta("a", "a2", true), now).is_none());
        assert!(streams.admit(delta("b", "b2", true), now).is_none());
        assert!(streams.admit(delta("a", "a3", true), now).is_none());
        let unsourced = Entry {
            streaming: true,
            ..Entry::of(ItemBody::Text { text: "x".into() })
        };
        assert!(streams.admit(unsourced, now).is_some());
        let released: Vec<_> = streams
            .release()
            .iter()
            .map(|e| text(e).to_owned())
            .collect();
        assert_eq!(released, ["a3", "b2"]);
    }
}
