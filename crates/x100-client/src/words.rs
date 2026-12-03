//! How records read on screen, in the words `PRODUCT.md` uses.

use x100_core::action::{AskMeAbout, Risk};
use x100_core::agent::{AgentState, Waiting};
use x100_core::appearance::{Appearance, Hue, Outline};
use x100_core::capacity::{Account, Priority};
use x100_core::decision::DecisionProvider;
use x100_core::driver::{ContextFill, DriverState, DriverWait};
use x100_core::effort::Effort;
use x100_core::fold::DaemonState;
use x100_core::harness::Tier;
use x100_core::id::{HarnessId, MachineId};
use x100_core::money::Money;
use x100_core::rating::Difficulty;
use x100_core::spec::{SpecKind, SpecStatus};
use x100_core::time::Timestamp;

pub fn effort(e: Effort) -> &'static str {
    match e {
        Effort::Low => "Low",
        Effort::Medium => "Medium",
        Effort::High => "High",
        Effort::Max => "Max",
    }
}

/// A model's tier, as a noun phrase.
pub fn tier(t: Tier) -> &'static str {
    match t {
        Tier::Small => "the small tier",
        Tier::Mid => "the mid tier",
        Tier::Top => "the top tier",
    }
}

/// A rating of the builder's first message, as an adjective.
pub fn difficulty(d: Difficulty) -> &'static str {
    match d {
        Difficulty::Easy => "easy",
        Difficulty::Medium => "medium",
        Difficulty::Hard => "hard",
        Difficulty::VeryHard => "very hard",
    }
}

pub fn harness(daemon: &DaemonState, id: HarnessId) -> String {
    let Some(h) = daemon.harness(id) else {
        return "Unknown harness".into();
    };
    match &h.label {
        Some(label) => format!("{} \u{b7} {label}", h.kind.name()),
        None => h.kind.name().into(),
    }
}

/// Concise label for a configured harness account in Settings: provider name plus account label,
/// login path, or auth method when needed to distinguish accounts.
pub fn harness_account(daemon: &DaemonState, h: &x100_core::harness::Harness) -> String {
    let base = match &h.kind {
        x100_core::harness::HarnessKind::ClaudeCode
        | x100_core::harness::HarnessKind::ClaudeCodeTerminal => "Claude Code",
        x100_core::harness::HarnessKind::Codex | x100_core::harness::HarnessKind::CodexTerminal => {
            "Codex"
        }
        x100_core::harness::HarnessKind::Antigravity
        | x100_core::harness::HarnessKind::AntigravityLogin => "Antigravity",
        x100_core::harness::HarnessKind::Custom { name } => name.as_str(),
    };
    if let Some(label) = &h.label {
        return format!("{base} \u{b7} {label}");
    }
    let siblings = daemon
        .harnesses()
        .filter(|other| other.is_configured() && other.kind.provider() == h.kind.provider())
        .count();
    if let Some(login) = &h.login {
        if siblings > 1 {
            let short = std::path::Path::new(&login.0)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&login.0);
            return format!("{base} \u{b7} {short}");
        }
        return base.to_owned();
    }
    if h.credential.is_some() {
        return format!("{base} \u{b7} API key");
    }
    base.to_owned()
}

/// Whose allowance a usage window is: the harnesses on a login, named with the login's
/// directory, or a headless harness's own account.
pub fn account(daemon: &DaemonState, account: &Account) -> String {
    match account {
        Account::Login(login) => {
            let on: Vec<String> = daemon
                .harnesses()
                .filter(|h| h.login.as_ref() == Some(login))
                .map(|h| harness(daemon, h.id))
                .collect();
            match on.is_empty() {
                true => format!("the login at {}", login.0),
                false => format!("{} login ({})", on.join(", "), login.0),
            }
        }
        Account::Harness(id) => format!("{} account", harness(daemon, *id)),
    }
}

pub fn priority(p: Priority) -> &'static str {
    match p {
        Priority::Urgent => "urgent",
        Priority::Normal => "normal",
        Priority::Later => "later",
    }
}

pub fn decision_provider(provider: DecisionProvider) -> &'static str {
    match provider {
        DecisionProvider::Gemini => "Gemini Decision 1",
        DecisionProvider::OpenAi => "OpenAI Decisions",
        DecisionProvider::Jev => "Jev, by TypeSafe AI",
    }
}

pub fn outline(o: Outline) -> &'static str {
    match o {
        Outline::Circle => "Circle",
        Outline::Square => "Square",
        Outline::Hexagon => "Hexagon",
        Outline::Diamond => "Diamond",
        Outline::Octagon => "Octagon",
        Outline::Triangle => "Triangle",
        Outline::Shield => "Shield",
        Outline::Capsule => "Capsule",
    }
}

/// A colour's name, or "No color" for the text colour every agent starts from. Spelled as the
/// popover's Color tab is.
pub fn hue(h: Option<Hue>) -> &'static str {
    match h {
        None => "No color",
        Some(Hue::Red) => "Red",
        Some(Hue::Orange) => "Orange",
        Some(Hue::Yellow) => "Yellow",
        Some(Hue::Green) => "Green",
        Some(Hue::Teal) => "Teal",
        Some(Hue::Blue) => "Blue",
        Some(Hue::Violet) => "Violet",
        Some(Hue::Pink) => "Pink",
    }
}

/// "a teal hexagon", or "a plain circle" without a colour.
pub fn look(a: Appearance) -> String {
    let colour = match a.hue {
        None => "plain".to_owned(),
        Some(_) => hue(a.hue).to_lowercase(),
    };
    format!("a {colour} {}", outline(a.outline).to_lowercase())
}

pub fn machine(daemon: &DaemonState, id: MachineId) -> String {
    daemon
        .machines()
        .find(|m| m.id == id)
        .map_or_else(|| "Unknown machine".into(), |m| m.name.clone())
}

/// What an agent is doing, when it has no task to name.
pub fn agent_state(state: &AgentState) -> &'static str {
    match state {
        AgentState::Planned => "Not started",
        AgentState::Working => "Working",
        AgentState::Waiting(Waiting::OnWaits) => "Waiting on inbox",
        AgentState::Waiting(Waiting::ForDriver(why))
            if matches!(DriverWait::of(why), DriverWait::Queued { .. }) =>
        {
            "Queued"
        }
        AgentState::Waiting(Waiting::ForDriver(_)) => "Waiting for a driver",
        AgentState::Idle => "Idle",
        AgentState::Retired => "Retired",
    }
}

pub fn driver_state(state: &DriverState) -> &'static str {
    match state {
        DriverState::Starting => "Starting",
        DriverState::Running => "Running",
        DriverState::Warm => "Warm",
        DriverState::Compacting => "Compacting",
        DriverState::HandingOff(_) => "Handing off",
        DriverState::Ended(_) => "Ended",
        DriverState::Failed(_) => "Failed",
    }
}

/// Dollars and cents. Spend that rounds to no cents is shown as under a cent, not as nothing: a
/// small task on a cheap model costs a fraction of one.
pub fn money(m: Money) -> String {
    let cents = (m.micros() + 5_000) / 10_000;
    if cents == 0 && m.micros() > 0 {
        return "<$0.01".into();
    }
    format!("${}.{:02}", cents / 100, cents % 100)
}

pub fn context(fill: Option<ContextFill>) -> String {
    match fill {
        Some(f) if f.window > 0 => format!("{}%", f.used * 100 / f.window),
        _ => "-".into(),
    }
}

/// What an agent's builds take on the disk, for a row of the team: `builds 12.3 GB`, and past the
/// daemon's cap on it, `builds 41.0 GB (over the 30.0 GB cap)`. `None` before it was measured, or
/// when there is nothing.
pub fn builds(
    output: Option<&x100_core::sandbox::BuildOutput>,
    cap: x100_core::capacity::ByteCount,
) -> Option<String> {
    let output = output?;
    let total = output.total();
    if total.0 == 0 {
        return None;
    }
    let least = if output.partial { "at least " } else { "" };
    Some(if cap.0 > 0 && total > cap {
        format!("builds {least}{total} (over the {cap} cap)")
    } else {
        format!("builds {least}{total}")
    })
}

pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} B"),
        1_000..1_000_000 => format!("{} KB", bytes.div_ceil(1_000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// A file's kind, from its media type.
pub fn kind(media_type: &str) -> String {
    let (top, sub) = media_type.split_once('/').unwrap_or((media_type, ""));
    match (top, sub) {
        ("image", _) => "Image".into(),
        (_, "pdf") => "PDF".into(),
        (_, "markdown") => "Markdown".into(),
        ("text", _) => "Text".into(),
        (_, "json") => "JSON".into(),
        (_, "zip") => "Archive".into(),
        _ if sub.is_empty() => "File".into(),
        _ => sub.to_uppercase(),
    }
}

/// A media type for a file the builder attaches, from its extension.
pub fn media_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("bmp") => "image/bmp",
        Some("pdf") => "application/pdf",
        Some("md") => "text/markdown",
        Some("txt" | "log") => "text/plain",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/// What a project is called wherever it shows: its name, or "Untitled" until its CEO sets it up.
/// Not "New project", which is what the control under the list says.
pub fn project_name(p: Option<&x100_core::fold::ProjectState>) -> String {
    p.and_then(|p| p.project())
        .and_then(|p| p.name())
        .unwrap_or("Untitled")
        .to_owned()
}

pub fn agents(n: usize) -> String {
    if n == 1 {
        "1 agent".into()
    } else {
        format!("{n} agents")
    }
}

/// The three specs, as the Specs tab names them.
pub fn spec_name(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "Business requirements",
        SpecKind::Prd => "Product requirements",
        SpecKind::Add => "Architecture design",
    }
}

/// A spec's status as every client names it.
pub fn spec_status(status: SpecStatus) -> &'static str {
    match status {
        SpecStatus::Draft => "Draft",
        SpecStatus::Approved => "Approved",
        SpecStatus::Withdrawn => "Withdrawn",
    }
}

/// Where a trial stands, in the app's reflection view and the terminal's: a dropped trial is
/// "Dropped", as the Log says.
pub fn trial_state(state: x100_core::trial::TrialState) -> &'static str {
    use x100_core::trial::{TrialState as S, Verdict};
    match state {
        S::Proposed => "Proposed",
        S::Running => "Running",
        S::Scored(Verdict::Supports) => "Scored: supports the change",
        S::Scored(Verdict::DoesNotSupport) => "Scored: does not support the change",
        S::Committed => "Committed",
        S::Discarded => "Dropped",
        S::Stopped => "Stopped",
    }
}

/// The chief's chat pick: a model and effort the builder chose, or Auto, and whether every other
/// agent is fixed to its model. A pick may leave either to the router.
pub fn chat_pick(pick: Option<&x100_core::message::ChatPick>) -> String {
    let Some(pick) = pick else {
        return "Auto, the router chooses".into();
    };
    let alone = chat_pick_alone(pick);
    if pick.fix_subagents {
        format!("{alone}, subagents fixed to it")
    } else {
        alone
    }
}

/// A chat pick's model and effort, without whether subagents are fixed to it.
pub fn chat_pick_alone(pick: &x100_core::message::ChatPick) -> String {
    let model = pick
        .model
        .as_ref()
        .map_or("the router's choice of model".to_owned(), |m| m.0.clone());
    let effort = pick
        .effort
        .map_or("the router's choice of effort".to_owned(), |e| {
            format!("{} effort", effort(e).to_lowercase())
        });
    format!("{model} at {effort}")
}

pub fn spec_short(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "Business",
        SpecKind::Prd => "Product",
        SpecKind::Add => "Tech",
    }
}

pub fn spec_abbreviation(kind: SpecKind) -> &'static str {
    match kind {
        SpecKind::Brd => "BRD",
        SpecKind::Prd => "PRD",
        SpecKind::Add => "ADD",
    }
}

pub fn ask_me_about(level: AskMeAbout) -> &'static str {
    match level {
        AskMeAbout::Nothing => "Nothing",
        AskMeAbout::HighRiskOnly => "High risk only",
        AskMeAbout::MediumAndUp => "Medium and up",
        AskMeAbout::EveryDecision => "Every decision",
    }
}

/// Which merges wait for the builder, as Settings names the choice. `None` follows Ask me about.
pub fn merge_review(review: Option<x100_core::review::MergeReview>) -> &'static str {
    use x100_core::review::MergeReview as M;
    match review {
        None => "as Ask me about says",
        Some(M::None) => "none",
        Some(M::Main) => "the chief's report into main",
        Some(M::All) => "every merge",
    }
}

pub fn risk(risk: Risk) -> &'static str {
    match risk {
        Risk::Low => "Low risk",
        Risk::Medium => "Medium risk",
        Risk::High => "High risk",
    }
}

/// An amount the builder typed, in dollars: `50`, `12.5`, `$12.50`.
pub fn parse_money(text: &str) -> Option<Money> {
    let text = text.trim().trim_start_matches('$').replace(',', "");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    if whole.is_empty() && fraction.is_empty() || fraction.len() > 6 {
        return None;
    }
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if !digits(whole) || !digits(fraction) {
        return None;
    }
    let dollars: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let micros: u64 = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<6}").parse().ok()?
    };
    dollars
        .checked_mul(1_000_000)?
        .checked_add(micros)
        .map(Money::from_micros)
}

/// Tokens in thousands and millions.
pub fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

/// A moment as `12 Nov 09:00:03`, in UTC: the log's clock is the daemon's, and a machine's time
/// zone is not known to it.
pub fn moment(at: Timestamp) -> String {
    let secs = at.as_millis() / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{day} {} {:02}:{:02}:{:02}",
        MONTHS[(month - 1) as usize],
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Which way an objective's score should go, as a phrase.
pub fn direction(d: x100_core::objective::Direction) -> &'static str {
    match d {
        x100_core::objective::Direction::Higher => "higher is better",
        x100_core::objective::Direction::Lower => "lower is better",
    }
}

/// A score as the builder reads it: as printed, without a run of noise digits.
pub fn score(s: x100_core::objective::Score) -> String {
    let v = s.get();
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let text = format!("{v:.4}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Why a round ended.
pub fn round_end(end: &x100_core::objective::RoundEnd) -> &'static str {
    match end {
        x100_core::objective::RoundEnd::Reported { .. } => "the chief reported",
        x100_core::objective::RoundEnd::Budget => "its budget was spent",
        x100_core::objective::RoundEnd::Time => "its time ran out",
    }
}

/// What a run of the objective's command gave.
pub fn eval(outcome: &x100_core::objective::EvalOutcome) -> String {
    use x100_core::objective::{EvalFailure, EvalOutcome};
    match outcome {
        EvalOutcome::Score(s) => score(*s),
        EvalOutcome::Failed(EvalFailure::NoScore { exit: Some(code) }) => {
            format!("no score (exit {code})")
        }
        EvalOutcome::Failed(EvalFailure::NoScore { exit: None }) => {
            "no score (stopped by a signal)".into()
        }
        EvalOutcome::Failed(EvalFailure::TimedOut) => "timed out".into(),
        EvalOutcome::Failed(EvalFailure::CouldNotRun { why }) => format!("could not run: {why}"),
    }
}

/// How an after-merge run ended, after "the after-merge command on main at …".
pub fn after_merge_outcome(o: &x100_core::after_merge::AfterMergeOutcome) -> String {
    use x100_core::after_merge::AfterMergeOutcome as O;
    match o {
        O::Passed => "passed".into(),
        O::Failed { exit: Some(code) } => format!("failed, exit {code}"),
        O::Failed { exit: None } => "failed, stopped by a signal".into(),
        O::TimedOut => "ran past its limit and was stopped".into(),
        O::CouldNotRun { why } => format!("could not run: {why}"),
        O::Lost { why } => format!("ended unseen: {why}; main runs again"),
    }
}

/// The after-merge setting in a line: the command, where it runs and its limits.
pub fn after_merge(a: &x100_core::after_merge::AfterMerge) -> String {
    let place = if a.on_host {
        "on this machine as you, outside every sandbox".to_owned()
    } else if a.network {
        "in a sandbox with the network".to_owned()
    } else {
        "in a sandbox".to_owned()
    };
    format!(
        "`{}`, {place}, {} after main's last merge, stopped after {}",
        a.command,
        duration(a.quiet_for),
        duration(a.timeout)
    )
}

/// What the builder is asked before an after-merge command runs on the host: every interface
/// asks it, and none sets one without a yes.
pub fn after_merge_on_host_question(a: &x100_core::after_merge::AfterMerge) -> String {
    format!(
        "Run `{}` on this machine as you, outside every sandbox, after x100 merges into main? It \
         can do anything you can, and it goes on running if the daemon stops.",
        a.command
    )
}

/// A length of time, short: `45s`, `4m 5s`, `1h 30m`, and `<1s` for less than a second.
pub fn duration(d: std::time::Duration) -> String {
    match d.as_secs() {
        0 => "<1s".into(),
        s @ 1..60 => format!("{s}s"),
        s @ 60..3_600 if s % 60 == 0 => format!("{}m", s / 60),
        s @ 60..3_600 => format!("{}m {}s", s / 60, s % 60),
        s if s % 3_600 == 0 => format!("{}h", s / 3_600),
        s => format!("{}h {}m", s / 3_600, s % 3_600 / 60),
    }
}

/// A length of time the builder typed, as [`duration`] writes one: `90s`, `10m`, `1h 30m`. A bare
/// number is minutes.
/// The project's sandbox setup as the builder writes it in three fields: the paths shown, each
/// on its own or separated by `:` as on a search path; the variables as `NAME=value` separated by
/// spaces; and the build room as gigabytes, such as `40G`, or `none`. `Err` says which field
/// cannot be read; the daemon says what else is wrong.
pub fn parse_sandbox_setup(
    show: &str,
    env: &str,
    room: &str,
) -> Result<x100_core::sandbox::SandboxSetup, String> {
    let show = show
        .split([':', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(std::path::PathBuf::from)
        .collect();
    let mut vars = std::collections::BTreeMap::new();
    for pair in env.split_whitespace() {
        let (k, v) = pair
            .split_once('=')
            .ok_or_else(|| format!("\u{201c}{pair}\u{201d} is not NAME=value"))?;
        vars.insert(k.to_owned(), v.to_owned());
    }
    let room = room.trim().to_ascii_lowercase();
    let build_room = match room.as_str() {
        "" | "none" => None,
        r => {
            let n = r.trim_end_matches("gb").trim_end_matches('g').trim();
            let gib: u64 = n
                .parse()
                .map_err(|_| format!("\u{201c}{r}\u{201d} is not a size: write it as 40G"))?;
            Some(x100_core::capacity::ByteCount::gib(gib))
        }
    };
    Ok(x100_core::sandbox::SandboxSetup {
        show,
        env: vars,
        build_room,
    })
}

pub fn parse_duration(text: &str) -> Option<std::time::Duration> {
    let text = text.trim().to_ascii_lowercase();
    if text.is_empty() {
        return None;
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return text
            .parse::<u64>()
            .ok()?
            .checked_mul(60)
            .map(std::time::Duration::from_secs);
    }
    let mut secs: u64 = 0;
    let mut number = String::new();
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c {
            's' => 1,
            'm' => 60,
            'h' => 3_600,
            _ => return None,
        };
        let n: u64 = std::mem::take(&mut number).parse().ok()?;
        secs = secs.checked_add(n.checked_mul(unit)?)?;
    }
    number
        .is_empty()
        .then_some(std::time::Duration::from_secs(secs))
}

/// When one of reflection's triggers starts one, as the end of "Turned on reflection ...".
pub fn auto_trigger(t: x100_core::signal::AutoTrigger) -> &'static str {
    use x100_core::signal::AutoTrigger as T;
    match t {
        T::RoundEnd => "at the end of each round",
        T::Stalled => "when the score stalls for two rounds",
        T::Accepted => "after the chief's report on your task is accepted",
    }
}

/// The reflection schedule.
pub fn reflect_every(e: x100_core::signal::ReflectEvery) -> &'static str {
    use x100_core::signal::ReflectEvery as E;
    match e {
        E::Off => "off",
        E::SixHours => "every 6 hours",
        E::Daily => "daily",
    }
}

/// A signal as one line for an agent's page or a task's: what it is, how strong, and its words.
pub fn signal(s: &x100_core::signal::Signal) -> String {
    use x100_core::signal::Strength;
    let strength = match s.strength {
        Strength::Weak => "weak",
        Strength::Medium => "medium",
        Strength::Strong => "strong",
    };
    let mut line = format!("#{} {}, {strength}", s.seq.0, s.kind.words());
    if !s.words.is_empty() {
        line.push_str(": ");
        line.push_str(&s.words);
    }
    line
}

/// What a window still connecting to the daemon says, once that has taken a while: the step it
/// waits on, and why the last try failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connecting {
    /// The client's step; `None` once the client holds the daemon's state and the window has not
    /// taken it.
    pub awaiting: Option<crate::Awaiting>,
    pub last_error: Option<String>,
}

impl Connecting {
    /// What the window says until its projects fill in.
    pub const START: &'static str = "Connecting to the daemon…";

    pub fn says(&self) -> String {
        use crate::Awaiting;
        let step = match self.awaiting {
            Some(Awaiting::Connection) => "Nothing has answered yet, and x100 keeps trying.",
            Some(Awaiting::Handshake) => "Connected, and waiting for the daemon to say hello.",
            Some(Awaiting::Snapshot) => "Connected, and receiving the daemon's state.",
            None => "The daemon's state is here, and the window has not taken it yet.",
        };
        let mut said = format!("{} {step}", Self::START);
        if self.awaiting.is_some()
            && let Some(why) = &self.last_error
        {
            said.push_str(&format!(" The last try: {why}."));
        }
        said
    }
}

/// Whether a project is initialized, which its team waits for, in the words every client shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Initialization {
    /// The chief has not named the project yet.
    NotSetUp,
    /// Named, and not initialized yet: no lead or worker can join.
    NotInitialized,
    Initialized,
}

impl Initialization {
    pub fn of(project: &x100_core::fold::Project) -> Self {
        if !project.is_set_up() {
            Self::NotSetUp
        } else if project.is_initialized() {
            Self::Initialized
        } else {
            Self::NotInitialized
        }
    }

    /// The state in a few words, such as "not initialized", for a list or a line.
    pub fn word(self) -> &'static str {
        match self {
            Self::NotSetUp => "not set up",
            Self::NotInitialized => "not initialized",
            Self::Initialized => "initialized",
        }
    }

    /// The state as a value on its own, such as "Not initialized".
    pub fn value(self) -> &'static str {
        match self {
            Self::NotSetUp => "Not set up",
            Self::NotInitialized => "Not initialized",
            Self::Initialized => "Initialized",
        }
    }

    /// What the state means for the team.
    pub fn meaning(self) -> &'static str {
        match self {
            Self::NotSetUp => "The chief sets the project up first, then initializes it.",
            Self::NotInitialized => {
                "No lead or worker joins the team until the chief initializes the project with \
                 `initialize_project`. An imported folder needs its BRD, PRD and ADD written first."
            }
            Self::Initialized => "The project is initialized, so the chief can form its team.",
        }
    }
}

/// The tag at the foot of Settings in both clients, such as "x100 0.1.0-dev · build e313f776cd85":
/// the workspace's version and the build id a client and a daemon compare, so a builder reporting
/// a problem can say exactly which x100 they run.
pub fn version_tag() -> String {
    format!("x100 {} · build {}", x100_proto::VERSION, x100_proto::BUILD)
}

/// One step of an agent's activity as a line: its verb, then what it acted on. A target that
/// already opens with the verb, as a harness's own description of a command often does ("Run
/// the tests", "Reading the log"), says it once, so the line never reads "Run Run the tests".
pub fn step(verb: &str, target: &str) -> String {
    let target = target.trim();
    if target.is_empty() {
        return verb.to_owned();
    }
    if opens_with_verb(verb, target) {
        let mut chars = target.chars();
        return match chars.next() {
            Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
            None => verb.to_owned(),
        };
    }
    format!("{verb} {target}")
}

/// Whether `target`'s first word is `verb` or one of its forms: "run", "runs", "running".
fn opens_with_verb(verb: &str, target: &str) -> bool {
    // A verb of several words ("Set up project") is matched whole, against as many words.
    let verb = verb.to_lowercase();
    let lower = target.to_lowercase();
    // Only a space ends the verb: "run.sh" and "read_me.rs" are names, not the verb.
    let whole = lower
        .strip_prefix(&verb)
        .is_some_and(|rest| rest.chars().next().is_none_or(char::is_whitespace));
    whole || word_form(&verb, first_word(&lower))
}

fn first_word(text: &str) -> &str {
    text.split(char::is_whitespace).next().unwrap_or("")
}

fn word_form(verb: &str, word: &str) -> bool {
    if verb.contains(' ') || word.is_empty() {
        return false;
    }
    let stem = verb.strip_suffix('e').unwrap_or(verb);
    let doubled = verb.chars().last().map(|c| format!("{verb}{c}"));
    let forms = [
        format!("{verb}s"),
        format!("{verb}es"),
        format!("{verb}d"),
        format!("{stem}ed"),
        format!("{stem}ing"),
    ];
    forms.iter().any(|f| f == word)
        || doubled.is_some_and(|d| word == format!("{d}ing") || word == format!("{d}ed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_says_its_verb_once() {
        // The builder's screenshot read "Run Run turns analysis script".
        assert_eq!(
            step("Run", "Run turns analysis script"),
            "Run turns analysis script"
        );
        assert_eq!(step("Run", "run the tests"), "Run the tests");
        assert_eq!(step("Run", "Running the tests"), "Running the tests");
        assert_eq!(step("Run", "Runs clippy"), "Runs clippy");
        assert_eq!(step("Read", "Reading the log"), "Reading the log");
        assert_eq!(step("Write", "Writing notes"), "Writing notes");
        assert_eq!(step("Edit", "Edited main.rs"), "Edited main.rs");
        assert_eq!(
            step("Set up project", "Set up project x"),
            "Set up project x"
        );
        // A word that only starts with the verb's letters is not the verb.
        assert_eq!(step("Run", "Runtime checks"), "Run Runtime checks");
        assert_eq!(step("Read", "README.md"), "Read README.md");
        assert_eq!(step("Edit", "editor.rs"), "Edit editor.rs");
        assert_eq!(step("Run", "run.sh --fast"), "Run run.sh --fast");
        assert_eq!(step("Read", "read_me.rs"), "Read read_me.rs");
        assert_eq!(step("Run", "running.log"), "Run running.log");
        // Every other step keeps its verb.
        assert_eq!(step("Run", "Check main branch"), "Run Check main branch");
        assert_eq!(step("Read", "src/main.rs"), "Read src/main.rs");
        assert_eq!(step("Read", ""), "Read");
        assert_eq!(step("Read log", "  "), "Read log");
    }

    #[test]
    fn a_window_still_connecting_says_which_step_it_waits_on() {
        use crate::Awaiting;
        let says = |awaiting, last_error: Option<&str>| {
            Connecting {
                awaiting,
                last_error: last_error.map(String::from),
            }
            .says()
        };
        assert_eq!(
            says(Some(Awaiting::Connection), Some("connection refused")),
            "Connecting to the daemon… Nothing has answered yet, and x100 keeps trying. The last \
             try: connection refused."
        );
        assert_eq!(
            says(Some(Awaiting::Handshake), None),
            "Connecting to the daemon… Connected, and waiting for the daemon to say hello."
        );
        assert_eq!(
            says(Some(Awaiting::Snapshot), None),
            "Connecting to the daemon… Connected, and receiving the daemon's state."
        );
        assert_eq!(
            says(None, Some("stale")),
            "Connecting to the daemon… The daemon's state is here, and the window has not taken \
             it yet."
        );
    }

    /// A log an earlier build wrote before initialization existed: set up, with a lead on its
    /// team and no `ProjectInitialized`. Every client reads its state through these words.
    #[test]
    fn a_log_from_before_initialization_reads_not_initialized_until_its_chief_initializes_it() {
        use x100_core::event::{Envelope, ProjectEvent, Seq};
        use x100_core::fold::ProjectState;
        use x100_core::testing::fernleaf;
        let f = fernleaf();
        let mut log: Vec<Envelope<ProjectEvent>> = Vec::new();
        for e in &f.log {
            if matches!(e.event, ProjectEvent::AgentAdded(_)) {
                // Its first lead joins; the log stops there, as an old build stored it.
                let mut e = e.clone();
                e.seq = Seq(log.len() as u64 + 1);
                log.push(e);
                break;
            }
            if !matches!(e.event, ProjectEvent::ProjectInitialized) {
                let mut e = e.clone();
                e.seq = Seq(log.len() as u64 + 1);
                log.push(e);
            }
        }
        let mut state = ProjectState::fold(&log).expect("a stored log folds");
        let project = state.project().unwrap();
        assert!(
            project.team.members().count() > 1,
            "its lead is on the team"
        );
        let before = Initialization::of(project);
        assert_eq!(before, Initialization::NotInitialized);
        assert_eq!(before.word(), "not initialized");
        assert_eq!(before.value(), "Not initialized");

        let last = log.last().unwrap();
        let initialized = Envelope {
            seq: Seq(last.seq.0 + 1),
            at: last.at,
            by: last.by,
            event: ProjectEvent::ProjectInitialized,
        };
        state.admit(&initialized).expect("nothing is missing");
        state.apply(&initialized).unwrap();
        let after = Initialization::of(state.project().unwrap());
        assert_eq!(after, Initialization::Initialized);
        assert_eq!(after.word(), "initialized");
    }

    #[test]
    fn lengths_of_time_read_as_they_are_written() {
        use std::time::Duration;
        for (secs, text) in [
            (0, "<1s"),
            (45, "45s"),
            (600, "10m"),
            (245, "4m 5s"),
            (7_200, "2h"),
            (5_400, "1h 30m"),
        ] {
            assert_eq!(duration(Duration::from_secs(secs)), text);
            if secs > 0 {
                assert_eq!(parse_duration(text), Some(Duration::from_secs(secs)));
            }
        }
        assert_eq!(parse_duration("10"), Some(Duration::from_secs(600)));
        assert_eq!(parse_duration("1H30M"), Some(Duration::from_secs(5_400)));
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("10 minutes"), None);
        assert_eq!(parse_duration("5m 3"), None);
    }

    #[test]
    fn a_sandbox_setup_reads_as_the_builder_writes_it() {
        let s = parse_sandbox_setup(
            "/a/bin: /a/registry\n/b",
            "CARGO_HOME=/a  RUSTUP_HOME=/r",
            "70G",
        )
        .unwrap();
        assert_eq!(
            s.show,
            ["/a/bin", "/a/registry", "/b"].map(std::path::PathBuf::from)
        );
        assert_eq!(s.env.get("CARGO_HOME").map(String::as_str), Some("/a"));
        assert_eq!(s.env.len(), 2);
        assert_eq!(s.build_room, Some(x100_core::capacity::ByteCount::gib(70)));
        let none = parse_sandbox_setup("", "", "none").unwrap();
        assert_eq!(none, x100_core::sandbox::SandboxSetup::default());
        assert!(parse_sandbox_setup("", "CARGO_HOME", "").is_err());
        assert!(parse_sandbox_setup("", "", "lots").is_err());
    }

    #[test]
    fn amounts_round_to_the_cent() {
        assert_eq!(money(Money::ZERO), "$0.00");
        assert_eq!(money(Money::from_micros(4_000)), "<$0.01");
        assert_eq!(money(Money::from_micros(42_000)), "$0.04");
        assert_eq!(money(Money::from_micros(45_000)), "$0.05");
        assert_eq!(money(Money::from_dollars(15)), "$15.00");
    }

    #[test]
    fn typed_amounts_and_moments() {
        assert_eq!(parse_money("$12.50"), Some(Money::from_micros(12_500_000)));
        assert_eq!(parse_money("50"), Some(Money::from_dollars(50)));
        assert_eq!(parse_money("0.000001"), Some(Money::from_micros(1)));
        assert_eq!(parse_money("1,000"), Some(Money::from_dollars(1000)));
        assert_eq!(parse_money(""), None);
        assert_eq!(parse_money("ten"), None);
        assert_eq!(parse_money("1.2.3"), None);
        assert_eq!(
            moment(Timestamp::from_millis(1_794_387_603_000)),
            "11 Nov 09:00:03"
        );
        assert_eq!(moment(Timestamp::EPOCH), "1 Jan 00:00:00");
    }

    #[test]
    fn sizes_and_kinds() {
        assert_eq!(size(48_213), "49 KB");
        assert_eq!(size(1_900_000), "1.9 MB");
        assert_eq!(kind("image/png"), "Image");
        assert_eq!(kind("application/pdf"), "PDF");
        assert_eq!(media_type("Sketch.PNG"), "image/png");
    }
}
