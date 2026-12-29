use x100_core::action::{AskMeAbout, Risk};
use x100_core::agent::{AgentState, Waiting};
use x100_core::capacity::{Account, Priority};
use x100_core::decision::DecisionProvider;
use x100_core::effort::{Effort, EffortRange};
use x100_core::environment::EnvironmentPurpose;
use x100_core::fold::DaemonState;
use x100_core::harness::{Machine, Tier};
use x100_core::id::{HarnessId, MachineId};
use x100_core::machine::{MachineHealth, Reach};
use x100_core::money::Money;
use x100_core::run::{ContextFill, LeaseState, RoomWait};
use x100_core::time::Timestamp;

pub fn effort(e: Effort) -> &'static str {
    match e {
        Effort::Low => "Low",
        Effort::Medium => "Medium",
        Effort::High => "High",
        Effort::Max => "Max",
    }
}

pub fn tier(t: Tier) -> &'static str {
    match t {
        Tier::Small => "the small tier",
        Tier::Mid => "the mid tier",
        Tier::Top => "the top tier",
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
    if h.is_on_token() {
        return format!("{base} \u{b7} token");
    }
    if h.credential.is_some() {
        return format!("{base} \u{b7} API key");
    }
    base.to_owned()
}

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

pub fn machine(daemon: &DaemonState, id: MachineId) -> String {
    daemon
        .machines()
        .find(|m| m.id == id)
        .map_or_else(|| "Unknown machine".into(), |m| m.name.clone())
}

pub fn reach(reach: &Reach) -> String {
    let Reach::Ssh {
        host, user, port, ..
    } = reach
    else {
        return "here".into();
    };
    let user = user.as_ref().map_or_else(String::new, |u| format!("{u}@"));
    let port = port.map_or_else(String::new, |p| format!(":{p}"));
    format!("{user}{host}{port}")
}

pub fn machine_health(machine: &Machine) -> String {
    if machine.reach.is_here() {
        return "runs x100".into();
    }
    match &machine.health {
        None => "Not checked yet".into(),
        Some(MachineHealth::Reachable {
            system,
            architecture,
            user,
        }) => format!("Reachable, {system} {architecture} as {user}"),
        Some(MachineHealth::Unreachable { why }) => format!("Unreachable: {why}"),
        Some(MachineHealth::HostKeyChanged) => {
            "Its host key changed, so nothing runs there until you confirm the new one".into()
        }
        Some(MachineHealth::NoKeyAccepted) => {
            "It accepts none of the keys x100 can use. Run `ssh-copy-id` for it once".into()
        }
    }
}

pub fn purpose(purpose: EnvironmentPurpose) -> &'static str {
    match purpose {
        EnvironmentPurpose::Compute => "compute",
        EnvironmentPurpose::Preview => "preview",
        EnvironmentPurpose::Development => "development",
        EnvironmentPurpose::Staging => "staging",
        EnvironmentPurpose::Production => "production",
    }
}

pub fn agent_state(state: &AgentState) -> &'static str {
    match state {
        AgentState::Planned => "Not started",
        AgentState::Working => "Working",
        AgentState::Waiting(Waiting::OnWaits) => "Waiting on inbox",
        AgentState::Waiting(Waiting::ForRoom(why))
            if matches!(RoomWait::of(why), RoomWait::Queued { .. }) =>
        {
            "Queued"
        }
        AgentState::Waiting(Waiting::ForRoom(_)) => "Waiting for a connection",
        AgentState::Idle => "Idle",
        AgentState::Retired => "Retired",
    }
}

pub fn lease_state(state: &LeaseState) -> &'static str {
    match state {
        LeaseState::Starting => "Starting",
        LeaseState::Running => "Running",
        LeaseState::Warm => "Warm",
        LeaseState::Compacting => "Compacting",
        LeaseState::HandingOff(_) => "Handing off",
        LeaseState::Ended(_) => "Ended",
        LeaseState::Failed(_) => "Failed",
    }
}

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

pub fn kind(media_type: &str) -> String {
    let (top, sub) = media_type.split_once('/').unwrap_or((media_type, ""));
    match (top, sub) {
        ("image", _) => "Image".into(),
        ("video", _) => "Video".into(),
        (_, "pdf") => "PDF".into(),
        (_, "markdown") => "Markdown".into(),
        ("text", _) => "Text".into(),
        (_, "json") => "JSON".into(),
        (_, "zip") => "Archive".into(),
        _ if sub.is_empty() => "File".into(),
        _ => sub.to_uppercase(),
    }
}

pub fn media_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("bmp") => "image/bmp",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("ogv") => "video/ogg",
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

pub fn project_name(p: Option<&x100_core::fold::ProjectState>) -> String {
    p.and_then(|p| p.project())
        .map(|p| p.name())
        .unwrap_or("Loading project")
        .to_owned()
}

pub fn listed_name(p: &x100_proto::ProjectSummary) -> &str {
    p.name.as_deref().unwrap_or("Loading project")
}

pub fn agents(n: usize) -> String {
    if n == 1 {
        "1 agent".into()
    } else {
        format!("{n} agents")
    }
}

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

pub(crate) fn chat_pick_alone(pick: &x100_core::message::ChatPick) -> String {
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

pub fn specs_help(dir: &str) -> String {
    format!(
        "The Markdown files under {dir}/ on main. Tasks link their headings as `path#anchor` and \
         reports answer each linked heading. Off hides the Specs tab and every task's links; the \
         files and the links stay as they are. A change reaches each agent's tools at its next \
         lease."
    )
}

pub const CODE_MODE_HELP: &str = "Claude Code writes one script that calls several tools in a \
     step, which can cut model requests and time. It is experimental. A change reaches new Claude \
     connections; running ones keep what they started with.";

pub fn ask_me_about(level: AskMeAbout) -> &'static str {
    match level {
        AskMeAbout::Nothing => "Nothing",
        AskMeAbout::HighRiskOnly => "High risk only",
        AskMeAbout::MediumAndUp => "Medium and up",
        AskMeAbout::EveryDecision => "Every decision",
    }
}

pub fn agents_review(review: x100_core::review::AgentsReview) -> &'static str {
    use x100_core::review::AgentsReview;
    match review {
        AgentsReview::EveryPart => "Every part",
        AgentsReview::FinishedWork => "The finished work",
    }
}

pub fn merge_review(review: Option<bool>) -> &'static str {
    match review {
        None => "as Ask me about says",
        Some(false) => "off",
        Some(true) => "on",
    }
}

pub fn risk(risk: Risk) -> &'static str {
    match risk {
        Risk::Low => "Low risk",
        Risk::Medium => "Medium risk",
        Risk::High => "High risk",
    }
}

pub fn parse_effort_range(text: &str) -> Option<EffortRange> {
    let named = |word: &str| {
        Effort::ALL
            .into_iter()
            .find(|e| effort(*e).eq_ignore_ascii_case(word))
    };
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("to"))
        .collect();
    match words.as_slice() {
        [one] => named(one).and_then(|e| EffortRange::new(e, e).ok()),
        [min, max] => EffortRange::new(named(min)?, named(max)?).ok(),
        _ => None,
    }
}

pub fn tokens(n: u64) -> String {
    match n {
        0..1_000 => n.to_string(),
        1_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.2}M", n as f64 / 1e6),
    }
}

pub fn moment(at: Timestamp) -> String {
    let secs = at.as_millis() / 1000;
    let (days, rest) = (secs / 86_400, secs % 86_400);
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

pub fn local_zone() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::system()
}

fn zoned(at: Timestamp, zone: &jiff::tz::TimeZone) -> jiff::Zoned {
    let ms = i64::try_from(at.as_millis()).unwrap_or(i64::MAX);
    jiff::Timestamp::from_millisecond(ms)
        .unwrap_or(jiff::Timestamp::MAX)
        .to_zoned(zone.clone())
}

fn clock(at: &jiff::Zoned) -> String {
    let hour = at.hour();
    let half = if hour < 12 { "am" } else { "pm" };
    let twelve = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{twelve}:{:02}{half}", at.minute())
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn now() -> Timestamp {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    Timestamp::from_millis(ms)
}

pub fn when(at: Timestamp, now: Timestamp, zone: &jiff::tz::TimeZone) -> String {
    let (shown, today) = (zoned(at, zone), zoned(now, zone));
    if now.since(at) < std::time::Duration::from_secs(86_400) {
        return clock(&shown);
    }
    let month = MONTHS[usize::try_from(shown.month() - 1).unwrap_or(0)];
    if shown.year() == today.year() {
        return format!("{month} {}, {}", shown.day(), clock(&shown));
    }
    format!(
        "{month} {}, {}, {}",
        shown.day(),
        shown.year(),
        clock(&shown)
    )
}

pub fn day(at: Timestamp, zone: &jiff::tz::TimeZone) -> String {
    let at = zoned(at, zone);
    at.strftime("%b %-d, %Y").to_string()
}

pub fn when_full(at: Timestamp, zone: &jiff::tz::TimeZone) -> String {
    let at = zoned(at, zone);
    at.strftime("%A %-d %B %Y, %H:%M:%S %Z").to_string()
}

pub fn short_commit(commit: &x100_core::git::CommitId) -> &str {
    &commit.0[..commit.0.len().min(10)]
}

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

pub fn after_merge(a: &x100_core::after_merge::AfterMerge) -> String {
    let place = if a.on_host {
        "on this machine as you, outside every sandbox".to_owned()
    } else if a.network {
        "in a sandbox with the network".to_owned()
    } else {
        "in a sandbox".to_owned()
    };
    format!(
        "`{}`, {place}, {} after x100's last merge into main (merges made outside x100 need `x100 after-merge run`), stopped after {}",
        a.command,
        duration(a.quiet_for),
        duration(a.timeout)
    )
}

pub fn after_merge_on_host_question(a: &x100_core::after_merge::AfterMerge) -> String {
    format!(
        "Run `{}` on this machine as you, outside every sandbox, after x100 merges into main? It \
         can do anything you can, and it goes on running if the daemon stops.",
        a.command
    )
}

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

pub fn reflect_every(e: x100_core::signal::ReflectEvery) -> &'static str {
    use x100_core::signal::ReflectEvery as E;
    match e {
        E::Off => "off",
        E::SixHours => "every 6 hours",
        E::Daily => "daily",
    }
}

pub fn strength(s: x100_core::signal::Strength) -> &'static str {
    use x100_core::signal::Strength;
    match s {
        Strength::Weak => "weak",
        Strength::Medium => "medium",
        Strength::Strong => "strong",
    }
}

pub fn signal(s: &x100_core::signal::Signal) -> String {
    let strength = strength(s.strength);
    let mut line = format!("#{} {}, {strength}", s.seq.0, s.kind.words());
    if !s.words.is_empty() {
        line.push_str(": ");
        line.push_str(&s.words);
    }
    line
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connecting {
    pub awaiting: Option<crate::Awaiting>,
    pub last_error: Option<String>,
}

impl Connecting {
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

pub fn version_tag() -> String {
    format!("x100 {} · build {}", x100_proto::VERSION, x100_proto::BUILD)
}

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

fn opens_with_verb(verb: &str, target: &str) -> bool {
    let verb = verb.to_lowercase();
    let lower = target.to_lowercase();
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

pub fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_effort_range_reads_from_one_or_two_effort_names() {
        let range = |min, max| EffortRange::new(min, max).ok();
        assert_eq!(
            parse_effort_range("low to high"),
            range(Effort::Low, Effort::High)
        );
        assert_eq!(
            parse_effort_range("Medium-Max"),
            range(Effort::Medium, Effort::Max)
        );
        assert_eq!(
            parse_effort_range(" high "),
            range(Effort::High, Effort::High)
        );
        assert_eq!(parse_effort_range("high to low"), None);
        assert_eq!(parse_effort_range("huge"), None);
        assert_eq!(parse_effort_range(""), None);
    }

    #[test]
    fn a_time_reads_as_a_clock_within_a_day_and_a_date_and_clock_before() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(-5));
        let at = |s: &str| {
            let t: jiff::Timestamp = s.parse().unwrap();
            Timestamp::from_millis(u64::try_from(t.as_millisecond()).unwrap())
        };
        let now = at("2026-12-08T22:30:00Z");
        assert_eq!(when(now, now, &zone), "5:30pm");
        assert_eq!(when(at("2026-12-08T22:29:30Z"), now, &zone), "5:29pm");
        assert_eq!(when(at("2026-12-08T17:00:00Z"), now, &zone), "12:00pm");
        assert_eq!(when(at("2026-12-08T05:05:00Z"), now, &zone), "12:05am");
        assert_eq!(when(at("2026-12-07T22:31:00Z"), now, &zone), "5:31pm");
        assert_eq!(when(at("2026-12-07T22:30:01Z"), now, &zone), "5:30pm");
        assert_eq!(
            when(at("2026-12-07T22:30:00Z"), now, &zone),
            "Dec 7, 5:30pm"
        );
        assert_eq!(
            when(at("2026-12-07T21:12:00Z"), now, &zone),
            "Dec 7, 4:12pm"
        );
        assert_eq!(
            when(at("2026-12-02T19:30:00Z"), now, &zone),
            "Dec 2, 2:30pm"
        );
        assert_eq!(
            when(at("2026-01-01T07:30:00Z"), now, &zone),
            "Jan 1, 2:30am"
        );
        assert_eq!(
            when(at("2025-12-02T19:30:00Z"), now, &zone),
            "Dec 2, 2025, 2:30pm"
        );
        assert_eq!(
            when(at("2026-01-01T04:59:00Z"), now, &zone),
            "Dec 31, 2025, 11:59pm"
        );
        assert_eq!(
            when_full(at("2026-12-08T17:00:05Z"), &zone),
            "Tuesday 8 December 2026, 12:00:05 -05"
        );
    }

    #[test]
    fn a_step_says_its_verb_once() {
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
        assert_eq!(step("Run", "Runtime checks"), "Run Runtime checks");
        assert_eq!(step("Read", "README.md"), "Read README.md");
        assert_eq!(step("Edit", "editor.rs"), "Edit editor.rs");
        assert_eq!(step("Run", "run.sh --fast"), "Run run.sh --fast");
        assert_eq!(step("Read", "read_me.rs"), "Read read_me.rs");
        assert_eq!(step("Run", "running.log"), "Run running.log");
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
    fn moments_are_day_and_time() {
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
        assert_eq!(kind("video/mp4"), "Video");
        assert_eq!(kind("application/pdf"), "PDF");
        assert_eq!(media_type("Sketch.PNG"), "image/png");
        assert_eq!(media_type("clip.MP4"), "video/mp4");
        assert_eq!(media_type("walkthrough.webm"), "video/webm");
    }

    #[test]
    fn after_merge_words_say_that_external_merges_are_not_picked_up() {
        let text = after_merge(&x100_core::after_merge::AfterMerge::new("make install"));
        assert!(text.contains("after x100's last merge into main"), "{text}");
        assert!(
            text.contains("merges made outside x100 need `x100 after-merge run`"),
            "{text}"
        );
    }
}
