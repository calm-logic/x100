use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use x100_core::id::{CredentialRef, TaskId};
use x100_core::run::Lease;

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
pub const ACCENT: Style = Style::new().fg(Color::Cyan);
pub const LINK: Style = Style::new()
    .fg(Color::LightBlue)
    .add_modifier(Modifier::UNDERLINED);
pub const GOOD: Style = Style::new().fg(Color::Green);
pub const WARN: Style = Style::new().fg(Color::Yellow);
pub const BAD: Style = Style::new().fg(Color::Red);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Preview,
    Lease(Lease),
    Task(TaskId),
    SpecFile(String),
    SpecLink(x100_core::spec::SpecLink),
    Setting(Setting),
    DaemonSetting(x100_client::daemon_settings::Field),
    Credential(CredentialRef),
    Grant(std::path::PathBuf),
    Fold(String),
    Toggle(Vec<String>),
    Message(String),
    Run(x100_core::thread::ThreadKey),
    Subagent(String),
    Card(Box<x100_core::fold::Waiting>),
    Line {
        file: String,
        line: u32,
        removed: bool,
    },
    WholeLine {
        file: String,
        line: u32,
        removed: bool,
    },
    File(crate::files::FileAt),
    FileLine(u32),
    FileMore,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    AskMeAbout,
    RemoteRepo,
    Specs,
    CodeMode,
    Effort,
    MaxDelegationDepth,
    MaxOpenChildren,
    ReflectAfterAccepted,
    ReflectEvery,
    Allow(x100_core::id::HarnessId),
    DecisionModel,
    ReflectNow,
    HomeboxLocal,
    HomeboxAddress,
    GitHub(x100_proto::GitHubMethod),
    GitLab,
    Disconnect(x100_proto::Integration),
    LinkHomebox(String),
    UnlinkHomebox,
    Deploy,
    MergeReview,
    AgentsReview,
    Check,
    ClearCheck,
    EnvironmentHttp(x100_core::id::EnvironmentId),
    Sandbox,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub line: Line<'static>,
    pub target: Option<Target>,
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub items: Vec<Item>,
    pub anchor: Option<String>,
}

impl Page {
    pub fn new() -> Page {
        Page::default()
    }

    pub fn line(&mut self, line: impl Into<Line<'static>>) -> &mut Self {
        self.items.push(Item {
            line: line.into(),
            target: None,
        });
        self
    }

    pub fn text(&mut self, text: impl Into<String>) -> &mut Self {
        self.line(Line::raw(text.into()))
    }

    pub fn styled(&mut self, text: impl Into<String>, style: Style) -> &mut Self {
        self.line(Line::styled(text.into(), style))
    }

    pub fn blank(&mut self) -> &mut Self {
        self.text("")
    }

    pub fn heading(&mut self, text: &str) -> &mut Self {
        self.styled(text.to_uppercase(), DIM)
    }

    pub fn row(&mut self, line: impl Into<Line<'static>>, target: Target) -> &mut Self {
        self.items.push(Item {
            line: line.into(),
            target: Some(target),
        });
        self
    }

    pub fn paragraph(&mut self, text: &str, indent: &str, width: usize) -> &mut Self {
        for l in wrap(text, width.saturating_sub(indent.chars().count()).max(8)) {
            self.text(format!("{indent}{l}"));
        }
        self
    }

    pub fn targets(&self) -> Vec<(usize, &Target)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| it.target.as_ref().map(|t| (i, t)))
            .collect()
    }

    pub fn plain(&self) -> String {
        self.items
            .iter()
            .map(|i| {
                i.line
                    .spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

pub fn spans(parts: Vec<Span<'static>>) -> Line<'static> {
    Line::from(parts)
}

pub fn span(text: impl Into<String>, style: Style) -> Span<'static> {
    Span::styled(text.into(), style)
}

pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.replace('\r', "").split('\n') {
        let mut line = String::new();
        let mut len = 0;
        for word in raw.split(' ') {
            let mut word = word.to_owned();
            let mut w = word.chars().count();
            while w > width {
                if len > 0 {
                    out.push(std::mem::take(&mut line));
                    len = 0;
                }
                let head: String = word.chars().take(width).collect();
                word = word.chars().skip(width).collect();
                w -= width;
                out.push(head);
            }
            if len > 0 && len + 1 + w > width {
                out.push(std::mem::take(&mut line));
                len = 0;
            }
            if len > 0 {
                line.push(' ');
                len += 1;
            }
            line.push_str(&word);
            len += w;
        }
        out.push(line);
    }
    out
}

pub fn clip(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(width.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

pub fn cell(s: &str, width: usize) -> String {
    let c = clip(s, width);
    let pad = width.saturating_sub(c.chars().count());
    format!("{c}{}", " ".repeat(pad))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_on_words_and_breaks_long_ones() {
        assert_eq!(wrap("aa bb cc", 5), ["aa bb", "cc"]);
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("a\nb", 9), ["a", "b"]);
    }
}
