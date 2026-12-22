use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;

use super::script::{ChildStep, FailKind, Script, Shown, Step};
use super::wire::{ChildSaid, FromFake, ToFake};

pub fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: x100-fake-harness <script.toml>");
        std::process::exit(2);
    };
    let script = match Script::load(Path::new(&path)) {
        Ok(script) => script,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let code = runtime.block_on(async { Player::new(script).play().await });
    std::process::exit(code);
}

fn out(message: &FromFake) {
    let mut stdout = std::io::stdout().lock();
    let line = serde_json::to_string(message).expect("serializable");
    let _ = writeln!(stdout, "{line}");
    let _ = stdout.flush();
}

enum Flow {
    Done,
    Interrupted,
    Park,
}

struct Player {
    script: Script,
    used: Vec<bool>,
    vars: HashMap<String, String>,
    start_pack: String,
    system_pack: String,
    initial_context: String,
    input: String,
    arrived: Option<String>,
    resumed: bool,
    session: Option<String>,
    tools: Option<(String, String)>,
    next_id: u64,
    source: Option<String>,
    chosen: Option<usize>,
    inbox: mpsc::UnboundedReceiver<ToFake>,
}

impl Player {
    fn new(script: Script) -> Self {
        let (tx, inbox) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut lines = BufReader::new(tokio::io::stdin()).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<ToFake>(&line) {
                    Ok(message) => {
                        if tx.send(message).is_err() {
                            break;
                        }
                    }
                    Err(e) => eprintln!("not a message for the fake harness: {e}: {line}"),
                }
            }
        });
        let used = vec![false; script.turns.len()];
        Self {
            script,
            used,
            vars: HashMap::new(),
            start_pack: String::new(),
            system_pack: String::new(),
            initial_context: String::new(),
            input: String::new(),
            arrived: None,
            resumed: false,
            session: None,
            tools: None,
            next_id: 0,
            source: None,
            chosen: None,
            inbox,
        }
    }

    async fn play(mut self) -> i32 {
        let Some(ToFake::Start {
            start_pack,
            initial_context,
            model,
            effort,
            tools,
            lease,
            resume,
            ..
        }) = self.inbox.recv().await
        else {
            return 0;
        };
        let offered = self
            .script
            .models
            .iter()
            .any(|m| m.model == model && m.efforts.contains(&effort));
        if !offered {
            fail(
                FailKind::Run,
                format!("the script offers no {model} at {effort:?}"),
            );
            return self.park().await;
        }
        if let Some(id) = &resume
            && self.script.harness.fail_resume
        {
            fail(FailKind::Run, format!("could not resume session {id}"));
            return self.park().await;
        }
        self.system_pack = start_pack;
        self.initial_context = initial_context;
        self.start_pack = if self.initial_context.is_empty() {
            self.system_pack.clone()
        } else {
            format!("{}\n{}", self.system_pack, self.initial_context)
        };
        self.tools = tools;
        self.resumed = resume.is_some();
        let session = if self.script.harness.supports.session_resume {
            Some(resume.unwrap_or_else(|| format!("fake-session-{}", lease.replace('/', "-"))))
        } else {
            None
        };
        self.session = session.clone();
        out(&FromFake::Ready {
            version: self.script.harness.version.clone(),
            session,
        });
        while let Some(message) = self.inbox.recv().await {
            let flow = match message {
                ToFake::Turn { input } => self.turn(input).await,
                ToFake::Compact => self.compact().await,
                _ => Flow::Done,
            };
            if let Flow::Park = flow {
                return self.park().await;
            }
        }
        0
    }

    async fn park(mut self) -> i32 {
        while self.inbox.recv().await.is_some() {}
        0
    }

    async fn turn(&mut self, input: String) -> Flow {
        let mut flow = self.play_input(input, true).await;
        while matches!(flow, Flow::Done)
            && let Some(arrived) = self.arrived.take()
        {
            flow = self.play_input(arrived, false).await;
        }
        if !matches!(flow, Flow::Park) {
            out(&FromFake::TurnEnded {
                interrupted: matches!(flow, Flow::Interrupted),
            });
            let later = self
                .chosen
                .map(|i| self.script.turns[i].after_end.clone())
                .unwrap_or_default();
            if matches!(flow, Flow::Done) && !later.is_empty() {
                return self.steps(&later).await;
            }
        }
        flow
    }

    async fn play_input(&mut self, input: String, confirm: bool) -> Flow {
        let chosen = self
            .script
            .turns
            .iter()
            .enumerate()
            .find(|(i, t)| {
                (t.repeat || !self.used[*i])
                    && t.when.matches(
                        &self.start_pack,
                        &self.system_pack,
                        &self.initial_context,
                        &input,
                        self.resumed,
                    )
            })
            .map(|(i, _)| i);
        let Some(index) = chosen else {
            fail(
                FailKind::Run,
                format!("the script has no turn left for the input {input:?}"),
            );
            return Flow::Park;
        };
        self.used[index] = true;
        self.chosen = Some(index);
        let steps = self.script.turns[index].steps.clone();
        if confirm && steps.first().is_none_or(Step::takes_its_prompt) {
            out(&FromFake::InputConfirmed {
                text: input.clone(),
            });
        }
        self.input = input;
        self.steps(&steps).await
    }

    async fn compact(&mut self) -> Flow {
        let steps = self.script.compaction.steps.clone();
        let flow = self.steps(&steps).await;
        if matches!(flow, Flow::Park) {
            return flow;
        }
        if let Some(used) = self.script.compaction.context_after {
            out(&FromFake::Context { used });
        }
        out(&FromFake::Compacted);
        Flow::Done
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}-{}", self.next_id)
    }

    async fn steps(&mut self, steps: &[Step]) -> Flow {
        for step in steps {
            match self.step(step).await {
                Flow::Done => {}
                other => return other,
            }
        }
        Flow::Done
    }

    async fn step(&mut self, step: &Step) -> Flow {
        match step {
            Step::Text(text) => match self.fill(text) {
                Ok(text) => out(&FromFake::Text {
                    text,
                    source: self.source.take(),
                }),
                Err(e) => return lookup_failed(e),
            },
            Step::Thinking(text) => match self.fill(text) {
                Ok(text) => out(&FromFake::Thinking {
                    text,
                    source: self.source.take(),
                }),
                Err(e) => return lookup_failed(e),
            },
            Step::Child { call, what } => {
                let said = match what {
                    ChildStep::Start { kind, description } => ChildSaid::Start {
                        kind: kind.clone(),
                        description: description.clone(),
                    },
                    ChildStep::Say(t) => ChildSaid::Say(t.clone()),
                    ChildStep::Think(t) => ChildSaid::Think(t.clone()),
                    ChildStep::End(t) => ChildSaid::End(t.clone()),
                };
                out(&FromFake::Child {
                    call: call.clone(),
                    what: said,
                    source: self.source.take(),
                });
            }
            Step::Sourced { source, step } => {
                self.source = Some(source.clone());
                let flow = Box::pin(self.step(step)).await;
                self.source = None;
                return flow;
            }
            Step::Call {
                call,
                save,
                crash,
                shown,
            } => {
                let input = match self.fill_json(call) {
                    Ok(input) => input,
                    Err(e) => return lookup_failed(e),
                };
                let name = input
                    .as_object()
                    .and_then(|o| o.keys().next().cloned())
                    .unwrap_or_else(|| "call".into());
                let id = self.id("call");
                out(&FromFake::ToolCall {
                    id: id.clone(),
                    name,
                    input,
                    daemon: true,
                    seen: *shown != Shown::Nothing,
                });
                if let Some(code) = crash {
                    std::process::exit(*code);
                }
                let reply = self
                    .reply(|m| matches!(m, ToFake::DaemonResult { id: got, .. } if *got == id))
                    .await;
                let Some(ToFake::DaemonResult { text, ok, .. }) = reply else {
                    return Flow::Interrupted;
                };
                if *shown == Shown::All {
                    out(&FromFake::ToolResult {
                        id,
                        output: text.clone(),
                        is_error: !ok,
                    });
                }
                if name_is_wait(call)
                    && let Some(arrived) = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v["arrived"].as_str().map(str::to_owned))
                {
                    self.arrived = Some(arrived);
                }
                if let Some(name) = save {
                    self.vars.insert(name.clone(), text);
                }
            }
            Step::Write { path, content } => {
                let (path, content) = match (self.fill(path), self.fill(content)) {
                    (Ok(path), Ok(content)) => (path, content),
                    (Err(e), _) | (_, Err(e)) => return lookup_failed(e),
                };
                let id = self.id("write");
                out(&FromFake::ToolCall {
                    id: id.clone(),
                    name: "write".into(),
                    input: serde_json::json!({ "path": path }),
                    daemon: false,
                    seen: true,
                });
                let written = write_file(Path::new(&path), &content);
                out(&FromFake::ToolResult {
                    id,
                    output: written.clone().unwrap_or_else(|e| e),
                    is_error: written.is_err(),
                });
            }
            Step::Run(command) => match self.fill(command) {
                Ok(command) => return self.run(command).await,
                Err(e) => return lookup_failed(e),
            },
            Step::Ask { tool, input } => match self.fill_json(input) {
                Ok(input) => return self.ask(tool.clone(), input).await,
                Err(e) => return lookup_failed(e),
            },
            Step::Usage(usage) => out(&match self.source.take() {
                Some(source) => FromFake::UsageFrom {
                    usage: *usage,
                    source,
                },
                None => FromFake::Usage(*usage),
            }),
            Step::Request => out(&FromFake::Request),
            Step::Context(used) => out(&FromFake::Context { used: *used }),
            Step::Windows(windows) => out(&FromFake::Windows(windows.clone())),
            Step::Sleep(duration) => {
                tokio::select! {
                    _ = tokio::time::sleep(*duration) => {}
                    _ = self.interrupted() => return Flow::Interrupted,
                }
            }
            Step::Background => {
                out(&FromFake::Background);
                return Flow::Park;
            }
            Step::Crash(code) => std::process::exit(*code),
            Step::Stall => return Flow::Park,
            Step::Fail { kind, detail } => match self.fill(detail) {
                Ok(detail) => {
                    fail(*kind, detail);
                    return Flow::Park;
                }
                Err(e) => return lookup_failed(e),
            },
        }
        Flow::Done
    }

    async fn run(&mut self, command: String) -> Flow {
        let id = self.id("run");
        let source = self.source.take();
        let said = |what: FromFake, suffix: &str| match &source {
            Some(source) => FromFake::Sourced {
                source: format!("{source}{suffix}"),
                inner: Box::new(what),
            },
            None => what,
        };
        out(&said(
            FromFake::ToolCall {
                id: id.clone(),
                name: "run".into(),
                input: serde_json::json!({ "command": command }),
                daemon: false,
                seen: true,
            },
            "",
        ));
        let child = tokio::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let child = match child {
            Ok(child) => child,
            Err(e) => {
                out(&said(
                    FromFake::ToolResult {
                        id,
                        output: e.to_string(),
                        is_error: true,
                    },
                    ":result",
                ));
                return Flow::Done;
            }
        };
        tokio::select! {
            result = child.wait_with_output() => {
                let (output, is_error) = match result {
                    Ok(o) => {
                        let mut text = String::from_utf8_lossy(&o.stdout).into_owned();
                        text.push_str(&String::from_utf8_lossy(&o.stderr));
                        (text, !o.status.success())
                    }
                    Err(e) => (e.to_string(), true),
                };
                out(&said(
                    FromFake::ToolResult { id, output, is_error },
                    ":result",
                ));
                Flow::Done
            }
            _ = self.interrupted() => {
                out(&said(
                    FromFake::ToolResult { id, output: "interrupted".into(), is_error: true },
                    ":result",
                ));
                Flow::Interrupted
            }
        }
    }

    async fn ask(&mut self, tool: String, input: Value) -> Flow {
        let call_id = self.id("tool");
        let ask_id = self.id("ask");
        out(&FromFake::ToolCall {
            id: call_id.clone(),
            name: tool.clone(),
            input: input.clone(),
            daemon: false,
            seen: true,
        });
        out(&FromFake::Permission {
            id: ask_id.clone(),
            tool,
            input,
        });
        let answer = self
            .reply(|m| matches!(m, ToFake::PermissionAnswer { id, .. } if *id == ask_id))
            .await;
        let Some(ToFake::PermissionAnswer { allow, reason, .. }) = answer else {
            return Flow::Interrupted;
        };
        out(&FromFake::ToolResult {
            id: call_id,
            output: if allow {
                "allowed".into()
            } else {
                format!("denied: {reason}")
            },
            is_error: !allow,
        });
        Flow::Done
    }

    async fn reply(&mut self, wanted: impl Fn(&ToFake) -> bool) -> Option<ToFake> {
        while let Some(message) = self.inbox.recv().await {
            if matches!(message, ToFake::Interrupt) {
                return None;
            }
            if wanted(&message) {
                return Some(message);
            }
        }
        None
    }

    async fn interrupted(&mut self) {
        while let Some(message) = self.inbox.recv().await {
            if matches!(message, ToFake::Interrupt) {
                return;
            }
        }
    }

    fn fill(&self, text: &str) -> Result<String, String> {
        let mut result = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("{{") {
            let Some(len) = rest[start..].find("}}") else {
                break;
            };
            let name = &rest[start + 2..start + len];
            result.push_str(&rest[..start]);
            match self.lookup(name.trim())? {
                Some(value) => result.push_str(&value),
                None => result.push_str(&rest[start..start + len + 2]),
            }
            rest = &rest[start + len + 2..];
        }
        result.push_str(rest);
        Ok(result)
    }

    fn lookup(&self, name: &str) -> Result<Option<String>, String> {
        if name == "input" {
            return Ok(Some(self.input.clone()));
        }
        if name == "session" {
            return self
                .session
                .clone()
                .map(Some)
                .ok_or_else(|| "{{session}}: this harness keeps no session".to_owned());
        }
        for (prefix, text, what) in [
            ("input:", &self.input, "the turn's input"),
            ("pack:", &self.start_pack, "the start pack"),
        ] {
            if let Some(label) = name.strip_prefix(prefix) {
                return labelled(text, label)
                    .map(|v| Some(v.to_owned()))
                    .ok_or_else(|| format!("{{{{{name}}}}}: {what} has no line \"{label}: ...\""));
            }
        }
        if let Some(part) = name.strip_prefix("tools:") {
            let (url, token) = self
                .tools
                .as_ref()
                .ok_or_else(|| format!("{{{{{name}}}}}: this connection was given no tools"))?;
            return match part {
                "url" => Ok(Some(url.clone())),
                "token" => Ok(Some(token.clone())),
                _ => Err(format!("{{{{{name}}}}}: the tools have a url and a token")),
            };
        }
        if let Some(value) = self.vars.get(name) {
            return Ok(Some(value.clone()));
        }
        let field = name.split_once('.').and_then(|(var, field)| {
            let json: Value = serde_json::from_str(self.vars.get(var)?).ok()?;
            Some(match json.get(field)? {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
        });
        Ok(field)
    }

    fn fill_json(&self, value: &Value) -> Result<Value, String> {
        Ok(match value {
            Value::String(s) => Value::String(self.fill(s)?),
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|v| self.fill_json(v))
                    .collect::<Result<_, _>>()?,
            ),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| Ok((k.clone(), self.fill_json(v)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }
}

fn name_is_wait(call: &Value) -> bool {
    call.as_object().is_some_and(|o| o.contains_key("wait"))
}

fn labelled<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let value = line.trim_start().strip_prefix(label)?.strip_prefix(':')?;
        value.split_whitespace().next()
    })
}

fn lookup_failed(detail: String) -> Flow {
    fail(FailKind::Run, detail);
    Flow::Park
}

fn fail(kind: FailKind, detail: String) {
    out(&FromFake::Error { detail, kind });
}

fn write_file(path: &Path, content: &str) -> Result<String, String> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, content).map_err(|e| e.to_string())?;
    Ok(format!(
        "wrote {} bytes to {}",
        content.len(),
        path.display()
    ))
}
