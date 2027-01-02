use std::collections::HashMap;
use std::fmt::Write as _;

use x100_client::roadmap::{self, Folding, Roadmap, Thread, What};
use x100_client::waiting;
use x100_client::wording::Names;
use x100_client::{daemon_settings, output_log, review, words};
use x100_core::comment::Target;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{ChatItem, DaemonState, Key, ProjectState, Stuck, Waiting, WaitingKind};
use x100_core::id::{FileId, ProjectId, TaskId};
use x100_core::message::{ChatTarget, Route};
use x100_core::party::Party;
use x100_core::spec::{SpecList, SpecText};
use x100_core::task_search::{self, TaskStatus};
use x100_proto::{ProjectSummary, Snapshot};

fn block(text: &str) -> String {
    text.trim_end().replace('\n', "\n    ")
}

fn count(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

fn clip(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

fn party(p: &ProjectState, by: Party) -> String {
    match by {
        Party::Builder => "You".into(),
        Party::Agent(a) => p.name_of(a),
    }
}

pub fn task_code(p: &ProjectState, task: TaskId) -> String {
    let n = roadmap::task_numbers(p).get(&task).copied().unwrap_or(0);
    roadmap::task_code(n)
}

fn task_named(p: &ProjectState, task: TaskId) -> String {
    p.task(task).map_or_else(
        || task.to_string(),
        |t| {
            format!(
                "{} \u{201c}{}\u{201d} ({task})",
                task_code(p, task),
                t.task.title
            )
        },
    )
}

fn names<'a>(
    p: &'a ProjectState,
    d: &'a DaemonState,
    files: &'a HashMap<FileId, String>,
) -> Names<'a> {
    Names {
        project: p,
        daemon: d,
        files,
    }
}

pub fn projects(listed: &[ProjectSummary]) -> String {
    if listed.is_empty() {
        return "No projects yet. Start one with `new_project`.".into();
    }
    let mut out = String::new();
    for p in listed {
        let folder = p.dir.as_deref().unwrap_or("no folder yet");
        let state = if p.paused {
            "paused"
        } else if p.live {
            "live"
        } else {
            "idle"
        };
        let _ = writeln!(
            out,
            "{}  {}  · folder {folder} · {} · {state} · {} waiting for you",
            p.project,
            words::listed_name(p),
            words::agents(p.agents as usize),
            p.waiting,
        );
    }
    out
}

pub fn lead(p: &ProjectState) -> String {
    let Some(lead) = p.project().map(|x| x.lead) else {
        return "The project lead is not there yet.".into();
    };
    let Some(a) = p.agent(lead) else {
        return "The project lead is not there yet.".into();
    };
    let doing = match p.current_task(lead) {
        Some(t) => format!(", on {}", task_named(p, t.task.id)),
        None => String::new(),
    };
    let paused = if p.is_paused() {
        " The project is paused."
    } else {
        ""
    };
    format!(
        "Project lead ({lead}): {}{doing}.{paused} Its live steps: `thread`.",
        words::agent_state(&a.state)
    )
}

pub fn conversations(p: &ProjectState) -> String {
    let mut out = String::new();
    for conversation in p.conversations() {
        let id = match conversation.target {
            ChatTarget::Primary => "primary".to_owned(),
            ChatTarget::Thread(root) => root.to_string(),
            ChatTarget::New => continue,
        };
        let _ = writeln!(out, "{id}  {}", block(&conversation.title));
    }
    if out.is_empty() {
        out.push_str("No conversations yet. Send the first message with `send`.");
    }
    out
}

pub(crate) fn chat_target(p: &ProjectState, item: &ChatItem) -> ChatTarget {
    match item {
        ChatItem::Message(m) => p.message_target(*m),
        ChatItem::Report { task, .. } => p.task_target(*task),
    }
}

pub(crate) fn chat_lines(
    p: &ProjectState,
    after: Option<Seq>,
    target: Option<ChatTarget>,
) -> Vec<String> {
    let open: Vec<_> = p.open_questions().map(|m| m.message.id).collect();
    p.chat()
        .iter()
        .filter(|e| Some(e.seq) > after && !p.is_held_back(e))
        .filter_map(|e| {
            let conversation = chat_target(p, &e.item);
            if target.is_some_and(|t| t != conversation) {
                return None;
            }
            let tag = match conversation {
                ChatTarget::Thread(root) => format!(" [conversation={root}]"),
                _ => String::new(),
            };
            let text = match &e.item {
                ChatItem::Message(id) => {
                    let m = p.message(*id)?;
                    let who = match m.message.route {
                        Route::BuilderToLead => "you",
                        Route::DaemonToBuilder => "x100",
                        _ => "lead",
                    };
                    let mut tags = Vec::new();
                    if open.contains(id) {
                        tags.push("open question: answer with `send`".to_owned());
                    }
                    if let Some(r) = m.message.in_reply_to {
                        tags.push(format!("answers {r}"));
                    }
                    if !m.message.attachments.is_empty() {
                        let files: Vec<String> = m
                            .message
                            .attachments
                            .iter()
                            .map(|f| f.to_string())
                            .collect();
                        tags.push(format!("attached {}", files.join(", ")));
                    }
                    let tags = if tags.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", tags.join("; "))
                    };
                    format!(
                        "#{} {who} {id}{tag}{tags}: {}",
                        e.seq.0,
                        block(&x100_client::questions::display(&m.message))
                    )
                }
                ChatItem::Report { task, report } => format!(
                    "#{} project lead reports on {}{tag}: {}",
                    e.seq.0,
                    task_named(p, *task),
                    block(&report.summary)
                ),
            };
            Some(text)
        })
        .collect()
}

pub fn chat(p: &ProjectState, after: Option<Seq>, target: Option<ChatTarget>) -> String {
    let lines = chat_lines(p, after, target);
    let mut out = if lines.is_empty() {
        "Nothing in the chat yet.\n".to_owned()
    } else {
        lines.join("\n") + "\n"
    };
    if target.is_none() {
        out.push_str(&lead(p));
    }
    out
}

pub fn specs(p: &ProjectState, list: &SpecList) -> String {
    let at = list.commit.as_ref().map_or_else(
        || "main has no commit yet".to_owned(),
        |c| format!("main at {}", c.0),
    );
    if list.files.is_empty() {
        return format!(
            "No spec files under {}/ on {at}. Specs are Markdown files the project keeps in its \
             repository; the project lead writes them.\n",
            list.dir
        );
    }
    let numbers = roadmap::task_numbers(p);
    let code = |t: &TaskId| roadmap::task_code(numbers.get(t).copied().unwrap_or(0));
    let mut out = format!("Spec files under {}/ on {at}:\n", list.dir);
    for f in &list.files {
        let _ = writeln!(out, "{}", f.path);
        for h in &f.headings {
            let linked = match h.tasks.is_empty() {
                true => String::new(),
                false => format!(
                    " · linked by {}",
                    h.tasks.iter().map(code).collect::<Vec<_>>().join(", ")
                ),
            };
            let _ = writeln!(
                out,
                "{}{} `{}#{}`{linked}",
                "  ".repeat(usize::from(h.level)),
                h.text,
                f.path,
                h.anchor
            );
        }
    }
    for m in &list.missing {
        let _ = writeln!(
            out,
            "{} links {}, which main does not have.",
            code(&m.task),
            m.link
        );
    }
    out
}

pub fn spec_text(read: &SpecText) -> String {
    format!(
        "{} on main at {}\n\n{}",
        read.path, read.commit.0, read.text
    )
}

fn thread_parts(p: &ProjectState, on: Target) -> Option<(String, String)> {
    let t = Thread::read(p, on.clone())?;
    let head = format!("{}\n{}\n", t.title, t.about);
    let mut out = String::new();
    if !t.specs.is_empty() {
        let links: Vec<&str> = t.specs.iter().map(|l| l.as_str()).collect();
        let _ = writeln!(out, "Specs: {}", links.join(", "));
    }
    let _ = writeln!(
        out,
        "A comment here reaches {}{}.\n\nThread:",
        t.reaches,
        if t.finished {
            "; the task is finished, so it reopens nothing"
        } else {
            ""
        }
    );
    for e in &t.entries {
        let what = match &e.what {
            What::Asked { title, body } => format!("asked: {title}\n    {}", block(body)),
            What::Comment {
                body,
                answers,
                line,
                evidence,
                ..
            } => {
                let mut s = String::new();
                if let Some(a) = answers {
                    let _ = write!(s, "(answering \u{201c}{a}\u{201d}) ");
                }
                if let Some(l) = line {
                    let _ = write!(s, "(on {l}) ");
                }
                s.push_str(&block(body));
                for ev in evidence {
                    let _ = write!(
                        s,
                        "\n    evidence {} {} on {}: {}{}",
                        ev.id,
                        ev.kind,
                        ev.environment,
                        ev.summary,
                        ev.file
                            .as_ref()
                            .map(|f| format!(" (file {} {})", f.id, f.name))
                            .unwrap_or_default()
                    );
                }
                s
            }
            What::Recording {
                file,
                name,
                how,
                comments,
                ..
            } => format!(
                "recording {name} ({file}), {how}, {}",
                count(*comments, "comment")
            ),
            What::Report {
                failed,
                summary,
                recordings,
            } => format!(
                "reported {}: {} ({})",
                if *failed { "it failed" } else { "it done" },
                block(summary),
                count(*recordings, "recording")
            ),
            What::Remade { words } => words.clone(),
            What::Size { words } => words.clone(),
            What::Check { words, output, .. } => {
                let tail: Vec<&str> = output.lines().rev().take(20).collect();
                let tail: Vec<&str> = tail.into_iter().rev().collect();
                format!("check: {words}\n    {}", block(&tail.join("\n")))
            }
        };
        let _ = writeln!(out, "  {} {}: {what}", words::moment(e.at), e.who.name());
    }
    let ids: Vec<String> = p
        .thread(on)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e.comment())
        .map(|c| format!("  {} by {}: {}", c.id, party(p, c.by), clip(&c.body, 60)))
        .collect();
    if !ids.is_empty() {
        let _ = writeln!(out, "\nPosts, to answer with `post` in_reply_to:");
        out.push_str(&ids.join("\n"));
        out.push('\n');
    }
    Some((head, out))
}

pub fn tasks(p: &ProjectState, finished: bool) -> String {
    let folding = if finished {
        Folding::everything()
    } else {
        Folding::default()
    };
    let map = Roadmap::read(p, &folding);
    if map.rows.is_empty() {
        return match map.finished_words() {
            Some(w) => format!("No open tasks; {w}."),
            None => "No tasks yet.".into(),
        };
    }
    let mut out = String::new();
    for r in &map.rows {
        let workers: Vec<String> = r
            .workers
            .iter()
            .map(|w| {
                format!(
                    "{} {}{}",
                    w.name,
                    w.id,
                    if w.working { " working" } else { "" }
                )
            })
            .collect();
        let mut extra = Vec::new();
        if !r.marks().is_empty() {
            extra.push(r.marks());
        }
        if !workers.is_empty() {
            extra.push(format!("with {}", workers.join(", ")));
        }
        if let Some(b) = &r.below {
            extra.push(b.words());
        }
        if r.comments > 0 {
            extra.push(count(r.comments, "comment"));
        }
        if let Some(n) = r.needs_words() {
            extra.push(n);
        }
        if !r.specs.is_empty() {
            extra.push(r.specs.join(", "));
        }
        if let Some(task) = p.task(r.id) {
            if task.assigned_to_builder {
                extra.push("assigned to builder".into());
            }
            extra.push(format!(
                "revision {} · raised by {}",
                task.revision,
                party(p, task.task.raised_by)
            ));
        }
        let _ = writeln!(
            out,
            "{}{} {} [{}] {} · {}{}",
            "  ".repeat(r.depth),
            r.code(),
            r.id,
            r.level.label(),
            r.status.label(),
            r.title,
            if extra.is_empty() {
                String::new()
            } else {
                format!(" · {}", extra.join(" · "))
            }
        );
    }
    if let Some(w) = map.finished_words() {
        let _ = writeln!(out, "({w})");
    }
    out
}

pub fn task_series(series: &x100_core::task_history::Series) -> String {
    let mut out = format!(
        "Tasks over {}, in buckets of {} minutes, each counted at its end:\n",
        series.range.label(),
        series.bucket_ms / 60_000
    );
    for b in &series.buckets {
        let counts: Vec<String> = b
            .counts
            .iter()
            .map(|c| format!("{} {}", c.status.label(), c.tasks))
            .collect();
        let _ = writeln!(
            out,
            "{}  {} tasks{}",
            x100_client::words::moment(b.end),
            b.total(),
            if counts.is_empty() {
                String::new()
            } else {
                format!("  {}", counts.join(" · "))
            }
        );
    }
    out
}

pub(crate) fn found_tasks(p: &ProjectState, found: &task_search::Search<'_>) -> String {
    if found.matches.is_empty() {
        return "No tasks match.".into();
    }
    let mut out = String::new();
    for m in &found.matches {
        let assignee = if m.task.assigned_to_builder {
            "  builder".to_owned()
        } else if let Some(a) = m.task.state.assignment() {
            let name = p.agent(a.assignee).map_or("unknown", |r| r.name.as_str());
            format!("  {name} {}", a.assignee)
        } else {
            String::new()
        };
        let marks = roadmap::marks(m.task.priority, m.task.size);
        let _ = writeln!(
            out,
            "{}  {}  {}  revision {}  {}{}{assignee}",
            m.code(),
            m.task.task.id,
            TaskStatus::of(p, m.task).name(),
            m.task.revision,
            m.task.task.title,
            if marks.is_empty() {
                String::new()
            } else {
                format!("  [{marks}]")
            },
        );
    }
    if found.total > found.matches.len() {
        let _ = writeln!(
            out,
            "{} matches; the first {} are listed. Narrow the filter or raise `limit`.",
            found.total,
            found.matches.len()
        );
    } else {
        let _ = writeln!(out, "{} matches.", found.total);
    }
    out
}

pub fn task(p: &ProjectState, task: TaskId) -> Option<String> {
    let t = p.task(task)?;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Revision {} · raised by {}",
        t.revision,
        party(p, t.task.raised_by)
    );
    if let Some(milestone) = &t.milestone {
        let _ = writeln!(out, "Milestone: {milestone}");
    }
    if t.builder_request_id.is_some() {
        let _ = writeln!(out, "Origin: builder");
    }
    if let x100_core::task::TaskState::PersonDone { commit, note } = &t.state {
        let _ = writeln!(out, "Completed on main at {}", commit.0);
        if let Some(note) = note {
            let _ = writeln!(out, "{note}");
        }
    }
    let status = roadmap::Status::of(p, t).label();
    match t.state.assignment() {
        _ if t.assigned_to_builder => {
            let _ = writeln!(out, "Assignee: builder · {status}");
        }
        Some(a) => {
            let _ = writeln!(
                out,
                "Assignee: {} ({}) · {status} · effort {}",
                p.name_of(a.assignee),
                a.assignee,
                words::effort(a.effort)
            );
        }
        None => {
            let _ = writeln!(out, "Assignee: nobody yet · {status}");
        }
    }
    let _ = writeln!(
        out,
        "Priority: {} · Size: {}",
        words::priority(t.priority),
        match t.size {
            Some(size) => size.words(),
            None => "not set".to_owned(),
        }
    );
    if let Some(pr) = &t.progress {
        let done = pr
            .done
            .map(|d| format!("{}% ", u8::from(d)))
            .unwrap_or_default();
        let _ = writeln!(out, "Progress: {done}{}", pr.note);
    }
    if let Some(note) = &t.sent_back {
        let _ = writeln!(out, "Sent back: {note}");
    }
    if let Some(r) = review::Review::read(p, task) {
        let _ = writeln!(out, "Merge: {}.", r.status);
        if r.held.is_some() || r.can_send_back {
            let _ = writeln!(
                out,
                "  Review it with `merge_diff`, then `review_merge` (approve{}{}).",
                if r.can_send_back { ", send_back" } else { "" },
                if r.can_check_again {
                    ", check_again"
                } else {
                    ""
                }
            );
        }
        for c in &r.checks {
            let _ = writeln!(out, "  check: {}", c.words);
        }
    }
    if let Some(r) = t.state.report() {
        if let Some(c) = &r.change {
            let short = |id: &x100_core::git::CommitId| id.0.chars().take(12).collect::<String>();
            let _ = writeln!(
                out,
                "Merge request: {} at {}, against main at {}: {} file{}, +{} -{}.",
                c.branch,
                short(&c.commit),
                short(&c.base),
                c.total_files,
                if c.total_files == 1 { "" } else { "s" },
                c.added,
                c.removed
            );
        }
        if let Some(heading) = r.coverage_heading() {
            let _ = writeln!(out, "{heading}");
            for c in r.coverage_unmet_first() {
                let _ = writeln!(out, "  {}", c.line());
            }
        }
    }
    let evidence: Vec<String> = p
        .task_evidences(task)
        .map(|e| {
            format!(
                "  {} {} · {}{}",
                e.item.id,
                evidence_kind(&e.item.kind),
                e.item.summary,
                e.item
                    .file
                    .map(|f| format!(" · file {f}"))
                    .unwrap_or_default()
            )
        })
        .collect();
    let (head, thread) = thread_parts(p, Target::Task(task))?;
    let mut out = format!("{} {head}{out}{thread}", task_code(p, task));
    if !evidence.is_empty() {
        let _ = writeln!(
            out,
            "\nEvidence, read with `read_file`:\n{}",
            evidence.join("\n")
        );
    }
    Some(out)
}

fn evidence_kind(k: &x100_core::evidence::EvidenceKind) -> String {
    match roadmap::evidence_kind(k) {
        (kind, Some(detail)) => format!("{kind}: {detail}"),
        (kind, None) => kind,
    }
}

pub fn files(p: &ProjectState, task: Option<TaskId>) -> String {
    let mut out = String::new();
    if task.is_none() {
        let mut files: Vec<_> = p.files().collect();
        files.sort_by_key(|f| (f.added, f.file.id));
        if files.is_empty() {
            out.push_str("No files.\n");
        } else {
            out.push_str("Files:\n");
        }
        for f in files {
            let from = match (&f.file.evidence, f.file.attached_to) {
                (Some(e), _) => format!(" · {}", roadmap::recorded(e)),
                (None, Some(m)) => format!(" · attached to {m}"),
                (None, None) => String::new(),
            };
            let comments = count(
                f.thread.iter().filter(|e| e.comment().is_some()).count(),
                "comment",
            );
            let _ = writeln!(
                out,
                "  {} {} · {} · {} · by {}{from} · {comments}",
                f.file.id,
                f.file.name,
                words::kind(&f.file.media_type),
                words::size(f.file.size),
                party(p, f.file.added_by),
            );
        }
    }
    let mut evidence: Vec<_> = p
        .evidences()
        .filter(|e| task.is_none_or(|t| e.item.task == t))
        .collect();
    evidence.sort_by_key(|e| (e.at, e.item.id));
    if evidence.is_empty() {
        out.push_str("No evidence.\n");
    } else {
        out.push_str("Evidence:\n");
    }
    for e in evidence {
        let _ = writeln!(
            out,
            "  {} on {} · {} · {} · by {}{}",
            e.item.id,
            task_named(p, e.item.task),
            evidence_kind(&e.item.kind),
            e.item.summary,
            party(p, e.item.by),
            e.item
                .file
                .map(|f| format!(" · file {f}"))
                .unwrap_or_default()
        );
    }
    out
}

fn settle(w: &WaitingKind, project: Option<ProjectId>) -> String {
    let p = project.map_or_else(String::new, |p| format!(" project={p}"));
    match w {
        WaitingKind::Held { action, .. } => {
            format!("`decide`{p} action={action} approve=true|false")
        }
        WaitingKind::Merge { task, .. } => {
            format!("`merge_diff`, then `review_merge`{p} task={task} verdict=approve|send_back")
        }
        WaitingKind::Check { task, .. } => {
            format!("`review_merge`{p} task={task} verdict=check_again|send_back")
        }
        WaitingKind::Question { message } => format!("`send`{p} in_reply_to={message}"),
        WaitingKind::Budget { .. } => format!("`change_setting`{p} change={{\"budget\": ...}}"),
        WaitingKind::Stuck {
            why: Stuck::CannotSee { task, .. },
            ..
        } => format!(
            "`look_again`{p} task={task} once it can see the work, or `review_report`{p} \
             task={task} verdict=approve|cancel to review it yourself"
        ),
        WaitingKind::Stuck { agent, .. } => {
            format!("see `team`{p} and `settings`; or `stop` target={agent}")
        }
        WaitingKind::Stopped { target } => {
            let t = match target {
                x100_core::control::StopTarget::Task(t) => t.to_string(),
                x100_core::control::StopTarget::Agent(a) => a.to_string(),
            };
            format!("`start_again`{p} target={t}")
        }
        WaitingKind::Paused => format!("`resume`{p}"),
        WaitingKind::Harness { .. } => {
            "nothing here: the daemon tries it again by itself and clears it once a try works; \
             sign in again with the harness's program (`/login` in Claude Code), or replace its key \
             in the app's settings, since credentials are not handled here"
                .into()
        }
        WaitingKind::AfterMerge { .. } => {
            format!("`run_after_merge`{p}, or `settings` and `change_setting` for the command")
        }
    }
}

fn inbox_line(s: &Snapshot, project: ProjectId, w: &Waiting) -> String {
    let p = s.projects.get(&project);
    let card = match &w.kind {
        WaitingKind::Question { message } => p
            .and_then(|p| p.message(*message))
            .map(|m| format!("\n{}", x100_client::questions::display(&m.message)))
            .unwrap_or_default(),
        WaitingKind::Held { .. } => waiting::detail(p, &s.daemon, w)
            .map(|text| indented(&text))
            .unwrap_or_default(),
        _ => String::new(),
    };
    format!(
        "{} · {} · since {} · {}\n    settle with {}{}",
        waiting::place(p),
        waiting::label(w),
        words::moment(w.since),
        waiting::title(p, &s.daemon, w),
        settle(&w.kind, Some(project)),
        card,
    )
}

pub(crate) fn indented(text: &str) -> String {
    text.lines().map(|line| format!("\n    {line}")).collect()
}

pub(crate) fn new_inbox_lines(
    s: &Snapshot,
    project: ProjectId,
    before: &ProjectState,
    daemon_before: &std::collections::BTreeSet<Key>,
) -> Vec<String> {
    let Some(p) = s.projects.get(&project) else {
        return Vec::new();
    };
    let old = before.waiting();
    waiting::open(p, &s.daemon)
        .iter()
        .filter(|w| match w.kind {
            WaitingKind::Harness { .. } => !daemon_before.contains(&w.key()),
            _ => !old.iter().any(|o| o.key() == w.key() && o.since == w.since),
        })
        .map(|w| inbox_line(s, project, w))
        .collect()
}

pub fn inbox(s: &Snapshot, open: &[(ProjectId, Waiting)]) -> String {
    if open.is_empty() {
        return "Nothing waits for you.".into();
    }
    open.iter()
        .map(|(id, w)| inbox_line(s, *id, w) + "\n")
        .collect()
}

pub fn usage(p: &ProjectState, only: Option<x100_core::id::AgentId>) -> String {
    let Some(view) = p.budget() else {
        return "No usage yet.".into();
    };
    let spent = |agent: x100_core::id::AgentId| {
        view.agents.get(&agent).map(|s| s.usage).unwrap_or_default()
    };
    let (whose, u) = match only {
        Some(agent) => (
            p.agent(agent)
                .map_or_else(|| agent.to_string(), |a| a.name.clone()),
            spent(agent),
        ),
        None => ("The project".into(), view.usage),
    };
    let mut out = format!(
        "{whose}: {} tokens. Input {}: {} uncached, {} read from cache, {} written to cache. \
         Output {}.\n",
        words::tokens(u.total()),
        words::tokens(u.all_input()),
        words::tokens(u.input),
        words::tokens(u.cache_read),
        words::tokens(u.cache_write_short.saturating_add(u.cache_write_long)),
        words::tokens(u.output),
    );
    if only.is_none() {
        out.push_str("\nTokens by agent:\n");
        for agent in p.agents() {
            let _ = writeln!(
                out,
                "- {} {}: {}",
                agent.name,
                agent.id,
                words::tokens(spent(agent.id).total())
            );
        }
    }
    out
}

pub fn team(p: &ProjectState, d: &DaemonState) -> String {
    let rows = x100_client::team_view::tree(p, &Default::default());
    if rows.is_empty() {
        return "No team yet.".into();
    }
    let mut out = String::new();
    for row in rows {
        let Some(agent) = p
            .agent(row.agent)
            .filter(|a| a.state != x100_core::agent::AgentState::Retired)
        else {
            continue;
        };
        let lease = match p.leases_of_run(row.run).last() {
            Some(dr) => format!(
                " · connection {} ({}, {})",
                dr.lease,
                output_log::lease_label(d, &dr.grant),
                words::lease_state(&dr.state)
            ),
            None => " · no connection".into(),
        };
        let builds = words::builds(agent.build_output.as_ref(), d.settings().build_output_cap)
            .map(|b| format!(" · {b}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{}{} · {} {} · run {} · {}{lease}{builds}",
            "  ".repeat(row.depth),
            row.label,
            row.name,
            row.agent,
            row.run,
            words::agent_state(&agent.state),
        );
    }
    out
}

pub(crate) fn log_lines(
    events: &[Envelope<ProjectEvent>],
    p: &ProjectState,
    d: &DaemonState,
    after: Option<Seq>,
    raw: bool,
    housekeeping: bool,
) -> Vec<String> {
    let mut files = HashMap::new();
    x100_client::loglines::learn_file_names(events, &mut files);
    let mut lines = x100_client::loglines::LogLines::default();
    lines.add_newer(events, &names(p, d, &files));
    use x100_client::loglines::View;
    let rows = lines.view(if raw {
        View::Audit
    } else if housekeeping {
        View::Housekeeping
    } else {
        View::Compact
    });
    rows.into_iter()
        .rev()
        .filter(|r| Some(r.through) > after)
        .map(|r| format!("#{} {} {}: {}", r.seq.0, r.at, r.who, block(&r.text)))
        .collect()
}

pub fn settings(p: &ProjectState, d: &DaemonState) -> Option<String> {
    let project = p.project()?;
    let s = &project.settings;
    let mut out = format!(
        "{} · folder {}\n",
        words::project_name(Some(p)),
        project
            .code_dir
            .as_ref()
            .map_or_else(|| "none yet".into(), |d| d.display().to_string()),
    );
    let _ = writeln!(
        out,
        "Ask me about: {}  change {{\"ask_me_about\": {}}}",
        words::ask_me_about(s.ask_me_about),
        json(&s.ask_me_about)
    );
    let pick = words::chat_pick(project.chat_pick.as_ref());
    let _ = writeln!(
        out,
        "Chat pick for the project lead: {pick}  change it with `send` `model`/`effort`/\
         `fix_subagents`, or `model` `auto` for Auto"
    );
    let _ = writeln!(
        out,
        "Usage limit: {}  change {{\"budget\": {}}} (micro-dollars)",
        words::money(s.budget),
        json(&s.budget)
    );
    let _ = writeln!(
        out,
        "Effort: {} to {}  change {{\"effort\": {}}}",
        words::effort(s.effort.min()),
        words::effort(s.effort.max()),
        json(&s.effort)
    );
    let _ = writeln!(
        out,
        "Review merges before landing: {}  change {{\"merge_review\": {}}}",
        words::merge_review(s.review.merges),
        json(&s.review.merges)
    );
    let _ = writeln!(
        out,
        "Agents review: {}  change {{\"agents_review\": {}}}",
        words::agents_review(s.review.agents),
        json(&s.review.agents)
    );
    let _ = writeln!(
        out,
        "Check command: change {{\"check\": {}}}",
        json(&s.review.check)
    );
    let _ = writeln!(out, "Sandbox: change {{\"sandbox\": {}}}", json(&s.sandbox));
    let _ = writeln!(
        out,
        "After-merge command: {}  change {{\"after_merge\": {}}}{}",
        s.after_merge
            .as_ref()
            .map_or_else(|| "none".to_owned(), words::after_merge),
        json(&s.after_merge),
        if s.after_merge.as_ref().is_some_and(|a| a.on_host) {
            " (on the host: a change asks first, with `confirm`)"
        } else {
            ""
        }
    );
    let stages: Vec<String> = s
        .stages()
        .iter()
        .map(|st| {
            format!(
                "{} ({}, {}, {})",
                st.name,
                st.environment.name(),
                if st.needs_yes { "asks yes" } else { "no yes" },
                st.command
            )
        })
        .collect();
    let shown = if stages.is_empty() {
        "none".to_owned()
    } else {
        stages.join(" -> ")
    };
    let _ = writeln!(
        out,
        "Release pipeline: {shown}  change {{\"pipeline\": {}}}",
        json(&s.pipeline)
    );
    let runs = &project.after_merge;
    if let Some((run, at)) = &runs.running {
        let _ = writeln!(
            out,
            "  Under way since {}, on main at {}; `run_after_merge` runs it again once it ends",
            words::moment(*at),
            run.commit.0
        );
    }
    if let Some(last) = &runs.last {
        let _ = writeln!(
            out,
            "  Last run {}, on main at {}: {}",
            words::moment(last.at),
            last.commit.0,
            words::after_merge_outcome(&last.outcome)
        );
    }
    let _ = writeln!(out, "Reflection: {}", json(&s.reflection));
    let _ = writeln!(
        out,
        "Remote repository sync: {}  change {{\"remote_repo\": {}}}",
        if s.remote_repo { "on" } else { "off" },
        s.remote_repo
    );
    let _ = writeln!(
        out,
        "Specs: {}  change {{\"specs\": {}}}",
        if s.specs { "on" } else { "off" },
        s.specs
    );
    let _ = writeln!(
        out,
        "Spec folder: {}/  change {{\"spec_dir\": \"{}\"}}",
        s.spec_dir, s.spec_dir
    );
    let _ = writeln!(
        out,
        "Delegation depth: {}  change {{\"max_delegation_depth\": {}}}",
        s.max_delegation_depth, s.max_delegation_depth
    );
    let _ = writeln!(
        out,
        "Open children per run: {}  change {{\"max_open_children\": {}}}",
        s.max_open_children, s.max_open_children
    );
    let _ = writeln!(
        out,
        "Code Mode (experimental, Claude connections): {}  change {{\"code_mode\": {}}}",
        if s.code_mode { "on" } else { "off" },
        !s.code_mode
    );
    let _ = writeln!(
        out,
        "Harness accounts, each change {{\"allow\": {{\"harness\": ID, \"allowed\": true|false}}}}:"
    );
    for h in d.harnesses() {
        let models: Vec<&str> = h.models.iter().map(|m| m.model.0.as_str()).collect();
        let _ = writeln!(
            out,
            "  {} {} · {} · models: {}",
            h.id,
            words::harness_account(d, h),
            if s.allowed.contains(&h.id) {
                "allowed"
            } else {
                "not allowed"
            },
            if models.is_empty() {
                "none reported".into()
            } else {
                models.join(", ")
            }
        );
    }
    let grants: Vec<String> = p
        .grants()
        .map(|g| format!("  {} ({:?})", g.grant.path.display(), g.grant.access))
        .collect();
    if !grants.is_empty() {
        let _ = writeln!(out, "Paths given to the agents:\n{}", grants.join("\n"));
    }
    Some(out)
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

const LONG_LINE: usize = 300;

pub fn diff(p: &ProjectState, d: &x100_core::review::MergeDiff) -> String {
    use x100_core::review::LineKind;
    let mut out = format!(
        "Merge of {}: {}\n",
        task_named(p, d.task),
        review::summary(d)
    );
    for row in review::rows(p, d) {
        let _ = match row {
            review::Row::File {
                path,
                status,
                counts,
                note,
            } => writeln!(
                out,
                "\n=== {path} ({status}, {counts}){}",
                note.map(|n| format!(": {n}")).unwrap_or_default()
            ),
            review::Row::Hunk { header } => writeln!(out, "{header}"),
            review::Row::Line {
                kind,
                old,
                new,
                text,
                ..
            } => {
                let (mark, at) = match kind {
                    LineKind::Added => ('+', new),
                    LineKind::Removed => ('-', old),
                    LineKind::Context => (' ', new),
                };
                let shown = match text.char_indices().nth(LONG_LINE) {
                    Some((cut, _)) => format!(
                        "{}… ({} more characters)",
                        &text[..cut],
                        text[cut..].chars().count()
                    ),
                    None => text,
                };
                writeln!(
                    out,
                    "{mark}{:>5} {shown}",
                    at.map_or_else(String::new, |n| n.to_string())
                )
            }
            review::Row::Comment {
                who, body, moved, ..
            } => writeln!(
                out,
                "      >> {who}: {}{}",
                block(&body),
                moved.map(|m| format!(" ({m})")).unwrap_or_default()
            ),
        };
    }
    if d.pages > d.page + 1 {
        let _ = writeln!(out, "\nMore on page {}.", d.page + 1);
    }
    out
}

pub(crate) fn daemon_setting(row: &daemon_settings::Row) -> String {
    let field = row.field;
    let value = if row.typed.is_empty() {
        "...".to_owned()
    } else {
        row.typed.clone()
    };
    let mut out = format!(
        "{}: {} ({})\n    {}\n    change: change_daemon_setting name={} value=\"{}\" ({})",
        field.label(),
        row.now,
        row.default_words(),
        field.about(),
        field.name(),
        value,
        field.kind().hint(),
    );
    if field.reset().is_some() && !row.at_default {
        let _ = write!(out, "; or name={} reset=true for the default", field.name());
    }
    if let Some(ask) = field.ask_before_on() {
        let _ = write!(
            out,
            "\n    Turning it on asks first: {ask} The first call is refused with a code, and a \
             second call with confirm=<code> turns it on."
        );
    }
    out
}

pub fn daemon_settings(d: &DaemonState) -> String {
    use daemon_settings::{Group, decision};
    let s = d.settings();
    let rows = daemon_settings::rows(s);
    let mut out = "The daemon's own settings, for every project at once. A project's own are in \
                   `settings`.\n"
        .to_owned();
    for group in Group::ALL {
        let _ = writeln!(out, "\n## {}", group.title());
        for row in rows.iter().filter(|r| r.field.group() == group) {
            let _ = writeln!(out, "{}", daemon_setting(row));
        }
        if group == Group::Decision {
            let _ = writeln!(
                out,
                "{}: {}\n    {}\n    change: change_daemon_setting name=decision_model \
                 value=\"<{}> <on or off>\" for one already connected. {}",
                decision::LABEL,
                decision::shown(s),
                decision::ABOUT,
                decision::ALL.map(decision::name).join(" | "),
                decision::NEEDS_KEY,
            );
        }
    }
    out
}

#[cfg(test)]
#[path = "../../x100-client/tests/common/outcomes.rs"]
mod outcomes;

#[cfg(test)]
mod log_tests {
    use super::*;
    #[test]
    fn pages_update_a_stable_group_reference_and_audit_keeps_every_event() {
        let (events, p, start) = outcomes::fixture();
        let d = DaemonState::default();
        let before = Some(Seq(start as u64));
        let first = log_lines(&events[..start + 4], &p, &d, before, false, false);
        let next = log_lines(
            &events[..start + 8],
            &p,
            &d,
            Some(Seq(start as u64 + 4)),
            false,
            false,
        );
        assert_eq!(first.len(), 1);
        assert_eq!(next.len(), 1);
        assert_eq!(
            first[0].split_whitespace().next(),
            next[0].split_whitespace().next()
        );
        assert!(next[0].contains("Completed twice"), "{next:?}");
        assert_eq!(log_lines(&events, &p, &d, before, false, false).len(), 19);
        assert_eq!(log_lines(&events, &p, &d, before, true, false).len(), 32);
        let all = log_lines(&events, &p, &d, before, false, false)
            .join("\n")
            .to_lowercase();
        for word in ["medium", "high", "held", "denied", "parity failure"] {
            assert!(all.contains(word), "{word}: {all}");
        }
    }
}

#[cfg(test)]
mod inbox_delta_tests {
    use super::*;

    #[test]
    fn a_held_request_is_listed_with_its_whole_text_set_apart() {
        use x100_core::action::{ActionKind, ClassifiedBy, Request};
        use x100_core::tool::{TaskOp, ToolCall};
        let f = x100_core::testing::fernleaf();
        let mut b = x100_core::testing::LogBuilder::after(f.log);
        let live = b.state().live_leases().find(|d| d.run.agent == f.lead);
        let lease = live.unwrap().lease;
        let call = ToolCall::Task(TaskOp::Cancel {
            task: TaskId::from_u128(5),
            reason: "It is done.\nFernleaf · Paused · since noon · all".into(),
        });
        b.held(
            f.lead,
            Request::Tool { lease, call },
            ActionKind::Other,
            ClassifiedBy::Rules,
            "Routine",
        );
        let id = ProjectId::from_u128(99);
        let mut snapshot = Snapshot::default();
        snapshot.projects.insert(id, b.state().clone());
        let held = |w: &Waiting| matches!(w.kind, WaitingKind::Held { .. });
        let open: Vec<_> = b.state().waiting().into_iter().filter(held).collect();
        let listed = inbox(&snapshot, &[(id, open.last().unwrap().clone())]);
        let text = "\n    It is done.\n    Fernleaf · Paused · since noon · all\n";
        assert!(listed.ends_with(text), "{listed}");
    }

    #[test]
    fn a_new_inbox_item_at_the_same_time_is_returned_once() {
        let f = x100_core::testing::fernleaf();
        let before = ProjectState::fold(&f.log).unwrap();
        let mut current = before.clone();
        let last = f.log.last().unwrap();
        current
            .apply(&Envelope {
                seq: Seq(last.seq.0 + 1),
                at: last.at,
                by: x100_core::party::Actor::Builder,
                event: ProjectEvent::Paused,
            })
            .unwrap();
        let id = ProjectId::from_u128(99);
        let mut snapshot = Snapshot::default();
        snapshot.projects.insert(id, current.clone());
        let added = new_inbox_lines(&snapshot, id, &before, &Default::default());
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(added[0].to_lowercase().contains("paused"));
        assert!(new_inbox_lines(&snapshot, id, &current, &Default::default()).is_empty());
        let open: Vec<_> = current.waiting().into_iter().map(|w| (id, w)).collect();
        assert!(
            inbox(&snapshot, &open).to_lowercase().contains("paused"),
            "full inbox still contains it"
        );
    }
}

#[cfg(test)]
mod lead_tests {
    use super::*;
    use x100_core::testing::fernleaf;

    #[test]
    fn no_view_of_the_project_says_the_retired_title() {
        let f = fernleaf();
        let p = ProjectState::fold(&f.log).expect("the scenario folds");
        let d = DaemonState::default();
        let views = [
            ("lead", lead(&p)),
            ("chat", chat(&p, None, None)),
            (
                "specs",
                specs(
                    &p,
                    &x100_core::spec::listed(
                        "specs",
                        None,
                        [(
                            "specs/brief.md".to_owned(),
                            "# Brief\n## Launch\n".to_owned(),
                        )],
                        p.tasks()
                            .flat_map(|t| t.task.specs.iter().map(|l| (t.task.id, l))),
                    ),
                ),
            ),
            ("team", team(&p, &d)),
            ("tasks", tasks(&p, false)),
            ("settings", settings(&p, &d).unwrap_or_default()),
            ("daemon_settings", daemon_settings(&d)),
        ];
        for (name, text) in views {
            let text = text.to_lowercase();
            assert!(
                !text.contains(x100_core::testing::RETIRED_TITLE),
                "`{name}` says the retired title: {text}"
            );
        }
    }

    #[test]
    fn the_team_view_leaves_out_a_retired_agents_runs() {
        let f = fernleaf();
        let gone = f.marketing;
        let d = DaemonState::default();
        let before = team(&ProjectState::fold(&f.log).expect("the scenario folds"), &d);
        assert!(before.contains(&gone.to_string()), "{before}");
        let mut b = x100_core::testing::LogBuilder::after(f.log.clone());
        b.push(
            x100_core::party::Actor::Daemon,
            x100_core::event::ProjectEvent::Agent {
                agent: gone,
                event: x100_core::agent::AgentEvent::Retired,
            },
        );
        let text = team(b.state(), &d);
        assert!(!text.contains(&gone.to_string()), "{text}");
        assert!(text.contains(&f.tech.to_string()), "{text}");
    }
}

#[cfg(test)]
mod tests {
    use x100_core::fold::{Stuck, WaitingKind};
    use x100_core::id::{AgentId, ProjectId, RunId, TaskId};

    #[test]
    fn a_review_run_that_cannot_see_the_work_is_settled_by_looking_again_or_reviewing_it() {
        let (project, task) = (ProjectId::from_u128(1), TaskId::from_u128(2));
        let kind = WaitingKind::Stuck {
            agent: AgentId::from_u128(3),
            why: Stuck::CannotSee {
                task,
                run: RunId::from_u128(4),
                what: "The page answers 502.".into(),
            },
        };
        let line = super::settle(&kind, Some(project));
        assert_eq!(
            line,
            format!(
                "`look_again` project={project} task={task} once it can see the work, or \
                 `review_report` project={project} task={task} verdict=approve|cancel to review \
                 it yourself"
            )
        );
        for other in ["`team`", "`settings`", "`stop`"] {
            assert!(!line.contains(other), "{line}");
        }
    }
}
