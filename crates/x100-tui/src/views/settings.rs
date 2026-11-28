//! The Settings tab: Ask me about, budgets, which harnesses may run with every model each offers,
//! credentials, the decision model and reflection. A credential's value is never shown: the daemon
//! never returns one.

use x100_client::words;
use x100_core::credential::Projects;
use x100_core::trial::{Arm, TrialChange, TrialState};

use super::Ctx;
use crate::page::{BOLD, DIM, GOOD, Page, Setting, Target, WARN, cell, span, spans};

/// Which merges wait for the builder, and the check command that must pass before a merge, with
/// which merges it gates (R7).
fn review(page: &mut Page, s: &x100_core::project::Settings) {
    page.blank().heading("Review before merge");
    let waits = match s.merge_review() {
        x100_core::review::MergeReview::None => "none",
        x100_core::review::MergeReview::Main => "into main",
        x100_core::review::MergeReview::All => "every merge",
    };
    let chosen = match s.review.merges {
        None => format!("as Ask me about says: {waits}"),
        Some(_) => waits.to_owned(),
    };
    page.row(
        spans(vec![
            span(cell("  Merges that wait for you", 28), Default::default()),
            span(chosen, BOLD),
        ]),
        Target::Setting(Setting::MergeReview),
    );
    let check = match &s.review.check {
        Some(c) => format!(
            "{} (stopped after {}{})",
            c.command,
            words::duration(c.limit),
            if c.network { ", with the network" } else { "" }
        ),
        None => "none".to_owned(),
    };
    page.row(
        spans(vec![
            span(cell("  Check before a merge", 28), Default::default()),
            span(check, BOLD),
        ]),
        Target::Setting(Setting::Check),
    );
    if let Some(c) = &s.review.check {
        let gates = match c.gates {
            x100_core::review::CheckGates::Every => "every merge",
            x100_core::review::CheckGates::Main => "into main only",
        };
        page.row(
            spans(vec![
                span(cell("  The check runs before", 28), Default::default()),
                span(gates, BOLD),
            ]),
            Target::Setting(Setting::CheckGates),
        );
        use x100_client::review::{
            GRANT_BROWSER, GRANT_NESTED_SANDBOX, GRANT_NETWORK, GRANT_SESSION_BUS, NO_CONTAINERS,
        };
        let on = |b: bool| if b { "on" } else { "off" }.to_owned();
        let browser = c
            .browser
            .as_ref()
            .map_or_else(|| "none".to_owned(), |b| b.display().to_string());
        for (grant, value, target) in [
            (GRANT_NETWORK, on(c.network), Setting::CheckNetwork),
            (
                GRANT_NESTED_SANDBOX,
                on(c.nested_sandbox),
                Setting::CheckNestedSandbox,
            ),
            (GRANT_BROWSER, browser, Setting::CheckBrowser),
            (
                GRANT_SESSION_BUS,
                on(c.session_bus),
                Setting::CheckSessionBus,
            ),
        ] {
            page.row(
                spans(vec![
                    span(
                        cell(&format!("  Check: {}", grant.label), 28),
                        Default::default(),
                    ),
                    span(value, BOLD),
                ]),
                Target::Setting(target),
            );
            page.styled(format!("    {}", grant.help), DIM);
        }
        page.styled(format!("  {NO_CONTAINERS}"), DIM);
        page.row(
            spans(vec![span("  Clear the check", Default::default())]),
            Target::Setting(Setting::ClearCheck),
        );
    }
    page.styled(
        "  A check that fails sends the work back; one that cannot run waits for you.",
        DIM,
    );
}

/// What the project's sandboxes show and are given besides the worktree (R12).
fn sandboxes(page: &mut Page, s: &x100_core::project::Settings) {
    page.blank().heading("The project's sandboxes");
    let setup = &s.sandbox;
    let shown = if setup.show.is_empty() {
        "nothing beyond the daemon's programs".to_owned()
    } else {
        setup
            .show
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let vars = if setup.env.is_empty() {
        "none".to_owned()
    } else {
        setup
            .env
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let room = setup
        .build_room
        .map_or_else(|| "none kept".to_owned(), |r| format!("{r} per build"));
    for (label, value) in [
        ("  Shown read-only", shown),
        ("  Variables", vars),
        ("  Disk for builds", room),
    ] {
        page.row(
            spans(vec![
                span(cell(label, 28), Default::default()),
                span(value, BOLD),
            ]),
            Target::Setting(Setting::Sandbox),
        );
    }
    page.styled(
        "  A path that holds credentials, such as ~/.cargo whole, is refused.",
        DIM,
    );
}

/// The paths of the builder's the project's agents were given (R16), each with how and when.
fn grants(page: &mut Page, p: &x100_core::fold::ProjectState) {
    page.blank().heading("Paths given to the agents");
    let mut any = false;
    for g in p.grants() {
        any = true;
        page.row(
            spans(vec![
                span(format!("  {}", g.grant.path.display()), BOLD),
                span(
                    format!("  {}", x100_client::wording::grant_detail(p, g)),
                    DIM,
                ),
            ]),
            Target::Grant(g.grant.path.clone()),
        );
    }
    if !any {
        page.styled("  None.", DIM);
    }
    page.styled(
        "  Name a file or folder with @ in a message to give it; Tab completes a path after @. x \
         takes the selected one back.",
        DIM,
    );
}

fn on(flag: bool) -> &'static str {
    if flag { "[x]" } else { "[ ]" }
}

pub fn page(c: &Ctx, ig: &crate::integrations::Integrations) -> Page {
    let mut page = Page::new();
    let Some(project) = c.p.project() else {
        return page;
    };
    let s = &project.settings;
    page.styled(
        "Enter changes the selected setting. c adds a credential, v replaces its value, x removes it.",
        DIM,
    );
    page.styled(
        "x100's own settings, the same for every project, are a page of their own: Ctrl-G.",
        DIM,
    );
    page.blank().heading("This project");
    let initialization = words::Initialization::of(project);
    page.line(spans(vec![
        span(cell("  Initialization", 28), Default::default()),
        span(initialization.value(), BOLD),
        span(format!("  {}", initialization.meaning()), DIM),
    ]));
    page.row(
        spans(vec![
            span(cell("  Ask me about", 28), Default::default()),
            span(words::ask_me_about(s.ask_me_about), BOLD),
        ]),
        Target::Setting(Setting::AskMeAbout),
    );
    page.row(
        spans(vec![
            span(cell("  Project budget", 28), Default::default()),
            span(words::money(s.budget), BOLD),
        ]),
        Target::Setting(Setting::Budget),
    );
    page.row(
        spans(vec![
            span(cell("  Lab share of the budget", 28), Default::default()),
            span(format!("{}%", s.lab_share.value()), BOLD),
        ]),
        Target::Setting(Setting::LabShare),
    );
    page.row(
        spans(vec![
            span(cell("  Trial before commit", 28), Default::default()),
            span(if s.trial_before_commit { "On" } else { "Off" }, BOLD),
        ]),
        Target::Setting(Setting::TrialBeforeCommit),
    );
    let remote_val = match (s.remote_repo, &project.repository) {
        (true, Some(repo)) => format!("On ({repo}, auto-pull & push)"),
        (true, None) => "On (auto-pull & push)".to_owned(),
        (false, Some(repo)) => format!("Off ({repo} paused)"),
        (false, None) => "Off (creates private GitHub repo on enable)".to_owned(),
    };
    page.row(
        spans(vec![
            span(cell("  Remote repository", 28), Default::default()),
            span(remote_val, BOLD),
        ]),
        Target::Setting(Setting::RemoteRepo),
    );
    review(&mut page, s);
    sandboxes(&mut page, s);
    grants(&mut page, c.p);
    objective(&mut page, c);
    page.blank()
        .heading("Harnesses x100 may use, with every model each offers");
    for h in c.d.harnesses() {
        let models: Vec<&str> = h.models.iter().map(|m| m.model.0.as_str()).collect();
        let cooling: Vec<&str> = h
            .models
            .iter()
            .filter(|m| {
                let of = x100_core::harness::HarnessModel {
                    harness: h.id,
                    model: m.model.clone(),
                };
                c.d.cooling_off(&of).is_some()
            })
            .map(|m| m.model.0.as_str())
            .collect();
        let cooling = if cooling.is_empty() {
            String::new()
        } else {
            format!("  (cooling off: {})", cooling.join(", "))
        };
        page.row(
            spans(vec![
                span(
                    format!("  {} ", on(s.allowed.contains(&h.id))),
                    Default::default(),
                ),
                span(words::harness(c.d, h.id), Default::default()),
                span(format!("  {}", models.join(", ")), DIM),
                span(cooling, WARN),
            ]),
            Target::Setting(Setting::Allow(h.id)),
        );
    }
    page.blank().heading("Credentials (values are never shown)");
    let mut any = false;
    for rec in c.d.credentials() {
        any = true;
        let cr = &rec.credential;
        let hosts = if cr.scope.hosts.is_empty() {
            "no hosts".to_owned()
        } else {
            cr.scope
                .hosts
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        };
        let projects = match &cr.scope.projects {
            Projects::All => "all projects".to_owned(),
            Projects::Only(set) => format!("{} projects", set.len()),
        };
        let vault = match cr.vault_scope() {
            x100_core::credential::VaultScope::Global => "global vault",
            x100_core::credential::VaultScope::Project(_) => "project vault",
        };
        page.row(
            spans(vec![
                span(format!("  {}", cell(&cr.name, 22)), Default::default()),
                span(format!("{vault} · {hosts} · {projects}"), DIM),
            ]),
            Target::Credential(cr.reference),
        );
        if !cr.scope.commands.is_empty() {
            page.text(format!(
                "      commands: {}",
                cr.scope
                    .commands
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    if !any {
        page.text("  None.");
    }

    page.blank().heading("Decision model");
    let model = c.d.settings().decision_model.as_ref();
    page.row(
        spans(vec![
            span("  ", Default::default()),
            match model {
                Some(m) => span(
                    format!("{} connected", words::decision_provider(m.provider)),
                    GOOD,
                ),
                None => span("None connected. Enter connects one, with an API key.", DIM),
            },
        ]),
        Target::Setting(Setting::DecisionModel),
    );

    page.blank().heading("Reflection");
    page.row(
        spans(vec![span("  Reflect now", BOLD)]),
        Target::Setting(Setting::ReflectNow),
    );
    page.styled(
        "  The chief also reflects by itself, on what you leave on here:",
        DIM,
    );
    use x100_core::signal::AutoTrigger;
    for (when, label) in [
        (AutoTrigger::RoundEnd, "At the end of each round"),
        (AutoTrigger::Stalled, "When the score stalls"),
        (AutoTrigger::Accepted, "After your task is accepted"),
    ] {
        page.row(
            spans(vec![
                span(
                    format!("  {} ", on(s.reflection.on(when))),
                    Default::default(),
                ),
                span(label, Default::default()),
            ]),
            Target::Setting(Setting::Reflect(when)),
        );
    }
    page.row(
        spans(vec![
            span(cell("  On a schedule", 28), Default::default()),
            span(words::reflect_every(s.reflection.every), BOLD),
        ]),
        Target::Setting(Setting::ReflectEvery),
    );
    page.styled(
        "  Each starts only when something new was signalled since the last reflection.",
        DIM,
    );
    page.row(
        spans(vec![
            span(
                cell("  The chief reshapes the team", 32),
                Default::default(),
            ),
            span(
                if s.reflection.reshape_team {
                    "On"
                } else {
                    "Off"
                },
                BOLD,
            ),
        ]),
        Target::Setting(Setting::ReshapeTeam),
    );
    page.styled(
        if s.reflection.reshape_team {
            "  On: a team change from a reflection, citing its signals, is applied at once. \
             Team shows each one, where x reverts it."
        } else {
            "  Off: each team change the chief proposes waits for your approval."
        },
        DIM,
    );
    let mut trials: Vec<_> = c.p.trials().collect();
    trials.sort_by_key(|t| (t.proposed, t.trial.id));
    if trials.is_empty() {
        page.text("  No trials yet.");
    }
    for t in trials {
        page.text(format!(
            "  {} · {}",
            trial_change(c, &t.trial.change),
            trial_state(t.state)
        ));
        let score = |arm: Arm| {
            let runs: Vec<_> = t.runs.iter().filter(|r| r.arm == arm).collect();
            if runs.is_empty() {
                return "no runs".to_owned();
            }
            let passed: u32 = runs.iter().map(|r| r.checks_passed).sum();
            let total: u32 = runs.iter().map(|r| r.checks_total).sum();
            format!("{passed}/{total} checks, {} runs", runs.len())
        };
        if !t.runs.is_empty() {
            page.text(format!(
                "      without: {} · with: {}",
                score(Arm::Baseline),
                score(Arm::Changed)
            ));
        }
        if let Some(why) = &t.why {
            page.paragraph(why, "      ", c.width);
        }
    }
    super::integrations::section(&mut page, c, ig);
    page.blank().styled(words::version_tag(), DIM);
    page
}

fn objective(page: &mut Page, c: &Ctx) {
    use x100_client::objective;
    page.blank().heading("Objective");
    let record = c.p.objective();
    match record {
        None => {
            page.row(
                spans(vec![
                    span(cell("  Objective", 28), Default::default()),
                    span("None. Enter sets one.", DIM),
                ]),
                Target::Setting(Setting::Objective),
            );
        }
        Some(r) => {
            let o = &r.objective;
            page.row(
                spans(vec![
                    span(cell("  Command", 28), Default::default()),
                    span(o.command.clone(), BOLD),
                ]),
                Target::Setting(Setting::Objective),
            );
            let dir = o.dir.display().to_string();
            page.text(format!(
                "{}{}",
                cell("  Runs in", 28),
                if dir.is_empty() {
                    "the project's root".to_owned()
                } else {
                    dir
                }
            ));
            page.paragraph(&objective::limits(o), &" ".repeat(28), c.width);
            page.row(
                spans(vec![span("  Clear the objective", Default::default())]),
                Target::Setting(Setting::ClearObjective),
            );
        }
    }
    page.paragraph(
        &objective::hidden_line(record.map(|r| &r.hidden)),
        "  ",
        c.width,
    );
    for l in crate::page::wrap(objective::ABOUT, c.width.saturating_sub(2).max(8)) {
        page.styled(format!("  {l}"), DIM);
    }
}

pub fn trial_change(c: &Ctx, change: &TrialChange) -> String {
    match change {
        TrialChange::EditSkill { skill, .. } => format!("a change to the skill {}", skill.name.0),
        TrialChange::NewSkill { skill, .. } => format!("a new skill, {}", skill.name.0),
        TrialChange::CompactMemory { agent, .. } => {
            format!("compacting {}'s memory", super::role(c.p, *agent))
        }
    }
}

pub fn trial_state(state: TrialState) -> &'static str {
    match state {
        TrialState::Proposed => "Proposed",
        TrialState::Running => "Running",
        TrialState::Scored(x100_core::trial::Verdict::Supports) => "Scored, supports the change",
        TrialState::Scored(_) => "Scored, does not support the change",
        TrialState::Committed => "Committed",
        TrialState::Discarded => "Discarded",
        TrialState::Stopped => "Stopped",
    }
}
