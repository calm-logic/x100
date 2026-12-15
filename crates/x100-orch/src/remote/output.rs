use sha2::{Digest, Sha256};
use x100_core::environment::remote::{RemoteOutput, RemoteStream};
use x100_remote::{Chunk, Stream};
use x100_vault::{RedactStream, Redactor};

const KEPT: usize = 24 * 1024;

struct Heard {
    cleaner: RedactStream,
    tail: Vec<u8>,
    bytes: u64,
    digest: Sha256,
}

impl Heard {
    fn new(redactor: &Redactor) -> Self {
        Self {
            cleaner: redactor.stream(),
            tail: Vec::new(),
            bytes: 0,
            digest: Sha256::new(),
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        let clean = self.cleaner.push(chunk);
        self.keep(&clean);
    }

    fn finish(&mut self) {
        let rest = self.cleaner.finish();
        self.keep(&rest);
    }

    fn keep(&mut self, clean: &[u8]) {
        self.bytes += clean.len() as u64;
        self.digest.update(clean);
        let clean = &clean[clean.len().saturating_sub(KEPT)..];
        let over = (self.tail.len() + clean.len()).saturating_sub(KEPT);
        self.tail.drain(..over);
        self.tail.extend_from_slice(clean);
    }

    fn last(&self, most: usize) -> String {
        let cut = self.tail.len().saturating_sub(most);
        let mut tail = &self.tail[cut..];
        if (tail.len() as u64) < self.bytes {
            while let [first, rest @ ..] = tail
                && first & 0xC0 == 0x80
            {
                tail = rest;
            }
        }
        let text = String::from_utf8_lossy(tail);
        match self.bytes - tail.len() as u64 {
            0 => text.into_owned(),
            before => format!("[{before} bytes before this are not kept]\n{text}"),
        }
    }

    fn summary(&self) -> RemoteStream {
        RemoteStream {
            bytes: self.bytes,
            sha256: format!("{:x}", self.digest.clone().finalize()),
        }
    }
}

pub(super) struct Output {
    stdout: Heard,
    stderr: Heard,
    changed: bool,
}

impl Output {
    pub fn new(redactor: &Redactor) -> Self {
        Self {
            stdout: Heard::new(redactor),
            stderr: Heard::new(redactor),
            changed: false,
        }
    }

    pub fn hear(&mut self, chunk: &Chunk<'_>) {
        let stream = match chunk.stream {
            Stream::Stdout => &mut self.stdout,
            Stream::Stderr => &mut self.stderr,
        };
        stream.push(chunk.bytes);
        self.changed = true;
    }

    pub fn finish(&mut self) {
        self.stdout.finish();
        self.stderr.finish();
    }

    pub fn take_change(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn stdout(&self, most: usize) -> String {
        self.stdout.last(most)
    }

    pub fn stderr(&self, most: usize) -> String {
        self.stderr.last(most)
    }

    pub fn summary(&self) -> RemoteOutput {
        RemoteOutput {
            stdout: self.stdout.summary(),
            stderr: self.stderr.summary(),
        }
    }

    pub fn block(&self) -> String {
        [("stdout", &self.stdout), ("stderr", &self.stderr)]
            .into_iter()
            .filter(|(_, heard)| heard.bytes > 0)
            .map(|(name, heard)| section(name, &heard.last(KEPT)))
            .collect()
    }
}

fn section(name: &str, text: &str) -> String {
    let end = if text.ends_with('\n') { "" } else { "\n" };
    format!("[{name}]\n{text}{end}")
}

pub(super) fn with_end(block: &str, end: &str) -> String {
    format!("{block}[ended] {end}")
}

#[cfg(test)]
mod tests {
    use x100_core::id::CredentialRef;
    use x100_vault::SecretValue;

    use super::*;

    const SECRET: &str = "tok_live_0123456789abcdef";

    fn redactor() -> Redactor {
        let secret = SecretValue::from(SECRET);
        Redactor::for_values(&[(CredentialRef::from_u128(7), &secret)])
    }

    fn hear(output: &mut Output, stream: Stream, text: &str) {
        let bytes = text.as_bytes();
        output.hear(&Chunk { stream, bytes });
    }

    #[test]
    fn a_secret_split_across_chunks_of_both_streams_reaches_no_text_and_no_hash() {
        let mut split = Output::new(&redactor());
        let (head, tail) = SECRET.split_at(9);
        for stream in [Stream::Stdout, Stream::Stderr] {
            hear(&mut split, stream, "key=");
            hear(&mut split, stream, head);
        }
        assert!(!split.block().contains(head), "{}", split.block());
        for stream in [Stream::Stdout, Stream::Stderr] {
            hear(&mut split, stream, tail);
            hear(&mut split, stream, " end\n");
        }
        split.finish();
        for text in [split.block(), split.stdout(KEPT), split.stderr(KEPT)] {
            assert!(!text.contains(head) && !text.contains(tail), "{text}");
            assert!(text.contains("key=") && text.contains(" end"), "{text}");
        }
        let clean = redactor().redact(format!("key={SECRET} end\n").as_bytes());
        let expected = RemoteStream {
            bytes: clean.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&clean)),
        };
        let summary = split.summary();
        assert_eq!(summary.stdout, expected);
        assert_eq!(summary.stderr, expected);
    }

    #[test]
    fn only_the_last_of_each_stream_is_kept_and_the_rest_is_counted_and_hashed() {
        let mut output = Output::new(&redactor());
        let mut all = Sha256::new();
        for n in 0..4000 {
            let line = format!("é line {n}\n");
            all.update(&line);
            hear(&mut output, Stream::Stdout, &line);
            hear(&mut output, Stream::Stderr, &line);
        }
        output.finish();
        assert!(output.stdout.tail.len() <= KEPT && output.stderr.tail.len() <= KEPT);
        assert_eq!(
            output.summary().stdout.sha256,
            format!("{:x}", all.finalize())
        );
        for text in [output.stdout(1000), output.stderr(1000)] {
            assert!(text.len() < 1100, "{}", text.len());
            assert!(text.ends_with("line 3999\n"));
            assert!(text.contains("bytes before this are not kept"));
            assert!(!text.contains('\u{FFFD}'));
        }
        assert!(output.block().len() < x100_core::thread::MAX_TOOL_RESULT_BYTES);
    }
}
