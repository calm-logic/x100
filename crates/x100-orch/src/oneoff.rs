//! One-off calls to the decision model the daemon's settings name: the gate's classifier, for an
//! action no rule covers, and the rating of the builder's first message.
//!
//! The daemon makes the request over HTTPS through the vault's proxy. The key goes in as the
//! credential's reference, which the proxy swaps for the value in the headers alone, so nothing
//! outside the vault handles it. The call is recorded as a `OneOffCalled` event, its input tokens
//! are charged to the agent's payer at the provider's price, and it is not made once that payer's
//! budget is spent. No program is started for it.

use std::sync::Arc;
use std::time::Duration;

use x100_core::credential::{CredentialUse, Via};
use x100_core::decision::DecisionModel as Connected;
use x100_core::event::ProjectEvent;
use x100_core::fold::ProjectState;
use x100_core::harness::{ModelName, OneOffCall, OneOffPurpose};
use x100_core::id::{AgentId, DriverId, OneOffCallId};
use x100_core::ledger::{Charge, ChargeSource, CostBasis, Payer};
use x100_core::money::Usage;
use x100_core::party::Actor;
use x100_gate::decision::{self, Asking, DecisionModel, DynamicAsking, DynamicPicked, Picked};
use x100_gate::{Asked, Question};
use x100_vault::{CallMethod, DaemonCall, Scheme};

use crate::Shared;
use crate::ctx::{Events, ProjectCtx};
use crate::ids::new_id;
use crate::store::blocking;

/// How long the classifier's request may take. The action waits meanwhile; past this it is held.
const CLASSIFY_WITHIN: Duration = Duration::from_secs(20);

/// A provider that says it is busy is asked again after each of these waits, then given up on.
const AGAIN_AFTER: [Duration; 2] = [Duration::from_millis(500), Duration::from_millis(1500)];

/// What came of asking about `question`, the action of `driver`, and the events that record
/// the call, its charge and the key's use.
pub(crate) async fn classify(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    question: &Question,
    driver: DriverId,
) -> (Asked, Events) {
    let one = OneOff {
        agent: question.agent,
        driver: Some(driver),
        purpose: question.purpose(),
        asking: question.asking(),
        within: CLASSIFY_WITHIN,
        again_after: &AGAIN_AFTER,
    };
    let (called, events) = call(shared, ctx, one).await;
    let asked = match called {
        Called::NotConnected => Asked::NotConnected,
        Called::NoAnswer { call, why } => Asked::NoAnswer { call, why },
        Called::Answered { call, picks } => Asked::Answered {
            call,
            labels: x100_gate::labels(&picks),
        },
    };
    (asked, events)
}

/// One question for the decision model, on an agent's behalf.
pub(crate) struct OneOff<'a> {
    /// Whose payer is charged and whose use of the key is recorded.
    pub agent: AgentId,
    /// The driver that wants the answer, if the agent has one.
    pub driver: Option<DriverId>,
    pub purpose: OneOffPurpose,
    pub asking: Asking,
    /// How long one request may take.
    pub within: Duration,
    /// Waits before asking again a provider that says it is busy; empty to ask once.
    pub again_after: &'a [Duration],
}

/// What came of a one-off call.
pub(crate) enum Called {
    /// No decision model is connected, so nothing was asked.
    NotConnected,
    /// An error, a refusal, a malformed reply, a timeout or a spent budget. `call` is the call
    /// that was made, if one was.
    NoAnswer {
        call: Option<OneOffCallId>,
        why: String,
    },
    /// A pick for each question, in the order asked.
    Answered {
        call: OneOffCallId,
        picks: Vec<Picked>,
    },
}

/// Asks the connected decision model, and returns what came of it with the events that record
/// the call, its charge and the key's use.
pub(crate) async fn call(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    one: OneOff<'_>,
) -> (Called, Events) {
    let Some(connected) = (shared.settings)().active_decision_model() else {
        return (Called::NotConnected, Vec::new());
    };
    let agent = one.agent;
    let payer = match read(ctx, move |s| payer(s, agent)).await {
        Ok(payer) => payer,
        Err(why) => return (Called::NoAnswer { call: None, why }, Vec::new()),
    };
    let Some(proxy) = shared.sandboxes.proxy() else {
        let why = "this daemon has no way out to the decision model".to_owned();
        return (Called::NoAnswer { call: None, why }, Vec::new());
    };
    let model = decision::model(connected.provider);
    let call = new_id(&*ctx.clock, OneOffCallId::new);
    let (called, input_tokens, uses) = ask(proxy, model, connected, &one, call).await;
    let mut events: Events = vec![(
        Actor::Daemon,
        ProjectEvent::OneOffCalled(OneOffCall {
            id: call,
            purpose: one.purpose,
            provider: connected.provider,
            model: ModelName(model.model().to_owned()),
        }),
    )];
    if let Some(tokens) = input_tokens {
        let usage = Usage {
            input: tokens,
            ..Usage::default()
        };
        events.push((
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                payer,
                source: ChargeSource::OneOff { call },
                usage,
                cost: model.price().cost(&usage),
                basis: CostBasis::Listed,
            }),
        ));
    }
    events.extend(uses.into_iter().map(|outcome| {
        let used = CredentialUse {
            credential: connected.credential,
            agent,
            driver: one.driver,
            via: Via::Proxy {
                host: connected.provider.host().to_owned(),
            },
            outcome,
        };
        (Actor::Daemon, ProjectEvent::CredentialUsed(used))
    }));
    (called, events)
}

/// The agent's payer, if its budget is not spent.
fn payer(s: &ProjectState, agent: AgentId) -> Result<Payer, String> {
    let project = s.project().ok_or("the project is not in the log")?;
    let payer = project
        .team
        .payer(agent)
        .ok_or("the agent is not on the team")?;
    let budget = s.budget().ok_or("the project has no budget")?;
    let line = match payer {
        Payer::Project => Some(&budget.project),
        Payer::Lead(lead) => budget.leads.get(&lead),
        Payer::Lab => Some(&budget.lab),
    };
    if line.is_none_or(|l| l.stopped) {
        return Err(match payer {
            Payer::Lead(_) => "the lead's budget is spent, so it was not asked".into(),
            Payer::Lab => "the lab's budget is spent, so it was not asked".into(),
            Payer::Project => "the project's budget is spent, so it was not asked".into(),
        });
    }
    Ok(payer)
}

/// Sends the request, again after a short wait while the provider says it is busy. Returns what
/// came of it, the input tokens the provider counted over every attempt, and what became of the
/// key on each.
async fn ask(
    proxy: &x100_vault::Proxy,
    model: &'static dyn DecisionModel,
    connected: Connected,
    one: &OneOff<'_>,
    call: OneOffCallId,
) -> (Called, Option<u64>, Vec<x100_core::credential::UseOutcome>) {
    let (header, value) = model.key_header(&connected.credential.to_string());
    let request = DaemonCall {
        method: CallMethod::Post,
        scheme: Scheme::Https,
        host: connected.provider.host().to_owned(),
        port: None,
        path: model.path().to_owned(),
        credential: Some(connected.credential),
        headers: vec![
            (header.to_owned(), value),
            ("content-type".into(), "application/json".into()),
        ],
        body: model.body(&one.asking).to_string().into_bytes(),
        timeout: one.within,
    };
    let mut tokens: Option<u64> = None;
    let mut uses = Vec::new();
    let mut waits = one.again_after.iter();
    loop {
        let called = proxy.call(request.clone()).await;
        uses.extend(called.used);
        let (status, body) = match called.answer {
            Ok(answer) => answer,
            Err(why) => {
                return (
                    Called::NoAnswer {
                        call: Some(call),
                        why,
                    },
                    tokens,
                    uses,
                );
            }
        };
        let reply = model.read(&one.asking, status, &body);
        if let Some(n) = reply.input_tokens {
            tokens = Some(tokens.unwrap_or(0).saturating_add(n));
        }
        match reply.answer {
            Ok(picks) => return (Called::Answered { call, picks }, tokens, uses),
            Err(no) => match waits.next().filter(|_| no.again) {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => {
                    let called = Called::NoAnswer {
                        call: Some(call),
                        why: no.why,
                    };
                    return (called, tokens, uses);
                }
            },
        }
    }
}

/// One dynamic choice question for the decision model, on an agent's behalf.
pub(crate) struct OneOffDynamic<'a> {
    pub agent: AgentId,
    pub driver: Option<DriverId>,
    pub purpose: OneOffPurpose,
    pub asking: DynamicAsking,
    pub within: Duration,
    pub again_after: &'a [Duration],
}

/// What came of a dynamic one-off call.
pub(crate) enum CalledDynamic {
    NotConnected,
    NoAnswer { why: String },
    Answered { picks: Vec<DynamicPicked> },
}

/// Asks the connected decision model with a dynamic choice question, recording the call, charge,
/// and credential use in the returned events.
pub(crate) async fn call_dynamic(
    shared: &Arc<Shared>,
    ctx: &Arc<ProjectCtx>,
    one: OneOffDynamic<'_>,
) -> (CalledDynamic, Events) {
    let Some(connected) = (shared.settings)().active_decision_model() else {
        return (CalledDynamic::NotConnected, Vec::new());
    };
    let agent = one.agent;
    let payer = match read(ctx, move |s| payer(s, agent)).await {
        Ok(payer) => payer,
        Err(why) => return (CalledDynamic::NoAnswer { why }, Vec::new()),
    };
    let Some(proxy) = shared.sandboxes.proxy() else {
        let why = "this daemon has no way out to the decision model".to_owned();
        return (CalledDynamic::NoAnswer { why }, Vec::new());
    };
    let model = decision::model(connected.provider);
    let call = new_id(&*ctx.clock, OneOffCallId::new);
    let (called, input_tokens, uses) = ask_dynamic(proxy, model, connected, &one).await;
    let mut events: Events = vec![(
        Actor::Daemon,
        ProjectEvent::OneOffCalled(OneOffCall {
            id: call,
            purpose: one.purpose,
            provider: connected.provider,
            model: ModelName(model.model().to_owned()),
        }),
    )];
    if let Some(tokens) = input_tokens {
        let usage = Usage {
            input: tokens,
            ..Usage::default()
        };
        events.push((
            Actor::Daemon,
            ProjectEvent::Charged(Charge {
                payer,
                source: ChargeSource::OneOff { call },
                usage,
                cost: model.price().cost(&usage),
                basis: CostBasis::Listed,
            }),
        ));
    }
    events.extend(uses.into_iter().map(|outcome| {
        let used = CredentialUse {
            credential: connected.credential,
            agent,
            driver: one.driver,
            via: Via::Proxy {
                host: connected.provider.host().to_owned(),
            },
            outcome,
        };
        (Actor::Daemon, ProjectEvent::CredentialUsed(used))
    }));
    (called, events)
}

async fn ask_dynamic(
    proxy: &x100_vault::Proxy,
    model: &'static dyn DecisionModel,
    connected: Connected,
    one: &OneOffDynamic<'_>,
) -> (
    CalledDynamic,
    Option<u64>,
    Vec<x100_core::credential::UseOutcome>,
) {
    let (header, value) = model.key_header(&connected.credential.to_string());
    let request = DaemonCall {
        method: CallMethod::Post,
        scheme: Scheme::Https,
        host: connected.provider.host().to_owned(),
        port: None,
        path: model.path().to_owned(),
        credential: Some(connected.credential),
        headers: vec![
            (header.to_owned(), value),
            ("content-type".into(), "application/json".into()),
        ],
        body: model.body_dynamic(&one.asking).to_string().into_bytes(),
        timeout: one.within,
    };
    let mut tokens: Option<u64> = None;
    let mut uses = Vec::new();
    let mut waits = one.again_after.iter();
    loop {
        let called = proxy.call(request.clone()).await;
        uses.extend(called.used);
        let (status, body) = match called.answer {
            Ok(answer) => answer,
            Err(why) => {
                return (CalledDynamic::NoAnswer { why }, tokens, uses);
            }
        };
        let reply = model.read_dynamic(&one.asking, status, &body);
        if let Some(n) = reply.input_tokens {
            tokens = Some(tokens.unwrap_or(0).saturating_add(n));
        }
        match reply.answer {
            Ok(picks) => return (CalledDynamic::Answered { picks }, tokens, uses),
            Err(no) => match waits.next().filter(|_| no.again) {
                Some(wait) => tokio::time::sleep(*wait).await,
                None => {
                    return (CalledDynamic::NoAnswer { why: no.why }, tokens, uses);
                }
            },
        }
    }
}

async fn read<T: Send + 'static>(
    ctx: &Arc<ProjectCtx>,
    f: impl FnOnce(&ProjectState) -> T + Send + 'static,
) -> T {
    let ctx = Arc::clone(ctx);
    blocking(move || ctx.store.log.with_state(f)).await
}
