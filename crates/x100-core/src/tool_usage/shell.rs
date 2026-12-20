#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shell {
    pub program: String,
    pub trimmed: bool,
}

const SETUP: [&str; 6] = ["cd", "pushd", "popd", "export", "unset", "set"];
const KEYWORDS: [&str; 9] = [
    "if", "then", "else", "elif", "do", "while", "until", "!", "{",
];
const HEADERS: [&str; 6] = ["for", "case", "select", "fi", "done", "esac"];
const WRAPPERS: [&str; 6] = ["env", "sudo", "nohup", "command", "exec", "time"];
const SHELLS: [&str; 4] = ["bash", "sh", "zsh", "dash"];
const TRIMMERS: [&str; 2] = ["head", "tail"];

struct Segment {
    words: Vec<String>,
    piped: bool,
}

pub fn parse(command: &str) -> Shell {
    let mut chosen: Option<String> = None;
    let mut first: Option<String> = None;
    let mut trimmed = false;
    for segment in segments(command) {
        let Some(found) = resolve(&segment.words) else {
            continue;
        };
        trimmed |= found.trimmed || (segment.piped && TRIMMERS.contains(&found.program.as_str()));
        if chosen.is_none() && !SETUP.contains(&found.program.as_str()) {
            chosen = Some(found.program.clone());
        }
        first.get_or_insert(found.program);
    }
    Shell {
        program: chosen.or(first).unwrap_or_default(),
        trimmed,
    }
}

fn resolve(words: &[String]) -> Option<Shell> {
    if words.first().is_some_and(|w| HEADERS.contains(&w.as_str())) {
        return None;
    }
    let mut rest = words;
    while let Some(word) = rest.first() {
        let base = base_name(word);
        if is_assignment(word) || KEYWORDS.contains(&word.as_str()) {
            rest = &rest[1..];
        } else if WRAPPERS.contains(&base) {
            rest = skip_flags(&rest[1..]);
        } else if base == "timeout" {
            rest = skip_flags(&rest[1..]);
            rest = rest.get(1..).unwrap_or_default();
        } else {
            break;
        }
    }
    let first = rest.first()?;
    let base = base_name(first);
    if SHELLS.contains(&base)
        && let Some(script) = script_of(&rest[1..])
    {
        let inner = parse(script);
        if !inner.program.is_empty() {
            return Some(inner);
        }
    }
    Some(Shell {
        program: program_of(base, &rest[1..]),
        trimmed: false,
    })
}

fn program_of(base: &str, args: &[String]) -> String {
    if base != "cargo" {
        return base.to_owned();
    }
    let subcommand = args.iter().find(|a| !a.starts_with('+'));
    match subcommand {
        Some(sub) if sub == "nextest" => "nextest".into(),
        _ => base.to_owned(),
    }
}

fn script_of(args: &[String]) -> Option<&str> {
    let at = args
        .iter()
        .position(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c'))?;
    args.get(at + 1).map(String::as_str)
}

fn skip_flags(words: &[String]) -> &[String] {
    let n = words
        .iter()
        .take_while(|w| w.starts_with('-') || is_assignment(w))
        .count();
    &words[n..]
}

fn base_name(word: &str) -> &str {
    let word = word.trim_start_matches('\\');
    word.rsplit('/').next().unwrap_or(word)
}

fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Default)]
struct Splitter {
    out: Vec<Segment>,
    words: Vec<String>,
    word: String,
    started: bool,
    piped_in: bool,
    heredocs: Vec<(String, bool)>,
}

impl Splitter {
    fn push(&mut self, c: char) {
        self.word.push(c);
        self.started = true;
    }

    fn end_word(&mut self) {
        if self.started {
            self.words.push(std::mem::take(&mut self.word));
            self.started = false;
        }
    }

    fn end_segment(&mut self, piped: bool) {
        self.end_word();
        if !self.words.is_empty() {
            self.out.push(Segment {
                words: std::mem::take(&mut self.words),
                piped: self.piped_in,
            });
        }
        self.piped_in = piped;
    }
}

fn segments(text: &str) -> Vec<Segment> {
    let chars: Vec<char> = text.chars().collect();
    let mut s = Splitter::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        i += match c {
            '\\' => backslash(&mut s, next),
            '\'' => single_quoted(&mut s, &chars, i),
            '"' => double_quoted(&mut s, &chars, i),
            '`' => raw_until(&mut s, &chars, i, '`'),
            '$' if next == Some('(') => parenthesised(&mut s, &chars, i),
            '#' if !s.started => comment(&chars, i),
            ' ' | '\t' | '\r' | '(' | ')' => {
                s.end_word();
                1
            }
            '\n' => {
                s.end_segment(false);
                heredoc_bodies(&mut s, &chars, i + 1) + 1
            }
            ';' => {
                s.end_segment(false);
                1
            }
            '&' => ampersand(&mut s, i.checked_sub(1).map(|p| chars[p]), next),
            '|' => pipe(&mut s, next),
            '<' if next == Some('<') && chars.get(i + 2) != Some(&'<') => {
                heredoc_start(&mut s, &chars, i)
            }
            other => {
                s.push(other);
                1
            }
        };
    }
    s.end_segment(false);
    s.out
}

fn backslash(s: &mut Splitter, next: Option<char>) -> usize {
    match next {
        Some('\n') => 2,
        Some(c) => {
            s.push(c);
            2
        }
        None => 1,
    }
}

fn single_quoted(s: &mut Splitter, chars: &[char], at: usize) -> usize {
    s.started = true;
    let end = chars[at + 1..]
        .iter()
        .position(|c| *c == '\'')
        .map_or(chars.len(), |p| at + 1 + p);
    s.word.extend(&chars[at + 1..end]);
    end + 1 - at
}

fn double_quoted(s: &mut Splitter, chars: &[char], at: usize) -> usize {
    s.started = true;
    let mut i = at + 1;
    while i < chars.len() && chars[i] != '"' {
        if chars[i] == '\\' && i + 1 < chars.len() {
            i += 1;
        }
        s.word.push(chars[i]);
        i += 1;
    }
    i + 1 - at
}

fn raw_until(s: &mut Splitter, chars: &[char], at: usize, close: char) -> usize {
    s.started = true;
    let end = chars[at + 1..]
        .iter()
        .position(|c| *c == close)
        .map_or(chars.len() - 1, |p| at + 1 + p);
    s.word.extend(&chars[at..=end]);
    end + 1 - at
}

fn parenthesised(s: &mut Splitter, chars: &[char], at: usize) -> usize {
    s.started = true;
    let mut depth = 0;
    let mut i = at + 1;
    while i < chars.len() {
        match chars[i] {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let end = i.min(chars.len() - 1);
    s.word.extend(&chars[at..=end]);
    end + 1 - at
}

fn comment(chars: &[char], at: usize) -> usize {
    chars[at..]
        .iter()
        .position(|c| *c == '\n')
        .unwrap_or(chars.len() - at)
}

fn ampersand(s: &mut Splitter, before: Option<char>, next: Option<char>) -> usize {
    if next == Some('&') {
        s.end_segment(false);
        return 2;
    }
    if matches!(before, Some('>' | '<')) || next == Some('>') {
        s.push('&');
        return 1;
    }
    s.end_segment(false);
    1
}

fn pipe(s: &mut Splitter, next: Option<char>) -> usize {
    match next {
        Some('|') => {
            s.end_segment(false);
            2
        }
        Some('&') => {
            s.end_segment(true);
            2
        }
        _ => {
            s.end_segment(true);
            1
        }
    }
}

fn heredoc_start(s: &mut Splitter, chars: &[char], at: usize) -> usize {
    s.end_word();
    let mut i = at + 2;
    let strip = chars.get(i) == Some(&'-');
    if strip {
        i += 1;
    }
    while chars.get(i).is_some_and(|c| *c == ' ' || *c == '\t') {
        i += 1;
    }
    let mut delimiter = String::new();
    while let Some(&c) = chars.get(i) {
        if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')') {
            break;
        }
        if !matches!(c, '\'' | '"' | '\\') {
            delimiter.push(c);
        }
        i += 1;
    }
    s.heredocs.push((delimiter, strip));
    i - at
}

fn heredoc_bodies(s: &mut Splitter, chars: &[char], from: usize) -> usize {
    let mut i = from;
    for (delimiter, strip) in std::mem::take(&mut s.heredocs) {
        while i < chars.len() {
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |p| i + p);
            let line: String = chars[i..end].iter().collect();
            i = (end + 1).min(chars.len());
            let line = if strip {
                line.trim_start_matches('\t')
            } else {
                &line
            };
            if line == delimiter {
                break;
            }
        }
    }
    i - from
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(command: &str, program: &str, trimmed: bool) {
        assert_eq!(
            parse(command),
            Shell {
                program: program.into(),
                trimmed
            },
            "{command}"
        );
    }

    #[test]
    fn a_plain_command_is_its_program() {
        is("cargo build --workspace", "cargo", false);
        is("rg -n 'a|b' crates", "rg", false);
        is("/usr/bin/git status", "git", false);
        is("./scripts/test.sh nested", "test.sh", false);
        is("", "", false);
    }

    #[test]
    fn cargo_nextest_is_nextest() {
        is("cargo nextest run -p x100-core", "nextest", false);
        is("cargo +nightly nextest run", "nextest", false);
        is("cargo test", "cargo", false);
    }

    #[test]
    fn setup_prefixes_do_not_name_the_program() {
        is("cd crates/x && cargo build", "cargo", false);
        is("cd x; ls -la", "ls", false);
        is("export A=1 && cd y && git log", "git", false);
        is("FOO=1 BAR='a b' cargo build", "cargo", false);
        is("cd x", "cd", false);
    }

    #[test]
    fn head_and_tail_after_a_pipe_trim_the_result() {
        is("cargo test 2>&1 | tail -40", "cargo", true);
        is("cd x && git log | head -5", "git", true);
        is("rg foo | sort | head", "rg", true);
        is("tail -f log", "tail", false);
        is("cargo build 2>&1", "cargo", false);
        is("a || b | tail", "a", true);
    }

    #[test]
    fn quotes_and_substitutions_hide_their_operators() {
        is("echo 'a && cargo' | head", "echo", true);
        is("echo \"x | tail\"", "echo", false);
        is("echo $(cargo build | tail -1)", "echo", false);
        is("echo `ls | head`", "echo", false);
        is("cargo build 2>&1 >/dev/null", "cargo", false);
        is("cargo build &> out.txt", "cargo", false);
    }

    #[test]
    fn wrappers_and_shells_are_seen_through() {
        is("env FOO=1 cargo build", "cargo", false);
        is("sudo -n apt install x", "apt", false);
        is("timeout 60 cargo test", "cargo", false);
        is(
            "bash -lc 'cd x && cargo build 2>&1 | tail -5'",
            "cargo",
            true,
        );
        is("/bin/bash -c \"rg foo\"", "rg", false);
        is("time cargo build", "cargo", false);
    }

    #[test]
    fn a_heredoc_body_and_comments_are_not_commands() {
        is("cat <<'EOF' > f.txt\ncargo build\nEOF", "cat", false);
        is("cat <<-EOF\n\tfoo\n\tEOF\ngit status", "cat", false);
        is("# note\ngit status", "git", false);
        is("git status # tail", "git", false);
    }

    #[test]
    fn control_flow_and_subshells_are_seen_through() {
        is("(cd x && make) | tail", "make", true);
        is("if git diff --quiet; then cargo build; fi", "git", false);
        is("for f in a b; do ls $f; done", "ls", false);
        is("cargo build\ncargo test", "cargo", false);
    }

    #[test]
    fn non_ascii_and_unterminated_input_do_not_panic() {
        is("echo 'héllo 日本語' | head", "echo", true);
        is("echo 'unterminated | head", "echo", false);
        is("echo \"open", "echo", false);
        is("echo $(open | head", "echo", false);
        is("cat <<EOF", "cat", false);
        is("\\", "", false);
    }
}
