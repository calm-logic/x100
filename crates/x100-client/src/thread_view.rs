use x100_core::effort::Effort;
use x100_core::event::Seq;
use x100_core::fold::ProjectState;
use x100_core::run::{Lease, LeaseStart};
use x100_core::thread::{
    ActionBlock, Block, InputKind, Partial, Stamp, Step, Subagent, ThreadInfo, ThreadKey, Tool,
    TurnEnd, View,
};
use x100_core::time::Timestamp;
use x100_proto::FileFrom;

use crate::words;

mod fold;
mod group;
mod notices;
mod runs;

pub use fold::{Fold, folded, folded_with_media, stands_alone, summary};

pub use group::{
    Edit, FileRead, Group, Kind, Part, activity_label, call_input, call_line, call_output,
    clip_chars, display_output, first_line, is_parked, kind, notable, one_line, outcome_line,
    parked_words,
};
pub use notices::{Notices, coalesced};
pub(crate) use runs::run_title;
pub use runs::{
    Header, Runs, SubState, action_line, header, is_active, is_work, live, number, partial_words,
    run_state, runs, step_words, sub_elapsed, sub_state, sub_title, waiting_on,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub after: Seq,
    pub key: String,
    pub item: Item,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Input {
        kind: InputKind,
        at: Timestamp,
        text: String,
    },
    Message {
        from: FileFrom,
        at: Timestamp,
        text: String,
    },
    Group(Group),
    Delegated(Tool, Option<ThreadKey>),
    Subagent(Subagent),
    Action(ActionBlock),
    RunBoundary {
        at: Option<Timestamp>,
        title: String,
        start: RunStart,
    },
    Posted(Posted),
    Need(x100_core::need::Need),
    Separator(Stamp, Separator),
    Pack(Timestamp, usize),
    Notices(Notices),
    Fold(Fold),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStart {
    New,
    Woken,
    Handoff,
    Resumed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Separator {
    TurnFailed(String),
    TurnInterrupted,
    ConnectionStarted {
        first: bool,
        model: String,
    },
    ModelChanged {
        model: String,
        effort: Option<Effort>,
    },
    Handoff {
        from: String,
        to: String,
    },
    Compaction(Option<String>),
    Warning(String),
    Error(String),
    CaptureGap(Partial),
}

impl Separator {
    pub fn words(&self, turn: Option<u32>) -> String {
        let n = turn.map_or(String::new(), |n| format!(" {n}"));
        match self {
            Separator::TurnFailed(detail) => {
                format!("Turn{n} failed: {}", one_line(detail, 160))
            }
            Separator::TurnInterrupted => format!("Turn{n} interrupted"),
            Separator::ConnectionStarted { first: true, model } => {
                format!("The agent's first connection, on {model}")
            }
            Separator::ConnectionStarted {
                first: false,
                model,
            } => format!("A new connection took over, on {model}"),
            Separator::ModelChanged {
                model,
                effort: Some(effort),
            } => format!(
                "The model changed to {model} at {} effort",
                words::effort(*effort)
            ),
            Separator::ModelChanged {
                model,
                effort: None,
            } => format!("The model changed to {model}"),
            Separator::Handoff { from, to } => format!("Model handoff · {from} → {to}"),
            Separator::Compaction(Some(detail)) => {
                format!("Compacted: {}", one_line(detail, 160))
            }
            Separator::Compaction(None) => "Context compacted".into(),
            Separator::Warning(text) => format!("Warning: {}", one_line(text, 160)),
            Separator::Error(text) => format!("Error: {}", one_line(text, 160)),
            Separator::CaptureGap(why) => {
                format!("Capture gap: {}", partial_words(std::slice::from_ref(why)))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub from: FileFrom,
    pub by: By,
    pub at: Timestamp,
    pub text: String,
    pub files: Vec<x100_core::file::FileRef>,
    pub question: Option<x100_core::id::MessageId>,
    pub answered: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    Builder,
    Thread,
    X100,
    Named(String),
}

impl Posted {
    pub fn label(&self) -> Option<&str> {
        match &self.by {
            By::Named(name) => Some(name),
            By::X100 => Some("x100"),
            By::Builder | By::Thread => None,
        }
    }

    pub fn builder(&self) -> bool {
        self.by == By::Builder
    }
}

impl Item {
    pub fn is_open_need(&self) -> bool {
        matches!(self, Self::Need(need) if need.is_open())
    }

    pub fn at(&self) -> Option<Timestamp> {
        match self {
            Self::Input { at, .. } | Self::Message { at, .. } | Self::Pack(at, _) => Some(*at),
            Self::Posted(msg) => Some(msg.at),
            Self::Need(need) => Some(need.waiting.since),
            Self::Group(g) => g.parts.first().map(Part::at),
            Self::Delegated(t, _) => Some(t.at),
            Self::Subagent(s) => Some(s.at),
            Self::Action(a) => Some(a.at),
            Self::Separator(at, _) => Some(at.at),
            Self::RunBoundary { at, .. } => *at,
            Self::Notices(n) => n.rows().iter().find_map(|row| row.item.at()),
            Self::Fold(f) => f.at,
        }
    }
}

pub fn input_words(kind: InputKind, text: &str) -> String {
    match kind {
        InputKind::InitialContext => "Initial context".to_owned(),
        InputKind::Steer => format!("Steering · {}", first_line(text)),
        _ => format!("Input · {}", first_line(text)),
    }
}

pub fn pack_words(chars: usize) -> String {
    format!("System prompt · {chars} characters")
}

pub fn plain(text: &str) -> String {
    strip_ansi_escapes::strip_str(text)
}

pub fn enrich_posted(project: &ProjectState, shown: &mut [Shown]) {
    for row in shown.iter_mut() {
        let Item::Posted(post) = &mut row.item else {
            continue;
        };
        if let Some(id_str) = row.key.rsplit_once(MESSAGE).map(|(_, rest)| rest)
            && let Ok(id) = id_str.parse::<x100_core::id::MessageId>()
            && let Some(m) = project.message(id)
        {
            post.text = crate::questions::display(&m.message);
            if m.message.route == x100_core::message::Route::DaemonToBuilder
                && m.message.thread == Some(id)
                && let Some((header, note)) = m.message.body.split_once("\n\n")
                && let Some((title, author)) = header.split_once("\nFrom ")
                && let Some((name, agent)) = author.rsplit_once(" (")
                && agent
                    .strip_suffix(')')
                    .is_some_and(|id| id.parse::<x100_core::id::AgentId>().is_ok())
            {
                post.by = By::Named(format!("{title} · {name}"));
                post.text = note.to_owned();
            }
            post.files = m
                .message
                .attachments
                .iter()
                .filter_map(|id| project.file(*id).map(|r| r.file.clone()))
                .collect();
            post.question =
                (m.message.is_builder_question() && m.reply.is_none()).then_some(m.message.id);
            post.answered = m
                .reply
                .filter(|_| m.message.is_builder_question())
                .and_then(|reply| project.message(reply))
                .map(|r| {
                    r.message
                        .body
                        .strip_prefix(crate::questions::FREE_FORM)
                        .unwrap_or(&r.message.body)
                        .to_owned()
                });
        }
    }
}

pub fn interleave_conversation(
    run_rows: Vec<Shown>,
    lead: &View,
    project: &ProjectState,
    older_unread: bool,
    target: x100_core::message::ChatTarget,
) -> Vec<Shown> {
    use x100_core::message::ChatTarget;
    let defer_older_posts = older_unread && !project.has_multiple_conversations();
    let mut rows = interleave_lead_chat(run_rows, lead, project, defer_older_posts);
    let fork = project.fork_point(target);
    let entries = project
        .chat()
        .iter()
        .map(|entry| {
            let (key, origin) = match entry.item {
                x100_core::fold::ChatItem::Message(id) => {
                    (format!("{MESSAGE}{id}"), project.message_target(id))
                }
                x100_core::fold::ChatItem::Report { task, .. } => {
                    (format!("report:{}", entry.seq.0), project.task_target(task))
                }
            };
            (key, (entry.seq, origin))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let held_back: std::collections::HashSet<_> = project
        .chat()
        .iter()
        .filter(|entry| project.is_held_back(entry))
        .map(|entry| format!("report:{}", entry.seq.0))
        .collect();
    let mut before = true;
    rows.retain_mut(|row| {
        if held_back.contains(&row.key) {
            return false;
        }
        if row.item.is_open_need() {
            return true;
        }
        if fork.is_some_and(|point| point.key == row.key) {
            before = false;
        }
        let (seq, origin) = entries.get(&row.key).copied().unwrap_or_else(|| {
            (
                row.after,
                ChatTarget::from(project.lead_thread_at(row.after)),
            )
        });
        if origin == target {
            if fork.is_some()
                && let Item::Posted(post) = &mut row.item
                && post.by == By::X100
                && row.key == format!("{MESSAGE}{}", project.conversation_root(target).unwrap())
            {
                post.by = By::Thread;
            }
            return true;
        }
        if fork.is_none() || !project.conversation_contains(target, origin, seq) {
            return false;
        }
        match &mut row.item {
            Item::Posted(post) => {
                post.question = None;
                post.answered = None;
                true
            }
            Item::Message { .. } => before || fork.is_some_and(|point| point.key == row.key),
            _ => false,
        }
    });
    if let Some(point) = fork
        && let Some(text) = &point.narration
        && !rows.iter().any(|r| r.key == point.key)
        && let Some(i) = rows.iter().position(|r| {
            r.key == format!("{MESSAGE}{}", project.conversation_root(target).unwrap())
        })
        && let Some(at) = rows[i].item.at()
    {
        rows.insert(
            i,
            Shown {
                after: point.through,
                key: point.key.clone(),
                item: Item::Message {
                    at,
                    text: text.clone(),
                    from: FileFrom::Main,
                },
            },
        );
    }
    rows
}

pub fn interleave_lead_chat(
    mut run_rows: Vec<Shown>,
    lead: &View,
    project: &ProjectState,
    older_unread: bool,
) -> Vec<Shown> {
    let mut posts = items(lead);
    enrich_posted(project, &mut posts);
    if older_unread {
        let floor = run_rows.iter().map(|row| row.after).min();
        posts.retain(|post| floor.is_none_or(|f| post.after >= f) || post.item.is_open_need());
    }
    let visible: std::collections::HashSet<_> = posts
        .iter()
        .filter_map(|post| post.key.strip_prefix(MESSAGE))
        .collect();
    run_rows.retain_mut(|row| {
        let Item::Input { text, .. } = &mut row.item else {
            return true;
        };
        let divider = "\n\n---\n\n";
        let mut duplicate = false;
        let kept = text
            .split(divider)
            .filter(|part| {
                let mut lines = part.lines();
                if lines.next() == Some("A message from the builder.")
                    && lines
                        .next()
                        .and_then(|l| l.strip_prefix("Message: "))
                        .is_some_and(|id| visible.contains(id.trim()))
                {
                    duplicate = true;
                    return false;
                }
                true
            })
            .collect::<Vec<_>>();
        if !duplicate {
            return true;
        }
        if kept.iter().all(|part| {
            part.starts_with("Current project conversation") || part.starts_with("Current task: ")
        }) {
            return false;
        }
        *text = kept.join(divider);
        true
    });
    posts.sort_by_key(|row| row.after);
    for row in &mut run_rows {
        match &mut row.item {
            Item::Message { from, .. } => *from = FileFrom::Main,
            Item::Posted(post) => post.from = FileFrom::Main,
            _ => {}
        }
    }
    let written = draw_messages_where_written(&mut run_rows, &posts, lead, project);
    run_rows.retain(|row| {
        !matches!(row.item, Item::Message { .. }) || project.shows_narration(row.after)
    });
    let mut merged = Vec::new();
    for post in posts {
        if written.contains(&post.key) {
            let own = run_rows.iter().position(|row| row.key == post.key);
            merged.extend(run_rows.drain(..own.map_or(0, |i| i + 1)));
            continue;
        }
        let before = run_rows
            .iter()
            .take_while(|row| row.after < post.after)
            .count();
        merged.extend(run_rows.drain(..before));
        merged.push(post);
    }
    merged.extend(run_rows);
    merged
}

fn draw_messages_where_written(
    run_rows: &mut Vec<Shown>,
    posts: &[Shown],
    lead: &View,
    project: &ProjectState,
) -> Vec<String> {
    let mut drawn = Vec::new();
    let Some(agent) = project.project().map(|p| p.lead) else {
        return drawn;
    };
    for block in &lead.blocks {
        let Block::LeadMessage {
            message,
            written: Some(written),
            ..
        } = block
        else {
            continue;
        };
        let Some(post) = posts
            .iter()
            .find(|p| p.key == format!("{MESSAGE}{message}"))
        else {
            continue;
        };
        let thread = ThreadKey::run(agent, written.run);
        let keys: Vec<String> = written
            .items
            .iter()
            .map(|item| format!("{thread}:{TEXT}{item}"))
            .collect();
        let Some(last) = run_rows.iter().rposition(|row| keys.contains(&row.key)) else {
            continue;
        };
        run_rows[last] = post.clone();
        run_rows.retain(|row| !keys.contains(&row.key));
        drawn.push(post.key.clone());
    }
    drawn
}

pub async fn read_agent_items(
    client: &crate::Client,
    project: x100_core::id::ProjectId,
    agent: x100_core::id::AgentId,
) -> Result<Vec<x100_core::thread::ThreadItem>, crate::ClientError> {
    let listed = client
        .request(x100_proto::ListThreads {
            project,
            agent: Some(agent),
            task: None,
        })
        .await?;
    let mut threads = Vec::new();
    for info in listed.threads {
        let mut rows = Vec::new();
        let mut after = None;
        loop {
            let page = client
                .request(x100_proto::ReadThread {
                    project,
                    thread: x100_core::thread::ThreadAddress::Run(info.key.clone()),
                    after,
                    limit: 500,
                })
                .await?;
            rows.extend(page.slice.rows);
            if !page.slice.more {
                break;
            }
            after = page.slice.cursor;
        }
        threads.push(rows);
    }
    Ok(in_thread_order(threads))
}

fn in_thread_order(
    threads: Vec<Vec<x100_core::thread::ThreadItem>>,
) -> Vec<x100_core::thread::ThreadItem> {
    let mut threads: Vec<_> = threads
        .into_iter()
        .map(std::collections::VecDeque::from)
        .collect();
    let mut rows = Vec::new();
    while let Some(next) = threads
        .iter_mut()
        .filter(|t| !t.is_empty())
        .min_by_key(|t| t[0].after)
    {
        rows.extend(next.pop_front());
    }
    rows
}

pub async fn read_run(
    client: &crate::Client,
    project: x100_core::id::ProjectId,
    thread: &ThreadKey,
) -> Result<View, crate::ClientError> {
    let mut view = View::default();
    let mut after = Default::default();
    loop {
        let page = client
            .request(x100_proto::ReadThread {
                project,
                thread: x100_core::thread::ThreadAddress::Run(thread.clone()),
                after,
                limit: 128,
            })
            .await?;
        for row in page.slice.rows {
            view.push(row);
        }
        if !page.slice.more {
            return Ok(view);
        }
        after = page.slice.cursor;
    }
}

const SUBAGENT: &str = "subagent:";
const TEXT: &str = "text:";
const MESSAGE: &str = "message:";

pub fn subagent_call(row: &str) -> Option<&str> {
    row.split_once(SUBAGENT).map(|(_, call)| call)
}

pub fn run_items(project: &ProjectState, info: &ThreadInfo, view: &View) -> Vec<Shown> {
    let first = project.lease(Lease::first(info.key.run));
    let start = match first.map(|d| &d.grant.why) {
        Some(LeaseStart::Wake) => RunStart::Woken,
        Some(LeaseStart::Handoff(_)) => RunStart::Handoff,
        Some(LeaseStart::Resumed { .. }) => RunStart::Resumed,
        _ => RunStart::New,
    };
    let mut title = match start {
        RunStart::Woken => "Woken by its inbox".into(),
        RunStart::Handoff => "Connection handoff".into(),
        RunStart::Resumed => "Session resumed".into(),
        RunStart::New => run_title(project, info),
    };
    if let Some(at) = info.started {
        title.push_str(" · ");
        title.push_str(&words::moment(at));
    }
    let mut own = run_origin(
        items_with_models(view, |lease| {
            let d = project.lease(lease)?;
            (d.run.agent == info.key.agent
                && d.turns > 0
                && (d.run.id == info.key.run
                    || project.is_lead(d.run.agent)
                        && d.run.purpose != x100_core::run::RunPurpose::Review
                        && first.is_some_and(|current| {
                            current.run.purpose != x100_core::run::RunPurpose::Review
                        })))
            .then(|| d.grant.model.0.clone())
        }),
        &info.key,
    );
    if !info.key.is_child() && !project.is_lead(info.key.agent) {
        let mut sent = project
            .messages()
            .filter_map(|record| {
                let (run, after) = record.delivered?;
                (run == info.key.run).then_some((after, record))
            })
            .collect::<Vec<_>>();
        sent.sort_by_key(|(seq, record)| (*seq, record.message.id));
        for (after, record) in sent.into_iter().rev() {
            let pos = own
                .iter()
                .position(|row| row.after >= after)
                .unwrap_or(own.len());
            own.insert(
                pos,
                Shown {
                    after,
                    key: format!("{MESSAGE}{}", record.message.id),
                    item: Item::Posted(Posted {
                        from: FileFrom::Run {
                            agent: info.key.agent,
                            run: info.key.run,
                        },
                        by: By::Builder,
                        at: record.at,
                        text: String::new(),
                        files: Vec::new(),
                        question: None,
                        answered: None,
                    }),
                },
            );
        }
    }
    enrich_posted(project, &mut own);
    let head = project.seq().unwrap_or_default();
    let mut rows = vec![Shown {
        after: own.first().map_or(head, |row| row.after),
        key: format!("{}:boundary", info.key),
        item: Item::RunBoundary {
            at: info.started,
            title,
            start,
        },
    }];
    rows.extend(own.into_iter().map(|mut row| {
        row.key = format!("{}:{}", info.key, row.key);
        row
    }));
    rows
}

pub fn items_for_run(view: &View, key: &ThreadKey) -> Vec<Shown> {
    run_origin(items(view), key)
}

fn run_origin(mut rows: Vec<Shown>, key: &ThreadKey) -> Vec<Shown> {
    let origin = FileFrom::Run {
        agent: key.agent,
        run: key.run,
    };
    for row in &mut rows {
        match &mut row.item {
            Item::Group(group) => group.from = origin,
            Item::Message { from, .. } => *from = origin,
            Item::Posted(post) => post.from = origin,
            _ => {}
        }
    }
    rows
}

pub fn items(view: &View) -> Vec<Shown> {
    items_with_models(view, |_| None)
}

fn items_with_models(view: &View, previous: impl Fn(Lease) -> Option<String>) -> Vec<Shown> {
    let mut current: Option<String> = None;
    let mut connecting: Option<(Option<String>, String)> = None;
    let mut out: Vec<Shown> = Vec::new();
    let mut thoughts = 0usize;
    for (index, (block, after)) in view
        .blocks
        .iter()
        .zip(view.after.iter().copied())
        .enumerate()
    {
        match block {
            Block::Tool(t) if t.spawns() => {
                if view.subagent_of(&t.call).is_none() {
                    out.push(Shown {
                        after,
                        key: format!("delegated:{}", t.call),
                        item: Item::Delegated(t.clone(), None),
                    });
                }
            }
            Block::Tool(t) if shown_as_its_command(t) => {}
            Block::Tool(t) => match delegated_run(t) {
                Some(run) => out.push(Shown {
                    after,
                    key: format!("delegated:{}", t.call),
                    item: Item::Delegated(t.clone(), Some(run)),
                }),
                None => work(
                    &mut out,
                    after,
                    Part::Call {
                        tool: t.clone(),
                        outcome: None,
                    },
                ),
            },
            Block::Thinking(at, text) => {
                thoughts += 1;
                work(
                    &mut out,
                    after,
                    Part::Thinking {
                        at: at.at,
                        n: thoughts,
                        text: text.clone(),
                    },
                );
            }
            Block::Action(a) if notable(a) => out.push(Shown {
                after,
                key: format!("action:{}", a.action),
                item: Item::Action(a.clone()),
            }),
            Block::Action(a) if a.brief.text.starts_with("env_http ") => work(
                &mut out,
                after,
                Part::Call {
                    tool: http_call(a),
                    outcome: None,
                },
            ),
            Block::Action(a) if ran_remotely(view, a) => {}
            Block::Action(a) => work(&mut out, after, Part::Outcome(a.clone())),
            Block::Pack(at, text) => out.push(Shown {
                after,
                key: format!("pack:{index}:{}", at.at.as_millis()),
                item: Item::Pack(at.at, text.chars().count()),
            }),
            Block::Input(at, kind, text, _) => out.push(Shown {
                after,
                key: format!("input:{}:{}", at.at.as_millis(), out.len()),
                item: Item::Input {
                    kind: *kind,
                    at: at.at,
                    text: text.clone(),
                },
            }),
            Block::Text { at, item, text } => out.push(Shown {
                after,
                key: format!("{TEXT}{item}"),
                item: Item::Message {
                    from: FileFrom::Main,
                    at: at.at,
                    text: text.clone(),
                },
            }),
            Block::Subagent(s) => out.push(Shown {
                after,
                key: format!("{SUBAGENT}{}", s.call),
                item: Item::Subagent(s.clone()),
            }),
            Block::Compaction(at, detail) => {
                out.push(separator(
                    after,
                    at,
                    Separator::Compaction(detail.clone()),
                    out.len(),
                ));
            }
            Block::Warning(at, text) => {
                out.push(separator(
                    after,
                    at,
                    Separator::Warning(plain(text)),
                    out.len(),
                ));
            }
            Block::Error(at, text) => {
                out.push(separator(
                    after,
                    at,
                    Separator::Error(plain(text)),
                    out.len(),
                ));
            }
            Block::CaptureGap(at, why) => {
                out.push(separator(
                    after,
                    at,
                    Separator::CaptureGap(why.clone()),
                    out.len(),
                ));
            }
            Block::TurnStarted(at) => {
                if let Some((from, model)) = connecting.take() {
                    if let Some(from) = from.filter(|old| old != &model) {
                        out.push(separator(
                            after,
                            at,
                            Separator::Handoff {
                                from,
                                to: model.clone(),
                            },
                            out.len(),
                        ));
                    }
                    current = Some(model);
                }
            }
            Block::TurnEnded(_, TurnEnd::Completed) => {}
            Block::TurnEnded(at, TurnEnd::Failed { detail }) => {
                out.push(separator(
                    after,
                    at,
                    Separator::TurnFailed(plain(detail)),
                    out.len(),
                ));
            }
            Block::TurnEnded(at, TurnEnd::Interrupted) => {
                out.push(separator(after, at, Separator::TurnInterrupted, out.len()));
            }
            Block::ConnectionStarted(at, from, model) => {
                let old = current.clone().or_else(|| from.and_then(&previous));
                connecting = Some((old, model.clone()));
                out.push(separator(
                    after,
                    at,
                    Separator::ConnectionStarted {
                        first: from.is_none(),
                        model: model.clone(),
                    },
                    out.len(),
                ));
            }
            Block::ModelChanged(at, model, effort) => {
                if let Some((_, requested)) = &mut connecting {
                    requested.clone_from(model);
                    continue;
                }
                let change = match current.replace(model.clone()) {
                    Some(from) if from != *model => Separator::Handoff {
                        from,
                        to: model.clone(),
                    },
                    _ => Separator::ModelChanged {
                        model: model.clone(),
                        effort: *effort,
                    },
                };
                out.push(separator(after, at, change, out.len()));
            }
            Block::LeadMessage {
                at,
                message,
                route,
                text,
                written,
                ..
            } => {
                let by = match route {
                    x100_core::message::Route::BuilderToLead
                    | x100_core::message::Route::BuilderToAgent { .. } => By::Builder,
                    x100_core::message::Route::LeadToBuilder => By::Thread,
                    _ => By::X100,
                };
                out.push(Shown {
                    after: written.as_ref().map_or(after, |w| w.after),
                    key: format!("{MESSAGE}{message}"),
                    item: Item::Posted(Posted {
                        from: FileFrom::Main,
                        by,
                        at: *at,
                        text: text.clone(),
                        files: Vec::new(),
                        question: None,
                        answered: None,
                    }),
                });
            }
            Block::LeadReport {
                at, seq, summary, ..
            } => out.push(Shown {
                after,
                key: format!("report:{}", seq.0),
                item: Item::Posted(Posted {
                    from: FileFrom::Main,
                    by: By::Thread,
                    at: *at,
                    text: summary.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
            Block::CannotSee {
                at,
                task,
                run,
                what,
            } => out.push(Shown {
                after,
                key: format!("cannot_see:{run}:{}", at.as_millis()),
                item: Item::Posted(Posted {
                    from: FileFrom::Main,
                    by: By::Named(format!("Review run of {task}, which cannot see the work")),
                    at: *at,
                    text: what.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
            Block::Need { item, need } => out.push(Shown {
                after,
                key: item.clone(),
                item: Item::Need(need.clone()),
            }),
            Block::Post {
                at,
                author,
                comment,
                text,
                ..
            } => out.push(Shown {
                after,
                key: format!("comment:{comment}"),
                item: Item::Posted(Posted {
                    from: FileFrom::Main,
                    by: By::Named(author.clone()),
                    at: *at,
                    text: text.clone(),
                    files: Vec::new(),
                    question: None,
                    answered: None,
                }),
            }),
        }
    }
    for row in &mut out {
        if let Item::Group(g) = &mut row.item {
            g.attach_outcomes();
        }
    }
    out
}

fn work(out: &mut Vec<Shown>, after: Seq, part: Part) {
    if let Some(Shown {
        item: Item::Group(g),
        ..
    }) = out.last_mut()
    {
        g.parts.push(part);
        return;
    }
    out.push(Shown {
        after,
        key: format!("work:{}", part.key()),
        item: Item::Group(Group {
            parts: vec![part],
            from: FileFrom::Main,
        }),
    });
}

fn shown_as_its_command(tool: &Tool) -> bool {
    let remote = group::short_name(&tool.name) == "remote_run";
    remote && !matches!(tool.result, Some((_, true)))
}

fn ran_remotely(view: &View, action: &ActionBlock) -> bool {
    let id = action.action.to_string();
    action.brief.text.starts_with("remote_run ")
        && view
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Tool(t) if t.call == id))
}

fn http_call(a: &ActionBlock) -> Tool {
    let evidence = a.steps.iter().rev().find_map(|(_, step)| match step {
        Step::EnvironmentHttp(e) => Some(e.as_ref()),
        _ => None,
    });
    let input = evidence
        .and_then(|e| e.request.as_ref())
        .and_then(|request| serde_json::to_value(request).ok())
        .unwrap_or_else(|| serde_json::json!({"operation_id": a.action}));
    let result = evidence.map(|e| {
        (
            serde_json::to_string_pretty(e).expect("HTTP evidence serializes"),
            e.status != x100_core::environment::http::HttpStatus::Answered,
        )
    });
    Tool {
        at: a.at,
        turn: None,
        call: a.action.to_string(),
        name: "env_http".into(),
        input,
        live: if result.is_none() {
            step_words(a.standing())
        } else {
            String::new()
        },
        result,
    }
}

fn separator(after: Seq, at: &Stamp, what: Separator, n: usize) -> Shown {
    Shown {
        after,
        key: format!("separator:{n}"),
        item: Item::Separator(at.clone(), what),
    }
}

pub fn delegated_run(tool: &Tool) -> Option<ThreadKey> {
    if tool.name.rsplit("__").next() != Some("delegate") {
        return None;
    }
    let (output, false) = tool.result.as_ref()? else {
        return None;
    };
    let reply: serde_json::Value = serde_json::from_str(output).ok()?;
    let agent = reply.get("agent")?.as_str()?.parse().ok()?;
    let run = reply.get("run")?.as_str()?.parse().ok()?;
    Some(ThreadKey::run(agent, run))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod view_tests;

#[cfg(test)]
mod post_order_tests;

#[cfg(test)]
mod fold_tests;
