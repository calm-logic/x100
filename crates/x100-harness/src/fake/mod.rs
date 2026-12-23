mod child;
pub mod script;
mod wire;

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use async_trait::async_trait;
use std::time::Duration;

use x100_core::capacity::UsageWindow;
use x100_core::harness::{HarnessKind, ModelOffer, ProviderFailure, Support};
use x100_core::ledger::CostBasis;
use x100_core::money::{Money, Percent, Price, Usage};
use x100_core::run::Lease;
use x100_core::run::{ContextFill, Failure};
use x100_core::thread::{SubEnd, SubEvent};
use x100_core::time::Clock;
use x100_core::tool::ToolCall;

pub use child::main as child_main;
use script::{FailKind, Script, ScriptError, UsageSpec};
use wire::{ChildSaid, FromFake, ToFake};

use crate::handle::{ConnectionHandle, InputError};
use crate::harness::{
    CommandLine, ConnectionSpec, Harness, StartError, ToolEndpoint, check_offered,
};
use crate::output::{ConnectionOutput, Decision, PermissionId, PermissionRequest, Spent, TurnEnd};
use crate::protocol::{Effects, Input, Protocol, Ready};
use crate::supervisor::{DaemonCall, Launch};

pub type Pending = Pin<Box<dyn Future<Output = Result<String, String>> + Send>>;

pub trait DaemonTools: Send + Sync {
    fn call(
        self: Arc<Self>,
        lease: Lease,
        endpoint: Option<ToolEndpoint>,
        call: ToolCall,
    ) -> Pending;
}

pub struct FakeHarness {
    program: PathBuf,
    script_path: PathBuf,
    script: Script,
    clock: Arc<dyn Clock>,
    tools: Option<Arc<dyn DaemonTools>>,
}

impl FakeHarness {
    pub fn new(
        program: impl Into<PathBuf>,
        script: impl Into<PathBuf>,
        clock: Arc<dyn Clock>,
        tools: Option<Arc<dyn DaemonTools>>,
    ) -> Result<Self, ScriptError> {
        let script_path = script.into();
        let script = Script::load(&script_path)?;
        Ok(Self {
            program: program.into(),
            script_path,
            script,
            clock,
            tools,
        })
    }
}

#[async_trait]
impl Harness for FakeHarness {
    fn kind(&self) -> HarnessKind {
        self.script.kind()
    }

    fn models(&self) -> Vec<ModelOffer> {
        self.script.offers()
    }

    fn supports(&self) -> Support {
        self.script.support()
    }

    async fn start(&self, spec: ConnectionSpec) -> Result<ConnectionHandle, StartError> {
        let models = self.models();
        check_offered(self.kind(), &models, &spec, self.supports())?;
        let offer = models
            .into_iter()
            .find(|m| m.model == spec.model)
            .expect("checked as offered");
        let price = offer
            .levels
            .iter()
            .find(|(e, _)| *e == spec.effort)
            .map(|(_, p)| *p)
            .expect("checked as offered");
        let line = spec.wrap.connection(CommandLine {
            program: self.program.clone(),
            args: vec![self.script_path.clone().into_os_string()],
        })?;
        let mut env: Vec<(String, String)> = std::env::var("PATH")
            .map(|path| vec![("PATH".to_owned(), path)])
            .unwrap_or_default();
        env.extend(spec.env.iter().cloned());
        let daemon_call = self.tools.clone().map(|tools| {
            let lease = spec.lease;
            let endpoint = spec.tools.clone();
            let call: DaemonCall =
                Arc::new(move |call| Arc::clone(&tools).call(lease, endpoint.clone(), call));
            call
        });
        let protocol = FakeProtocol {
            start: ToFake::Start {
                start_pack: spec.system_prompt.clone(),
                initial_context: spec.initial_context.clone(),
                model: spec.model.0.clone(),
                effort: spec.effort,
                tools: spec.tools.clone().map(|t| (t.url, t.token)),
                lease: spec.lease.to_string(),
                resume: spec.resume.clone(),
                long_cache: spec.long_cache,
            },
            window: offer.context_window,
            price,
            clock: Arc::clone(&self.clock),
        };
        let launch = Launch {
            support: self.supports(),
            stall: spec.stall,
            permissions: spec.permissions,
            clock: Arc::clone(&self.clock),
            daemon_call,
            cleanup: None,
        };
        crate::wire::launch_piped(
            launch,
            &line,
            &env,
            &spec.dir,
            &spec.on_spawn,
            Box::new(protocol),
        )
        .await
    }
}

struct FakeProtocol {
    start: ToFake,
    window: u64,
    price: Price,
    clock: Arc<dyn Clock>,
}

fn send(fx: &mut Effects, message: &ToFake) {
    fx.send(serde_json::to_string(message).expect("serializable"));
}

impl Protocol for FakeProtocol {
    fn begin(&mut self, fx: &mut Effects) {
        send(fx, &self.start);
    }

    fn line(&mut self, line: &str, fx: &mut Effects) {
        let Ok(message) = serde_json::from_str::<FromFake>(line) else {
            fx.emit(ConnectionOutput::Failed(Failure::StreamBroke));
            return;
        };
        let (message, sourced) = match message {
            FromFake::Sourced { source, inner } => (*inner, Some(source)),
            other => (other, None),
        };
        let out = match message {
            FromFake::Ready { version, session } => {
                fx.started = Some(Ok(Ready {
                    version,
                    warnings: Vec::new(),
                    session,
                }));
                return;
            }
            FromFake::Sourced { .. } => unreachable!("taken off above"),
            FromFake::InputConfirmed { text } => ConnectionOutput::InputConfirmed(text),
            FromFake::Text { text, source } => match source {
                Some(source) => ConnectionOutput::Text(text).placed(None, Some(source)),
                None => ConnectionOutput::Text(text),
            },
            FromFake::Thinking { text, source } => match source {
                Some(source) => ConnectionOutput::Thinking(text).placed(None, Some(source)),
                None => ConnectionOutput::Thinking(text),
            },
            FromFake::Child { call, what, source } => match what {
                ChildSaid::Start { kind, description } => ConnectionOutput::Subagent {
                    call,
                    event: SubEvent::Started {
                        kind: Some(kind),
                        description: Some(description).filter(|d| !d.is_empty()),
                        model: None,
                        agent: None,
                    },
                }
                .placed(None, source),
                ChildSaid::End(summary) => ConnectionOutput::Subagent {
                    call,
                    event: SubEvent::Ended {
                        how: SubEnd::Completed {
                            summary: Some(summary),
                        },
                    },
                }
                .placed(None, source),
                ChildSaid::Say(text) => ConnectionOutput::Text(text).placed(Some(call), source),
                ChildSaid::Think(text) => {
                    ConnectionOutput::Thinking(text).placed(Some(call), source)
                }
            },
            FromFake::ToolCall {
                id,
                name,
                input,
                daemon,
                seen,
            } => {
                if daemon {
                    match ToolCall::from_model(input.clone()) {
                        Ok(call) => fx.daemon_calls.push((id.clone(), call)),
                        Err(e) => {
                            fx.emit(ConnectionOutput::Failed(Failure::Error {
                                detail: format!(
                                    "the script made a call that is not a daemon tool call: {e}"
                                ),
                                provider: None,
                            }));
                            return;
                        }
                    }
                }
                if !seen {
                    return;
                }
                let (name, input) = if daemon {
                    (format!("mcp__x100__{name}"), input[&name].clone())
                } else {
                    (name, input)
                };
                ConnectionOutput::ToolCall { id, name, input }
            }
            FromFake::ToolResult {
                id,
                output,
                is_error,
            } => ConnectionOutput::ToolResult {
                id,
                output,
                is_error,
            },
            FromFake::Permission { id, tool, input } => {
                ConnectionOutput::PermissionRequest(PermissionRequest {
                    id: PermissionId(id),
                    tool,
                    input,
                })
            }
            FromFake::Usage(usage) => ConnectionOutput::Spent(self.spent(usage)),
            FromFake::UsageFrom { usage, source } => {
                ConnectionOutput::Spent(self.spent(usage)).placed(None, Some(source))
            }
            FromFake::Request => ConnectionOutput::ModelRequest,
            FromFake::Context { used } => ConnectionOutput::Context(ContextFill {
                used,
                window: self.window,
            }),
            FromFake::Background => ConnectionOutput::BackgroundWork,
            FromFake::Windows(windows) => {
                let now = self.clock.now();
                ConnectionOutput::Usage(
                    windows
                        .into_iter()
                        .map(|w| UsageWindow {
                            name: w.name,
                            used: Percent::clamped(f64::from(w.used)),
                            resets_at: w.resets_in_secs.map(|s| now + Duration::from_secs(s)),
                            models: None,
                        })
                        .collect(),
                )
            }
            FromFake::TurnEnded { interrupted } => ConnectionOutput::TurnEnded(if interrupted {
                TurnEnd::Interrupted
            } else {
                TurnEnd::Completed
            }),
            FromFake::Compacted => ConnectionOutput::Compacted,
            FromFake::Error {
                detail,
                kind: FailKind::PromptTooLong,
            } => ConnectionOutput::Failed(Failure::PromptTooLong { detail }),
            FromFake::Error { detail, kind } => {
                let provider = match kind {
                    FailKind::Outage => Some(ProviderFailure::Outage {
                        detail: detail.clone(),
                    }),
                    FailKind::RateLimited => {
                        Some(ProviderFailure::RateLimited { retry_after: None })
                    }
                    FailKind::KeyRefused => Some(ProviderFailure::KeyRefused),
                    FailKind::PaymentRefused => Some(ProviderFailure::PaymentRefused),
                    FailKind::UsageLimit => Some(ProviderFailure::UsageLimit {
                        said: detail.clone(),
                        resets_at: None,
                        backoff: None,
                    }),
                    FailKind::Run | FailKind::PromptTooLong => None,
                };
                ConnectionOutput::Failed(Failure::Error { detail, provider })
            }
        };
        fx.emit(match (sourced, out) {
            (
                Some(source),
                out @ (ConnectionOutput::ToolCall { .. } | ConnectionOutput::ToolResult { .. }),
            ) => out.placed(None, Some(source)),
            (_, out) => out,
        });
    }

    fn input(&mut self, input: Input, fx: &mut Effects) -> Result<(), InputError> {
        let message = match input {
            Input::Turn(input) => ToFake::Turn { input },
            Input::Compact => ToFake::Compact,
            Input::Interrupt => ToFake::Interrupt,
            Input::Answer(id, decision) => {
                let (allow, reason) = match decision {
                    Decision::Allow => (true, String::new()),
                    Decision::Deny { reason } => (false, reason),
                };
                ToFake::PermissionAnswer {
                    id: id.0,
                    allow,
                    reason,
                }
            }
        };
        send(fx, &message);
        Ok(())
    }

    fn daemon_reply(&mut self, id: String, reply: Result<String, String>, fx: &mut Effects) {
        let (ok, text) = match reply {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        };
        send(fx, &ToFake::DaemonResult { id, ok, text });
    }
}

impl FakeProtocol {
    fn spent(&self, spec: UsageSpec) -> Spent {
        let usage = Usage {
            input: spec.input,
            output: spec.output,
            cache_read: spec.cache_read,
            cache_write_short: spec.cache_write_short,
            cache_write_long: spec.cache_write_long,
        };
        match spec.cost_micros {
            Some(micros) => Spent {
                usage,
                cost: Money::from_micros(micros),
                basis: CostBasis::Reported,
            },
            None => Spent {
                usage,
                cost: self.price.cost(&usage),
                basis: CostBasis::Listed,
            },
        }
    }
}
