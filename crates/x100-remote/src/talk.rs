use std::future::Future;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, Command};
use tokio::time::{Instant, sleep_until, timeout};

use crate::marks::{Chunk, Kept, Part, Scanner, Stream, Tail};
use crate::operation::Output;
use crate::script::Script;

const SETTLE: Duration = Duration::from_secs(1);
const NOISE_KEPT: usize = 16 * 1024;

pub(crate) struct Talk {
    pub(crate) script: Script,
    pub(crate) starts_within: Duration,
    pub(crate) ends_within: Duration,
    pub(crate) beat: Duration,
    pub(crate) keep: usize,
}

#[derive(Debug)]
pub(crate) struct Heard {
    pub(crate) started: bool,
    pub(crate) word: Option<String>,
    pub(crate) output: Output,
    pub(crate) noise: String,
    pub(crate) ssh_said: String,
    pub(crate) exit: Option<i32>,
    pub(crate) late: bool,
}

struct Ear<R> {
    stream: Stream,
    from: R,
    scanner: Scanner,
    noise: Tail,
    kept: Tail,
    over: bool,
    buffer: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Ear<R> {
    fn new(stream: Stream, from: R, talk: &Talk) -> Self {
        Self {
            stream,
            from,
            scanner: Scanner::new(&talk.script.nonce),
            noise: Tail::new(NOISE_KEPT),
            kept: Tail::new(talk.keep),
            over: false,
            buffer: vec![0; 16 * 1024],
        }
    }

    async fn read(&mut self) -> usize {
        self.from.read(&mut self.buffer).await.unwrap_or(0)
    }

    fn hear(&mut self, count: usize, sink: &mut (dyn FnMut(Chunk<'_>) + Send)) {
        let Self {
            stream,
            scanner,
            noise,
            kept,
            buffer,
            ..
        } = self;
        let mut hear = |part: Part, bytes: &[u8]| {
            if part == Part::Before {
                return noise.add(bytes);
            }
            kept.add(bytes);
            sink(Chunk {
                stream: *stream,
                bytes,
            });
        };
        if count == 0 {
            scanner.close(&mut hear);
        } else {
            scanner.feed(&buffer[..count], &mut hear);
        }
        self.over = count == 0 || self.scanner.part == Part::After;
    }
}

pub(crate) async fn talk(
    mut command: Command,
    talk: Talk,
    sink: &mut (dyn FnMut(Chunk<'_>) + Send),
    stop: impl Future<Output = ()> + Send,
) -> io::Result<Heard> {
    let starting = x100_core::starting::lasting();
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()?;
    drop(starting);
    let stdin = child.stdin.take().expect("standard input is piped");
    let stdout = child.stdout.take().expect("standard output is piped");
    let stderr = child.stderr.take().expect("standard error is piped");
    let mut out = Ear::new(Stream::Stdout, stdout, &talk);
    let mut err = Ear::new(Stream::Stderr, stderr, &talk);
    let mut until = Instant::now() + talk.starts_within;
    let mut late = false;
    {
        let feed = feed(stdin, &talk.script, talk.beat, stop);
        tokio::pin!(feed);
        while !(out.over && err.over) {
            let (started, was_over) = (out.scanner.part != Part::Before, out.over);
            tokio::select! {
                count = out.read(), if !out.over => out.hear(count, sink),
                count = err.read(), if !err.over => err.hear(count, sink),
                _ = &mut feed => {}
                () = sleep_until(until) => {
                    late = !out.over;
                    break;
                }
            }
            if !started && out.scanner.part != Part::Before {
                until = Instant::now() + talk.ends_within;
            }
            if !was_over && out.over {
                until = Instant::now() + SETTLE;
            }
        }
    }
    let exit = end(&mut child, late).await;
    Ok(Heard {
        started: out.scanner.part != Part::Before,
        word: (out.scanner.part == Part::After).then_some(out.scanner.word),
        noise: text(err.noise.finish()),
        ssh_said: String::new(),
        output: Output {
            stdout: out.kept.finish(),
            stderr: err.kept.finish(),
        },
        exit,
        late,
    })
}

async fn feed(
    mut stdin: ChildStdin,
    script: &Script,
    beat: Duration,
    stop: impl Future<Output = ()>,
) -> std::convert::Infallible {
    let written = stdin.write_all(script.bytes()).await;
    let mut gone = written.is_err();
    let mut beats = tokio::time::interval(beat);
    tokio::pin!(stop);
    let mut stopped = false;
    loop {
        let word: &[u8] = tokio::select! {
            () = &mut stop, if !stopped => {
                stopped = true;
                b"stop\n"
            }
            _ = beats.tick() => b"beat\n",
        };
        if !gone {
            gone = stdin.write_all(word).await.is_err();
        }
    }
}

async fn end(child: &mut Child, late: bool) -> Option<i32> {
    if !late && let Ok(status) = timeout(SETTLE, child.wait()).await {
        return status.ok().and_then(|s| s.code());
    }
    let _ = child.kill().await;
    None
}

pub(crate) fn text(kept: Kept) -> String {
    String::from_utf8_lossy(&kept.bytes).into_owned()
}
