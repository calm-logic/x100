//! What a tab shows: lines, some of which can be selected. A tab builds its page from the state
//! the client holds each time it is drawn, so what is on screen is that state and nothing older.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use x100_core::id::{ActionId, AgentId, CredentialRef, DriverId, TaskId};

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);
pub const ACCENT: Style = Style::new().fg(Color::Cyan);
pub const GOOD: Style = Style::new().fg(Color::Green);
pub const WARN: Style = Style::new().fg(Color::Yellow);
pub const BAD: Style = Style::new().fg(Color::Red);

/// What a selectable line stands for, and so what a key acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    IdleAgents,
    Agent(AgentId),
    Driver(DriverId),
    Task(TaskId),
    SpecItem {
        spec: x100_core::spec::SpecKind,
        item: String,
    },
    Action(ActionId),
    Lead(AgentId),
    Setting(Setting),
    /// One of the daemon's own settings, on the page for every project.
    DaemonSetting(x100_client::daemon_settings::Field),
    Credential(CredentialRef),
    /// A path given to the project's agents, by the path it shows.
    Grant(std::path::PathBuf),
    Skill(x100_core::memory::SkillRef),
    /// A row of a thread that opens and folds, by its key.
    Fold(String),
    /// A run of a task: Enter opens its thread on the agent's page.
    Run(x100_core::thread::ThreadKey),
    /// A subagent in a thread, by the call that started it: Enter opens its thread.
    Subagent(String),
    /// A change in the history of the team, by the event that made it.
    TeamChange(x100_core::event::Seq),
    /// A line of a merge's diff, by its file and its number in the merge, or for a line the
    /// merge removes, its number before it.
    Line {
        file: String,
        line: u32,
        removed: bool,
    },
    /// The row under a line of a merge's diff too long to show at once: Enter shows it all.
    WholeLine {
        file: String,
        line: u32,
        removed: bool,
    },
}

/// A control in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Setting {
    AskMeAbout,
    Budget,
    /// Remote GitHub repository sync (auto-pull and push; creates private repo on first enable).
    RemoteRepo,
    /// Whether the chief applies its reflections' team changes itself.
    ReshapeTeam,
    /// One of the triggers on which the chief reflects by itself.
    Reflect(x100_core::signal::AutoTrigger),
    ReflectEvery,
    Allow(x100_core::id::HarnessId),
    DecisionModel,
    ReflectNow,
    HomeboxLocal,
    HomeboxAddress,
    GitHub(x100_proto::GitHubMethod),
    GitLab,
    Disconnect(x100_proto::Integration),
    /// Link the project to the Homebox project of this repository, `owner/name`.
    LinkHomebox(String),
    UnlinkHomebox,
    Deploy,
    /// Set the objective, or change the one in force.
    Objective,
    ClearObjective,
    /// Which merges wait for the builder's review.
    MergeReview,
    /// Set the check command, or change the one in force.
    Check,
    /// Which merges the check gates: every merge, or the merge into main alone.
    CheckGates,
    ClearCheck,
    EnvironmentHttp(x100_core::id::EnvironmentId),
    /// What the project's sandboxes show read-only, then their variables, then the build room.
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
    /// What the page is of, for a page that follows its end: a reader paged up in one page keeps
    /// the place when more lines come, and each page keeps its own place.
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

    /// Words wrapped to `width`, each line indented by `indent`.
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

    /// The plain text of every line, for a test or a script.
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

/// A line of spans.
pub fn spans(parts: Vec<Span<'static>>) -> Line<'static> {
    Line::from(parts)
}

pub fn span(text: impl Into<String>, style: Style) -> Span<'static> {
    Span::styled(text.into(), style)
}

/// Words wrapped to `width` columns; a line break in the text stays one.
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

/// Cuts `s` to `width` columns, ending in an ellipsis if it was longer.
pub fn clip(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(width.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// `s` padded or cut to exactly `width` columns.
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
