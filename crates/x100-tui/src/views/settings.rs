use x100_client::words;
use x100_core::credential::Projects;

use super::Ctx;
use crate::page::{BOLD, DIM, GOOD, Page, Setting, Target, WARN, cell, span, spans};

fn review(page: &mut Page, s: &x100_core::project::Settings) {
    page.blank().heading("Review before merge");
    let waits = if s.merges_wait() { "on" } else { "off" };
    let chosen = match s.review.merges {
        None => format!("as Ask me about says: {waits}"),
        Some(_) => waits.to_owned(),
    };
    page.row(
        spans(vec![
            span(
                cell("  Review merges before landing", 32),
                Default::default(),
            ),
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
            span(cell("  Check before a merge", 32), Default::default()),
            span(check, BOLD),
        ]),
        Target::Setting(Setting::Check),
    );
    if s.review.check.is_some() {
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

fn after_merge(page: &mut Page, project: &x100_core::fold::Project) {
    page.blank().heading("After a merge into main");
    let setting = project
        .settings
        .after_merge
        .as_ref()
        .map_or_else(|| "none".to_owned(), words::after_merge);
    page.line(spans(vec![
        span(cell("  Command", 28), Default::default()),
        span(setting, BOLD),
    ]));
    let runs = &project.after_merge;
    if let Some((run, at)) = &runs.running {
        page.line(spans(vec![
            span(cell("  Under way", 28), Default::default()),
            span(
                format!(
                    "since {}, on main at {}",
                    words::moment(*at),
                    &run.commit.0[..run.commit.0.len().min(10)]
                ),
                BOLD,
            ),
        ]));
    }
    if let Some(last) = &runs.last {
        let style = if last.outcome.passed() { GOOD } else { WARN };
        page.line(spans(vec![
            span(cell("  Last run", 28), Default::default()),
            span(
                format!(
                    "{}, on main at {}: {}",
                    words::moment(last.at),
                    &last.commit.0[..last.commit.0.len().min(10)],
                    words::after_merge_outcome(&last.outcome)
                ),
                style,
            ),
        ]));
    }
    page.styled(
        "  Set with `x100 after-merge set`; one on this machine asks you first.",
        DIM,
    );
}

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
            span(cell("  Effort range", 28), Default::default()),
            span(
                format!(
                    "{} to {}",
                    words::effort(s.effort.min()),
                    words::effort(s.effort.max())
                ),
                BOLD,
            ),
        ]),
        Target::Setting(Setting::Effort),
    );
    page.row(
        spans(vec![
            span(cell("  Delegation depth", 28), Default::default()),
            span(s.max_delegation_depth.to_string(), BOLD),
            span("  delegations below the project lead, at most", DIM),
        ]),
        Target::Setting(Setting::MaxDelegationDepth),
    );
    page.row(
        spans(vec![
            span(cell("  Open children per run", 28), Default::default()),
            span(s.max_open_children.to_string(), BOLD),
            span("  delegated runs open at once, at most", DIM),
        ]),
        Target::Setting(Setting::MaxOpenChildren),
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
    page.row(
        spans(vec![
            span(cell("  Specs", 28), Default::default()),
            span(if s.specs { "On" } else { "Off" }, BOLD),
            span(
                format!(
                    "  {}/ on main · off hides it and task links · takes effect at each agent's next lease",
                    s.spec_dir
                ),
                DIM,
            ),
        ]),
        Target::Setting(Setting::Specs),
    );
    review(&mut page, s);
    page.blank().heading("Environment HTTP");
    for env in c.p.environments() {
        let base = env
            .http
            .as_ref()
            .map_or("No HTTP capability", |http| &http.config.base_url);
        page.row(
            spans(vec![
                span(format!("  {} · {:?}  ", env.name, env.purpose), BOLD),
                span(base.to_owned(), DIM),
            ]),
            Target::Setting(Setting::EnvironmentHttp(env.id)),
        );
    }
    page.styled(
        "  Enter edits the selected capability. Use a vault reference for authentication.",
        DIM,
    );
    after_merge(&mut page, project);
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
        let vault = match cr.vault {
            x100_core::credential::VaultScope::Global => "global vault",
            x100_core::credential::VaultScope::Project(_) => "project vault",
        };
        page.row(
            spans(vec![
                span(format!("  {}", cell(&cr.name, 22)), Default::default()),
                span(
                    format!("{vault} · {hosts} · {projects} · {}", cr.reference),
                    DIM,
                ),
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
    let model = c.d.settings().active_decision_model();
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
        "  The project lead also reflects by itself, on what you leave on here:",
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
