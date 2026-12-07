use std::collections::HashMap;
use std::fmt::Write as _;

use x100_client::roadmap::{self, Folding, Roadmap, Thread, What};
use x100_client::waiting::{self, Across};
use x100_client::wording::Names;
use x100_client::{daemon_settings, output_log, review, words};
use x100_core::comment::Target;
use x100_core::event::{Envelope, ProjectEvent, Seq};
use x100_core::fold::{ChatItem, DaemonState, ProjectState, WaitingKind};
use x100_core::id::{AgentId, FileId, ProjectId, SpecDocId, TaskId};
use x100_core::message::Route;
use x100_core::party::Party;
use x100_core::task_search::{self, TaskStatus};
use x100_core::thread::{InputKind, ItemBody, Partial, SubEnd, TurnEnd};
use x100_proto::{PositionedEntry, Snapshot};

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
        Party::Agent(a) => role(p, a),
    }
}

fn role(p: &ProjectState, a: AgentId) -> String {
    p.agent(a)
        .map_or_else(|| "an agent".into(), |r| r.role.clone())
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

pub fn projects(s: &Snapshot) -> String {
    if s.projects.is_empty() {
        return "No projects yet. Start one with `new_project`.".into();
    }
    let waiting = Across::default().update(&s.projects, &s.daemon);
    let mut out = String::new();
    for (id, p) in &s.projects {
        let folder = p
            .project()
            .and_then(|x| x.code_dir.as_ref())
            .map_or_else(|| "no folder yet".to_owned(), |d| d.display().to_string());
        let state = if p.is_paused() {
            "paused"
        } else if p.is_live() {
            "live"
        } else {
            "idle"
        };
        let needs = waiting.iter().filter(|i| i.project == Some(*id)).count();
        let _ = writeln!(
            out,
            "{id}  {}  · folder {folder} · {} · {state} · {needs} waiting for you",
            words::project_name(Some(p)),
            words::agents(p.agent_count()),
        );
    }
    out
}

pub fn chief(p: &ProjectState) -> String {
    let Some(ceo) = p.project().map(|x| x.ceo) else {
        return "The project lead is not there yet.".into();
    };
    let Some(a) = p.agent(ceo) else {
        return "The project lead is not there yet.".into();
    };
    let doing = match p.current_task(ceo) {
        Some(t) => format!(", on {}", task_named(p, t.task.id)),
        None => String::new(),
    };
    let paused = if p.is_paused() {
        " The project is paused."
    } else {
        ""
    };
    format!(
        "Project lead ({ceo}): {}{doing}.{paused} Its live steps: `activity`.",
        words::agent_state(&a.state)
    )
}

pub(crate) fn chat_lines(p: &ProjectState, after: Option<Seq>) -> Vec<String> {
    let open: Vec<_> = p.open_questions().map(|m| m.message.id).collect();
    p.chat()
        .iter()
        .filter(|e| Some(e.seq) > after)
        .filter_map(|e| {
            let text = match &e.item {
                ChatItem::Message(id) => {
                    let m = p.message(*id)?;
                    let who = match m.message.route {
                        Route::BuilderToCeo => "you",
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
                        "#{} {who} {id}{tags}: {}",
                        e.seq.0,
                        block(&x100_client::questions::display(&m.message))
                    )
                }
                ChatItem::Report { task, report } => format!(
                    "#{} project lead reports on {}: {}",
                    e.seq.0,
                    task_named(p, *task),
                    block(&report.summary)
                ),
            };
            Some(text)
        })
        .collect()
}

pub fn chat(p: &ProjectState, after: Option<Seq>) -> String {
    let lines = chat_lines(p, after);
    let mut out = if lines.is_empty() {
        "Nothing in the chat yet.\n".to_owned()
    } else {
        lines.join("\n") + "\n"
    };
    out.push_str(&chief(p));
    out
}

pub fn specs(p: &ProjectState) -> String {
    let mut docs: Vec<_> = p.spec_docs().collect();
    docs.sort_by_key(|d| (d.at, d.doc.id));
    if docs.is_empty() {
        return "No specs yet: the project lead writes them.".into();
    }
    let mut out = String::new();
    for d in docs {
        let items = p.specs_in_doc(d.doc.id);
        let _ = writeln!(
            out,
            "{} {} · {} · revision {} · {}",
            d.doc.id,
            d.doc.title,
            words::spec_status(d.doc.status),
            d.doc.revision,
            count(items.len(), "specification")
        );
        for s in items {
            let _ = writeln!(out, "  {}", spec_line(s));
        }
    }
    out
}

fn spec_line(s: &x100_core::fold::SpecItemRecord) -> String {
    let category = match &s.spec.subcategory {
        Some(sub) => format!("{} / {sub}", s.spec.category),
        None => s.spec.category.clone(),
    };
    let category = if category.is_empty() {
        String::new()
    } else {
        format!(" · {category}")
    };
    let code = s
        .spec
        .code
        .as_deref()
        .filter(|c| *c != s.spec.title)
        .map(|c| format!("{c} "))
        .unwrap_or_default();
    format!(
        "{} {code}{}{category} · {} · revision {} by {} · {}",
        s.spec.id,
        s.spec.title,
        words::spec_status(s.spec.status),
        s.spec.revision,
        s.spec
            .author
            .map_or_else(|| "builder".to_owned(), |id| id.to_string()),
        count(
            s.thread.iter().filter(|e| e.comment().is_some()).count(),
            "comment"
        ),
    )
}

pub fn spec_doc(p: &ProjectState, doc: SpecDocId) -> Option<String> {
    let d = p.spec_doc(doc)?;
    let mut out = format!(
        "{} {} · {} · revision {}\n",
        d.doc.id,
        d.doc.title,
        words::spec_status(d.doc.status),
        d.doc.revision
    );
    if !d.doc.description.is_empty() {
        let _ = writeln!(out, "{}", d.doc.description);
    }
    for s in p.specs_in_doc(doc) {
        let _ = writeln!(out, "\n{}\n    {}", spec_line(s), block(&s.spec.body));
    }
    Some(out)
}

pub fn thread(p: &ProjectState, on: Target) -> Option<String> {
    let (head, rest) = thread_parts(p, on)?;
    Some(head + &rest)
}

fn thread_parts(p: &ProjectState, on: Target) -> Option<(String, String)> {
    let t = Thread::read(p, on.clone())?;
    let head = format!("{}\n{}\n", t.title, t.about);
    let mut out = String::new();
    if let Target::Spec(id) = &on
        && let Some(s) = p.spec_entity(*id)
    {
        let _ = writeln!(out, "{}\n    {}", spec_line(s), block(&s.spec.body));
    }
    if !t.spec_links.is_empty() {
        let links: Vec<String> = t
            .spec_links
            .iter()
            .map(|l| {
                if l.missing {
                    format!("{} (no longer in the spec)", l.label)
                } else {
                    l.label.clone()
                }
            })
            .collect();
        let _ = writeln!(out, "Serves: {}", links.join("; "));
    }
    for a in &t.active_tasks {
        let _ = writeln!(
            out,
            "Active task: {} {} ({}) · {} · {}",
            a.code,
            a.title,
            a.id,
            a.status.label(),
            a.targets.join("; ")
        );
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
        let _ = writeln!(out, "  {} {}: {what}", e.at, e.who.name());
    }
    let ids: Vec<String> = p
        .thread(on)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e.comment())
        .map(|c| format!("  {} by {}: {}", c.id, party(p, c.by), clip(&c.body, 60)))
        .collect();
    if !ids.is_empty() {
        let _ = writeln!(out, "\nComments, to answer with `comment` in_reply_to:");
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
                    w.role,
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
        if !r.serves.is_empty() {
            extra.push(format!("serves {}", r.serves.join(", ")));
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
            let role = p.agent(a.assignee).map_or("unknown", |r| r.role.as_str());
            format!("  {role} {}", a.assignee)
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
    for id in t.spec_ids() {
        if let Some(record) = p.spec_entity(*id) {
            let _ = writeln!(out, "Specification: {} ({id})", record.spec.title);
        }
    }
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
                role(p, a.assignee),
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

pub(crate) fn inbox_lines(s: &Snapshot, only: Option<ProjectId>) -> Vec<String> {
    new_inbox_lines(s, only, None, &Default::default())
}

pub(crate) fn new_inbox_lines(
    s: &Snapshot,
    only: Option<ProjectId>,
    before: Option<&ProjectState>,
    global_before: &std::collections::BTreeSet<x100_core::fold::Key>,
) -> Vec<String> {
    Across::default()
        .update(&s.projects, &s.daemon)
        .iter()
        .filter(|i| only.is_none() || i.project == only || i.project.is_none())
        .filter(|i| {
            if i.project.is_none() {
                !global_before.contains(&i.waiting.key())
            } else {
                before.is_none_or(|p| {
                    !p.waiting()
                        .iter()
                        .any(|old| old.key() == i.waiting.key() && old.since == i.waiting.since)
                })
            }
        })
        .map(|i| {
            let p = i.project.and_then(|p| s.projects.get(&p));
            let card = match &i.waiting.kind {
                WaitingKind::Question { message } => p
                    .and_then(|p| p.message(*message))
                    .map(|m| format!("\n{}", x100_client::questions::display(&m.message)))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            format!(
                "{} · {} · since {} · {}\n    settle with {}{}",
                waiting::place(p),
                waiting::label(&i.waiting),
                words::moment(i.waiting.since),
                waiting::title(p, &s.daemon, &i.waiting),
                settle(&i.waiting.kind, i.project),
                card,
            )
        })
        .collect()
}

pub fn inbox(s: &Snapshot) -> String {
    let lines = inbox_lines(s, None);
    if lines.is_empty() {
        "Nothing waits for you.".into()
    } else {
        lines.join("\n") + "\n"
    }
}

pub fn team(p: &ProjectState, d: &DaemonState) -> String {
    let Some(ceo) = p.project().map(|x| x.ceo) else {
        return "No team yet.".into();
    };
    let mut out = String::new();
    let mut stack = vec![(ceo, 0usize)];
    while let Some((a, depth)) = stack.pop() {
        let Some(row) = p.row(a) else { continue };
        let task = row
            .task
            .map(|t| format!(" · on {}", task_named(p, t.task.id)))
            .unwrap_or_default();
        let driver = match row.driver {
            Some(dr) => format!(
                " · driver {} ({}, {})",
                dr.driver.id,
                output_log::driver_label(d, &dr.driver),
                words::driver_state(&dr.state)
            ),
            None => " · no driver".into(),
        };
        let builds = words::builds(
            row.agent.build_output.as_ref(),
            d.settings().build_output_cap,
        )
        .map(|b| format!(" · {b}"))
        .unwrap_or_default();
        let slots = if p.manages(a) {
            String::new()
        } else {
            format!(" · tasks {}", row.slots.words())
        };
        let _ = writeln!(
            out,
            "{}{} {} · {} · effort {}-{}{slots}{task}{driver}{builds}",
            "  ".repeat(depth),
            row.agent.role,
            a,
            words::agent_state(&row.agent.state),
            words::effort(row.effort.min()),
            words::effort(row.effort.max()),
        );
        for c in p.children(a).into_iter().rev() {
            stack.push((c, depth + 1));
        }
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
        "Budget: {}  change {{\"budget\": {}}} (micro-dollars)",
        words::money(s.budget),
        json(&s.budget)
    );
    let _ = writeln!(
        out,
        "Review merges before landing: {}  change {{\"merge_review\": {}}}",
        words::merge_review(s.review.merges),
        json(&s.review.merges)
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

pub fn activity(entries: &[PositionedEntry]) -> String {
    let mut out = String::new();
    for e in entries {
        let what = match &e.entry.body {
            ItemBody::Input {
                kind: InputKind::StartPack | InputKind::InitialContext,
                ..
            }
            | ItemBody::Usage { .. }
            | ItemBody::ToolOutput { .. } => continue,
            ItemBody::TurnStarted => "turn started".to_owned(),
            ItemBody::Input { text, .. } => format!("was given: {}", block(&clip_lines(text, 600))),
            ItemBody::Thinking { text } => format!("thinks: {}", block(&clip_lines(text, 600))),
            ItemBody::SubagentStart {
                call,
                kind,
                description,
                ..
            } => format!(
                "subagent {call}: started{}{}",
                kind.as_ref().map_or(String::new(), |k| format!(" ({k})")),
                description
                    .as_ref()
                    .map_or(String::new(), |d| format!(": {}", clip(d, 200)))
            ),
            ItemBody::SubagentEnd {
                call,
                how: SubEnd::Completed { summary },
            } => format!(
                "subagent {call}: ended{}",
                summary
                    .as_ref()
                    .map_or(String::new(), |s| format!(": {}", clip(s, 300)))
            ),
            ItemBody::SubagentEnd {
                call,
                how: SubEnd::Failed { detail },
            } => format!("subagent {call}: failed: {}", clip(detail, 300)),
            ItemBody::CaptureGap { call, why } => {
                let reason = match why {
                    Partial::SummaryOnly => "capture is the summary only".into(),
                    Partial::Unattributed => {
                        "its work is kept apart: no call could be joined to it".into()
                    }
                    Partial::Gap { detail } => {
                        format!("capture has a gap: {}", clip(detail, 200))
                    }
                };
                match call {
                    Some(call) => format!("subagent {call}: {reason}"),
                    None => reason,
                }
            }
            ItemBody::Text { text } => format!("says: {}", block(&clip_lines(text, 1_500))),
            ItemBody::ToolCall { name, input, .. } => {
                format!("calls {name} {}", clip(&input.to_string(), 300))
            }
            ItemBody::ToolResult {
                output, is_error, ..
            } => format!(
                "{}: {}",
                if *is_error { "error" } else { "result" },
                clip(output, 300)
            ),
            ItemBody::Command {
                command,
                output,
                exit_code,
                is_error,
                ..
            } => {
                let mut s = format!("ran `{}`", clip(command, 200));
                if let Some(code) = exit_code {
                    let _ = write!(s, " (exit {code})");
                } else if *is_error {
                    s.push_str(" (error)");
                }
                if let Some(output) = output
                    && !output.is_empty()
                {
                    let _ = write!(s, ": {}", clip(output, 200));
                }
                s
            }
            ItemBody::FileChange {
                changes, status, ..
            } => format!(
                "file change ({}): {}",
                status.as_deref().unwrap_or("done"),
                clip(&changes.to_string(), 200)
            ),
            ItemBody::Action { brief, .. } => {
                format!("action {}: {}", brief.kind, clip(&brief.text, 200))
            }
            ItemBody::Compaction { detail } => match detail {
                Some(d) => format!("compacted: {}", clip(d, 200)),
                None => "compacted".into(),
            },
            ItemBody::Warning { text } => format!("warning: {}", clip(text, 300)),
            ItemBody::Error { detail } => format!("error: {}", clip(detail, 300)),
            ItemBody::TurnEnded { how } => match how {
                TurnEnd::Completed => "turn ended".to_owned(),
                TurnEnd::Failed { detail } => format!("turn failed: {}", clip(detail, 300)),
                TurnEnd::Interrupted => "turn interrupted".to_owned(),
            },
            ItemBody::ModelChange { .. } => match e.entry.driver_id {
                Some(d) => format!("now on driver {d}"),
                None => "model changed".into(),
            },
            ItemBody::Post { text, .. }
            | ItemBody::LeadMessage { text, .. }
            | ItemBody::TaskNote { text, .. } => clip(text, 300),
            ItemBody::LeadReport { summary, .. }
            | ItemBody::Report { summary, .. }
            | ItemBody::Evidence { summary, .. } => clip(summary, 300),
            ItemBody::TaskOpened { title, .. } => clip(title, 300),
            ItemBody::Review { .. } => "review".into(),
            ItemBody::Progress { note, .. } => clip(note, 300),
        };
        let of = e
            .entry
            .parent_call
            .as_deref()
            .map_or(String::new(), |call| format!("[subagent {call}] "));
        let _ = writeln!(
            out,
            "@{} {} {of}{what}",
            e.position.0,
            words::moment(e.entry.at)
        );
    }
    if out.is_empty() {
        out.push_str("No activity.\n");
    }
    out
}

fn clip_lines(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &text[..i]),
        None => text.to_owned(),
    }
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
        let added = new_inbox_lines(&snapshot, Some(id), Some(&before), &Default::default());
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(added[0].to_lowercase().contains("paused"));
        assert!(
            new_inbox_lines(&snapshot, Some(id), Some(&current), &Default::default()).is_empty()
        );
        assert!(
            !inbox_lines(&snapshot, Some(id)).is_empty(),
            "full inbox still contains it"
        );
    }
}

#[cfg(test)]
mod lead_tests {
    use super::*;
    use x100_core::testing::fernleaf;

    const DEFERRED_WIRE_KEYS: [&str; 1] = ["chief_and_leads_below"];

    #[test]
    fn no_view_of_the_project_says_chief() {
        let f = fernleaf();
        let p = ProjectState::fold(&f.log).expect("the scenario folds");
        let d = DaemonState::default();
        let views = [
            ("chief", chief(&p)),
            ("chat", chat(&p, None)),
            ("specs", specs(&p)),
            ("team", team(&p, &d)),
            ("tasks", tasks(&p, false)),
            ("settings", settings(&p, &d).unwrap_or_default()),
            ("daemon_settings", daemon_settings(&d)),
        ];
        for (name, text) in views {
            let text = text.replace(DEFERRED_WIRE_KEYS[0], "").to_lowercase();
            assert!(!text.contains("chief"), "`{name}` says chief: {text}");
        }
    }
}
