#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub stream: Stream,
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Kept {
    pub bytes: Vec<u8>,
    pub cut: bool,
}

#[derive(Debug)]
pub(crate) struct Tail {
    kept: Kept,
    most: usize,
}

impl Tail {
    pub(crate) fn new(most: usize) -> Self {
        Self {
            kept: Kept::default(),
            most,
        }
    }

    pub(crate) fn add(&mut self, bytes: &[u8]) {
        self.kept.bytes.extend_from_slice(bytes);
        if self.kept.bytes.len() > self.most.saturating_mul(2) {
            self.trim();
        }
    }

    pub(crate) fn finish(mut self) -> Kept {
        self.trim();
        self.kept
    }

    fn trim(&mut self) {
        let over = self.kept.bytes.len().saturating_sub(self.most);
        if over > 0 {
            self.kept.bytes.drain(..over);
            self.kept.cut = true;
        }
    }
}

const FIRST: u8 = 0x1e;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Before,
    Within,
    After,
}

#[derive(Debug)]
pub(crate) struct Scanner {
    mark: Vec<u8>,
    held: Vec<u8>,
    pub(crate) part: Part,
    pub(crate) word: String,
}

impl Scanner {
    pub(crate) fn new(nonce: &str) -> Self {
        let mut mark = vec![FIRST];
        mark.extend_from_slice(format!("x100:{nonce}:").as_bytes());
        Self {
            mark,
            held: Vec::new(),
            part: Part::Before,
            word: String::new(),
        }
    }

    pub(crate) fn feed(&mut self, bytes: &[u8], mut hear: impl FnMut(Part, &[u8])) {
        self.held.extend_from_slice(bytes);
        while self.part != Part::After {
            let at = self.mark_at();
            if at > 0 {
                hear(self.part, &self.held[..at]);
                self.held.drain(..at);
            }
            let Some(end) = self.whole_mark() else {
                return;
            };
            self.word = String::from_utf8_lossy(&self.held[self.mark.len()..end]).into_owned();
            self.held.drain(..=end);
            self.part = match self.part {
                Part::Before => Part::Within,
                Part::Within | Part::After => Part::After,
            };
        }
        self.held.clear();
    }

    pub(crate) fn close(&mut self, mut hear: impl FnMut(Part, &[u8])) {
        if !self.held.is_empty() {
            hear(self.part, &std::mem::take(&mut self.held));
        }
    }

    fn mark_at(&self) -> usize {
        let mut from = 0;
        while let Some(found) = self.held[from..].iter().position(|b| *b == FIRST) {
            let at = from + found;
            let rest = &self.held[at..];
            let compared = rest.len().min(self.mark.len());
            if rest[..compared] == self.mark[..compared] {
                return at;
            }
            from = at + 1;
        }
        self.held.len()
    }

    fn whole_mark(&self) -> Option<usize> {
        if !self.held.starts_with(&self.mark) {
            return None;
        }
        let end = self.held[self.mark.len()..]
            .iter()
            .position(|b| *b == b'\n')?;
        Some(self.mark.len() + end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn scan(pieces: &[&[u8]]) -> (Vec<u8>, Vec<u8>, Part, String) {
        let mut scanner = Scanner::new("n0nce");
        let (mut before, mut within) = (Vec::new(), Vec::new());
        let mut hear = |part: Part, bytes: &[u8]| match part {
            Part::Before => before.extend_from_slice(bytes),
            Part::Within => within.extend_from_slice(bytes),
            Part::After => panic!("nothing is heard after the end"),
        };
        for piece in pieces {
            scanner.feed(piece, &mut hear);
        }
        scanner.close(&mut hear);
        (before, within, scanner.part, scanner.word)
    }

    proptest! {
        #[test]
        fn output_between_the_marks_is_exact_however_it_is_split(
            noise in "[a-z\\x1e]{0,12}",
            output in proptest::collection::vec(prop_oneof![Just(FIRST), Just(b'x'), Just(b'\n'), any::<u8>()], 0..60),
            size in 1usize..40,
        ) {
            let mut all = noise.clone().into_bytes();
            all.extend_from_slice(b"\x1ex100:n0nce:start\n");
            all.extend_from_slice(&output);
            all.extend_from_slice(b"\x1ex100:n0nce:exit 3\nleft over");
            let pieces: Vec<&[u8]> = all.chunks(size).collect();
            let (before, within, part, word) = scan(&pieces);
            prop_assert_eq!(before, noise.into_bytes());
            prop_assert_eq!(within, output);
            prop_assert_eq!(part, Part::After);
            prop_assert_eq!(word, "exit 3");
        }

        #[test]
        fn a_tail_is_the_end_of_what_came_and_says_when_it_was_cut(
            pieces in proptest::collection::vec(proptest::collection::vec(any::<u8>(), 0..30), 0..20),
            most in 0usize..100,
        ) {
            let mut tail = Tail::new(most);
            for piece in &pieces {
                tail.add(piece);
                prop_assert!(tail.kept.bytes.len() <= most * 2);
            }
            let all = pieces.concat();
            let kept = tail.finish();
            prop_assert_eq!(kept.cut, all.len() > most);
            prop_assert_eq!(&kept.bytes[..], &all[all.len().saturating_sub(most)..]);
        }
    }

    #[test]
    fn a_mark_with_another_nonce_is_output() {
        let (_, within, part, _) = scan(&[b"\x1ex100:n0nce:start\na\x1ex100:other:exit 0\nb"]);
        assert_eq!(within, b"a\x1ex100:other:exit 0\nb");
        assert_eq!(part, Part::Within);
    }
}
