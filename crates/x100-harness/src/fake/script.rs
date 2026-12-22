use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use x100_core::effort::Effort;
use x100_core::harness::{HarnessKind, ModelName, ModelOffer, Support, Tier};
use x100_core::money::{Money, Price, Rates};
use x100_core::tool::ToolCall;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub harness: Posing,
    #[serde(rename = "model")]
    pub models: Vec<ModelSpec>,
    #[serde(default, rename = "turn")]
    pub turns: Vec<TurnScript>,
    #[serde(default)]
    pub compaction: CompactionScript,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Posing {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub supports: Supports,
    #[serde(default)]
    pub fail_resume: bool,
}

fn default_version() -> String {
    "1.0.0".into()
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Supports {
    pub further_turns: bool,
    pub compaction: bool,
    pub context_fill: bool,
    pub permission_hook: bool,
    pub session_resume: bool,
    pub holds_calls: bool,
}

impl Default for Supports {
    fn default() -> Self {
        Self {
            further_turns: true,
            compaction: true,
            context_fill: true,
            permission_hook: true,
            session_resume: true,
            holds_calls: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSpec {
    pub model: String,
    #[serde(default = "default_tier")]
    pub tier: Tier,
    pub context_window: u64,
    #[serde(default = "default_cache_lifetime")]
    pub cache_lifetime_secs: u64,
    pub efforts: Vec<Effort>,
    pub price: PriceSpec,
}

fn default_tier() -> Tier {
    Tier::Mid
}

fn default_cache_lifetime() -> u64 {
    300
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PriceSpec {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_short: f64,
    pub cache_write_long: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnScript {
    #[serde(default)]
    pub when: When,
    #[serde(default)]
    pub repeat: bool,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub after_end: Vec<Step>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    pub input_contains: Option<String>,
    pub start_pack_contains: Option<String>,
    pub system_pack_contains: Option<String>,
    pub initial_context_contains: Option<String>,
    pub resumed: Option<bool>,
}

pub const REVIEW_PURPOSE: &str = "PURPOSE: review\n";

pub const REVIEW_TURNS: &str = r#"
[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: ", initial_context_contains = "This is the final review of finished work" }
repeat = true
steps = [
  { call = { comment = { on = "{{input:Report on}}", text = "One picture, with nothing over anything else." } } },
  { call = { review = { task = "{{input:Report on}}", verdict = "accept" } } },
]

[[turn]]
when = { start_pack_contains = "PURPOSE: review\n", input_contains = "Report on: " }
repeat = true
steps = [{ call = { review = { task = "{{input:Report on}}", verdict = "accept" } } }]
"#;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turns {
    turn: Vec<TurnScript>,
}

fn review_turns() -> Vec<TurnScript> {
    toml::from_str::<Turns>(REVIEW_TURNS)
        .expect("the shared review turns parse")
        .turn
}

impl When {
    fn reviews(&self) -> bool {
        self.start_pack_contains
            .as_deref()
            .is_some_and(|m| m.contains(REVIEW_PURPOSE.trim_end()))
    }

    pub fn matches(
        &self,
        full_pack: &str,
        system_pack: &str,
        initial_context: &str,
        input: &str,
        resumed: bool,
    ) -> bool {
        self.input_contains
            .as_deref()
            .is_none_or(|m| input.contains(m))
            && self
                .start_pack_contains
                .as_deref()
                .is_none_or(|m| full_pack.contains(m))
            && self
                .system_pack_contains
                .as_deref()
                .is_none_or(|m| system_pack.contains(m))
            && self
                .initial_context_contains
                .as_deref()
                .is_none_or(|m| initial_context.contains(m))
            && self.resumed.is_none_or(|r| r == resumed)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompactionScript {
    pub context_after: Option<u64>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct UsageSpec {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write_short: u64,
    pub cache_write_long: u64,
    pub cost_micros: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowSpec {
    pub name: String,
    pub used: u8,
    pub resets_in_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailKind {
    Outage,
    RateLimited,
    KeyRefused,
    PaymentRefused,
    UsageLimit,
    Run,
    PromptTooLong,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "RawStep")]
pub enum Step {
    Request,
    Text(String),
    Thinking(String),
    Child {
        call: String,
        what: ChildStep,
    },
    Sourced {
        source: String,
        step: Box<Step>,
    },
    Call {
        call: Value,
        save: Option<String>,
        crash: Option<i32>,
        shown: Shown,
    },
    Write {
        path: String,
        content: String,
    },
    Run(String),
    Ask {
        tool: String,
        input: Value,
    },
    Usage(UsageSpec),
    Context(u64),
    Background,
    Windows(Vec<WindowSpec>),
    Sleep(Duration),
    Crash(i32),
    Stall,
    Fail {
        kind: FailKind,
        detail: String,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shown {
    #[default]
    All,
    Call,
    Nothing,
}

impl Step {
    fn reviews(&self) -> bool {
        match self {
            Step::Call { call, .. } => call.get("review").is_some(),
            Step::Sourced { step, .. } => step.reviews(),
            _ => false,
        }
    }

    pub fn takes_its_prompt(&self) -> bool {
        !matches!(
            self,
            Step::Crash(_)
                | Step::Stall
                | Step::Fail { .. }
                | Step::Call {
                    shown: Shown::Nothing,
                    ..
                }
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChildStep {
    Start { kind: String, description: String },
    Say(String),
    Think(String),
    End(String),
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    request: Option<bool>,
    text: Option<String>,
    thinking: Option<String>,
    child: Option<String>,
    say: Option<String>,
    think: Option<String>,
    start: Option<String>,
    end: Option<String>,
    source: Option<String>,
    call: Option<Value>,
    save: Option<String>,
    write: Option<String>,
    content: Option<String>,
    run: Option<String>,
    ask: Option<String>,
    input: Option<Value>,
    usage: Option<UsageSpec>,
    context: Option<u64>,
    background: Option<bool>,
    windows: Option<Vec<WindowSpec>>,
    sleep_ms: Option<u64>,
    crash: Option<i32>,
    shown: Option<Shown>,
    stall: Option<bool>,
    fail: Option<FailKind>,
    detail: Option<String>,
}

impl TryFrom<RawStep> for Step {
    type Error = String;

    fn try_from(mut raw: RawStep) -> Result<Self, String> {
        let mut steps = Vec::new();
        if raw.request == Some(true) {
            steps.push(Step::Request);
        }
        if let Some(text) = raw.text {
            steps.push(Step::Text(text));
        }
        if let Some(text) = raw.thinking {
            steps.push(Step::Thinking(text));
        }
        if let Some(call) = raw.child.take() {
            let description = raw.detail.take();
            let what = match (
                raw.start.take(),
                raw.say.take(),
                raw.think.take(),
                raw.end.take(),
            ) {
                (Some(kind), None, None, None) => ChildStep::Start {
                    kind,
                    description: description.unwrap_or_default(),
                },
                (None, Some(text), None, None) if description.is_none() => ChildStep::Say(text),
                (None, None, Some(text), None) if description.is_none() => ChildStep::Think(text),
                (None, None, None, Some(summary)) if description.is_none() => {
                    ChildStep::End(summary)
                }
                _ => {
                    return Err(
                        "`child` takes exactly one of `start` (with a `detail`), `say`, `think` and `end`"
                            .into(),
                    );
                }
            };
            steps.push(Step::Child { call, what });
        } else if raw.say.is_some()
            || raw.think.is_some()
            || raw.start.is_some()
            || raw.end.is_some()
        {
            return Err("`say`, `think`, `start` and `end` belong with `child`".into());
        }
        let calls = raw.call.is_some();
        if let Some(call) = raw.call {
            steps.push(Step::Call {
                call,
                save: raw.save.clone(),
                crash: raw.crash,
                shown: raw.shown.unwrap_or_default(),
            });
        } else if raw.save.is_some() {
            return Err("`save` belongs with `call`".into());
        } else if raw.shown.is_some() {
            return Err("`shown` belongs with `call`".into());
        }
        if let Some(path) = raw.write {
            steps.push(Step::Write {
                path,
                content: raw.content.clone().unwrap_or_default(),
            });
        } else if raw.content.is_some() {
            return Err("`content` belongs with `write`".into());
        }
        if let Some(command) = raw.run {
            steps.push(Step::Run(command));
        }
        if let Some(tool) = raw.ask {
            steps.push(Step::Ask {
                tool,
                input: raw.input.clone().unwrap_or(Value::Null),
            });
        } else if raw.input.is_some() {
            return Err("`input` belongs with `ask`".into());
        }
        if let Some(usage) = raw.usage {
            steps.push(Step::Usage(usage));
        }
        if let Some(used) = raw.context {
            steps.push(Step::Context(used));
        }
        if raw.background == Some(true) {
            steps.push(Step::Background);
        }
        if let Some(windows) = raw.windows {
            steps.push(Step::Windows(windows));
        }
        if let Some(ms) = raw.sleep_ms {
            steps.push(Step::Sleep(Duration::from_millis(ms)));
        }
        if let Some(code) = raw.crash.filter(|_| !calls) {
            steps.push(Step::Crash(code));
        }
        if raw.stall == Some(true) {
            steps.push(Step::Stall);
        }
        if let Some(kind) = raw.fail {
            steps.push(Step::Fail {
                kind,
                detail: raw.detail.clone().unwrap_or_else(|| format!("{kind:?}")),
            });
        } else if raw.detail.is_some() {
            return Err("`detail` belongs with `fail`".into());
        }
        finish(steps, raw.source, false)
    }
}

fn finish(
    mut steps: Vec<Step>,
    source: Option<String>,
    stray_detail: bool,
) -> Result<Step, String> {
    if stray_detail {
        return Err("`detail` belongs with `fail` or a `child` start".into());
    }
    let step = match steps.len() {
        1 => steps.remove(0),
        0 => return Err("a step needs one action: request, text, thinking, child, call, write, run, ask, usage, context, background, windows, sleep_ms, crash, stall or fail".into()),
        _ => return Err("a step has exactly one action".into()),
    };
    match source {
        None => Ok(step),
        Some(source) => match step {
            Step::Text(_)
            | Step::Thinking(_)
            | Step::Child { .. }
            | Step::Usage(_)
            | Step::Run(_) => Ok(Step::Sourced {
                source,
                step: Box::new(step),
            }),
            _ => Err(
                "`source` belongs with `text`, `thinking`, `usage`, `run` or a `child` step".into(),
            ),
        },
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("cannot read the script: {0}")]
    Read(#[from] std::io::Error),
    #[error("the script is not valid: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("the script is not valid: {0}")]
    Invalid(String),
}

impl Script {
    pub fn parse(text: &str) -> Result<Self, ScriptError> {
        let mut script: Script = toml::from_str(text)?;
        script.validate()?;
        if !script.turns.iter().any(|t| t.when.reviews()) {
            script.turns.splice(0..0, review_turns());
        }
        Ok(script)
    }

    pub fn load(path: &Path) -> Result<Self, ScriptError> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    fn validate(&self) -> Result<(), ScriptError> {
        if self.models.is_empty() {
            return Err(ScriptError::Invalid(
                "at least one [[model]] is needed".into(),
            ));
        }
        let mut names = BTreeSet::new();
        for model in &self.models {
            if !names.insert(&model.model) {
                return Err(ScriptError::Invalid(format!(
                    "model {:?} is listed twice",
                    model.model
                )));
            }
            if model.efforts.is_empty() {
                return Err(ScriptError::Invalid(format!(
                    "model {:?} lists no efforts",
                    model.model
                )));
            }
        }
        for turn in self.turns.iter().filter(|t| !t.when.reviews()) {
            if turn.steps.iter().any(Step::reviews) {
                return Err(ScriptError::Invalid(format!(
                    "a turn that is not matched on {:?} calls `review`: only a Review run \
                     reviews, so the delegator's turn has no `review` step",
                    REVIEW_PURPOSE.trim_end()
                )));
            }
        }
        if self.compaction.steps.iter().any(Step::reviews) {
            return Err(ScriptError::Invalid(
                "the compaction steps call `review`: only a Review run's turn reviews".into(),
            ));
        }
        let steps = self
            .turns
            .iter()
            .flat_map(|t| &t.steps)
            .chain(&self.compaction.steps);
        for step in steps {
            if let Step::Call { call, .. } = step
                && !call.to_string().contains("{{")
            {
                serde_json::from_value::<ToolCall>(call.clone()).map_err(|e| {
                    ScriptError::Invalid(format!("{call} is not a daemon tool call: {e}"))
                })?;
            }
        }
        Ok(())
    }

    pub fn kind(&self) -> HarnessKind {
        HarnessKind::Custom {
            name: self.harness.name.clone(),
        }
    }

    pub fn support(&self) -> Support {
        let s = self.harness.supports;
        Support {
            further_turns: s.further_turns,
            compaction: s.compaction,
            context_fill: s.context_fill,
            permission_hook: s.permission_hook,
            session_resume: s.session_resume,
            holds_calls: s.holds_calls,
        }
    }

    pub fn offers(&self) -> Vec<ModelOffer> {
        self.models
            .iter()
            .map(|m| ModelOffer {
                model: ModelName(m.model.clone()),
                tier: m.tier,
                context_window: m.context_window,
                cache_lifetime: Duration::from_secs(m.cache_lifetime_secs),
                levels: m.efforts.iter().map(|e| (*e, m.price.price())).collect(),
            })
            .collect()
    }
}

impl PriceSpec {
    fn price(&self) -> Price {
        let money =
            |dollars: f64| Money::from_micros((dollars * 1_000_000.0).round().max(0.0) as u64);
        Price {
            rates: Rates {
                input: money(self.input),
                output: money(self.output),
                cache_read: money(self.cache_read),
                cache_write_short: money(self.cache_write_short),
                cache_write_long: money(self.cache_write_long),
            },
            long_context: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL: &str = r#"
        [harness]
        name = "fake"
        [[model]]
        model = "m"
        context_window = 1000
        efforts = ["low"]
        price = { input = 1.5 }
    "#;

    #[test]
    fn a_minimal_script_poses_as_a_harness_supporting_everything() {
        let script = Script::parse(MINIMAL).unwrap();
        assert_eq!(
            script.kind(),
            HarnessKind::Custom {
                name: "fake".into()
            }
        );
        assert!(script.support().compaction && script.support().permission_hook);
        let offer = &script.offers()[0];
        assert_eq!(offer.levels[0].1.rates.input, Money::from_micros(1_500_000));
    }

    #[test]
    fn a_step_has_exactly_one_action() {
        let two = format!("{MINIMAL}\n[[turn]]\nsteps = [{{ text = \"a\", run = \"b\" }}]");
        assert!(Script::parse(&two).is_err());
        let none = format!("{MINIMAL}\n[[turn]]\nsteps = [{{ }}]");
        assert!(Script::parse(&none).is_err());
        let stray = format!("{MINIMAL}\n[[turn]]\nsteps = [{{ text = \"a\", save = \"x\" }}]");
        assert!(Script::parse(&stray).is_err());
    }

    #[test]
    fn a_call_may_end_the_process_before_its_reply() {
        let both = format!(
            "{MINIMAL}\n[[turn]]\nsteps = [{{ call = {{ set_preview = {{ url = \"http://x\" }} }}, crash = 9 }}]"
        );
        let script = Script::parse(&both).unwrap();
        assert!(matches!(
            script.turns.last().unwrap().steps[..],
            [Step::Call { crash: Some(9), .. }]
        ));
    }

    #[test]
    fn a_call_may_show_only_itself_or_nothing() {
        let shown = |what: &str| {
            format!(
                "{MINIMAL}\n[[turn]]\nsteps = [{{ call = {{ set_preview = {{ url = \"http://x\" }} }}, shown = \"{what}\" }}]"
            )
        };
        let call = Script::parse(&shown("call")).unwrap();
        assert!(matches!(
            call.turns.last().unwrap().steps[..],
            [Step::Call {
                shown: Shown::Call,
                ..
            }]
        ));
        let nothing = Script::parse(&shown("nothing")).unwrap();
        assert!(matches!(
            nothing.turns.last().unwrap().steps[..],
            [Step::Call {
                shown: Shown::Nothing,
                ..
            }]
        ));
        assert!(!nothing.turns.last().unwrap().steps[0].takes_its_prompt());
        assert!(call.turns.last().unwrap().steps[0].takes_its_prompt());
        let stray = format!("{MINIMAL}\n[[turn]]\nsteps = [{{ text = \"a\", shown = \"call\" }}]");
        assert!(Script::parse(&stray).is_err());
    }

    #[test]
    fn a_review_step_outside_a_review_runs_turn_is_refused_at_load() {
        let call = "{ call = { review = { task = \"tsk_01M74XBRM0GEA2FPAY71BHA3B7\", verdict = \"accept\" } } }";
        let delegators = format!(
            "{MINIMAL}\n[[turn]]\nwhen = {{ start_pack_contains = \"NAME: Lead\\n\", input_contains = \"Written.\" }}\nsteps = [{call}]"
        );
        let refused = Script::parse(&delegators);
        assert!(
            matches!(&refused, Err(ScriptError::Invalid(why)) if why.contains("PURPOSE: review")),
            "{refused:?}"
        );
        let unmatched = format!("{MINIMAL}\n[[turn]]\nsteps = [{call}]");
        assert!(Script::parse(&unmatched).is_err());
        let reviews = format!(
            "{MINIMAL}\n[[turn]]\nwhen = {{ start_pack_contains = \"PURPOSE: review\\n\" }}\nsteps = [{call}]"
        );
        assert!(
            Script::parse(&reviews).is_ok(),
            "a Review run's turn reviews"
        );
    }

    #[test]
    fn only_a_script_with_no_review_turn_of_its_own_gets_the_shared_one_first() {
        let rest = "[[turn]]\nwhen = { input_contains = \"a\" }\nsteps = [{ text = \"a\" }]\n\
                    [[turn]]\nrepeat = true\nsteps = [{ text = \"rest\" }]\n";
        let shared = |script: &Script| -> Vec<usize> {
            script
                .turns
                .iter()
                .enumerate()
                .filter(|(_, t)| t.when.input_contains.as_deref() == Some("Report on: "))
                .map(|(i, _)| i)
                .collect()
        };
        let plain = Script::parse(&format!("{MINIMAL}\n{rest}")).unwrap();
        assert_eq!(shared(&plain), [0, 1], "first, before every other turn");
        assert!(
            plain.turns[..2]
                .iter()
                .all(|t| t.repeat && t.steps.iter().any(Step::reviews))
        );
        let own = "[[turn]]\nwhen = { start_pack_contains = \"PURPOSE: review\\n\", input_contains = \"Report on: X\" }\n\
                   steps = [{ text = \"send it back\" }]\n";
        let explicit = Script::parse(&format!("{MINIMAL}\n{rest}{own}")).unwrap();
        assert!(
            shared(&explicit).is_empty() && explicit.turns.len() == 3,
            "a script with a review turn of its own gets none, so one that fails to match fails"
        );
        let bare = Script::parse(MINIMAL).unwrap();
        assert_eq!(
            bare.turns.len(),
            2,
            "a script with no turns gets the review turns"
        );
    }

    #[test]
    fn a_call_that_is_not_a_daemon_tool_call_is_refused_at_load() {
        let bad = format!("{MINIMAL}\n[[turn]]\nsteps = [{{ call = {{ fly = {{}} }} }}]");
        assert!(matches!(Script::parse(&bad), Err(ScriptError::Invalid(_))));
        let ok = format!(
            "{MINIMAL}\n[[turn]]\nsteps = [{{ call = {{ set_preview = {{ url = \"http://x\" }} }} }}]"
        );
        assert!(Script::parse(&ok).is_ok());
    }
}
